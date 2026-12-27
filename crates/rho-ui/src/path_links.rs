//! File paths in a session's messages and tool calls, drawn as links to
//! the files: the file's icon ([`crate::attachments::file_icon`]) and its
//! name in the theme's link color, with the full path in a tooltip. A click
//! opens the file in the right panel's Files surface, at the line a
//! `path:42` names ([`LinksEvent::Open`]).
//!
//! Only a path that is a file in the session's folder or one of its added
//! directories, on the session's machine, links: [`PathLinks`] checks the
//! paths a session mentions, a batch at a time, through the machine's
//! daemon, and a text draws as written until its paths are checked. A
//! relative path is the first file it names from the folder, then from
//! each directory in turn ([`candidates`]); an absolute one links if one
//! of them holds it. A message's
//! Markdown is given to Kit with its confirmed paths written as links
//! ([`mention::mark`]), which [`Plugin`] draws: a link is atomic in a line,
//! as Kit draws a plugin's node, and the rest of the text is Kit's own.

pub(crate) mod mention;

use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash as _, Hasher as _},
    num::NonZeroU32,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::text::{
    markdown_ast as mdast, InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext,
    MarkdownPlugin,
};
use gpui_kit::component::{
    h_flex, link::Link, tooltip::Tooltip, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, AppContext as _, Context, ElementId, Entity, EventEmitter, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Pixels, Point, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Window,
};

use mention::FileUrl;
pub(crate) use mention::{Mention, Target, Written};
use rho_ui_core::{Host, ToolCall};

use crate::{
    attachments::file_icon,
    folders::NoHost,
    link_menu::FileLink,
    machines::{MachineId, Place},
    session_list::Row,
    sidebar::SidebarView,
    workspaces::Workspaces,
};

/// What is known of a file a path may name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Known {
    /// Waiting to be checked, or being checked.
    Checking,
    File,
    /// Not a file there, or the check failed. Checked again when a turn
    /// ends ([`PathLinks::retry`]).
    Missing,
}

/// What [`PathLinks`] says.
pub(crate) enum LinksEvent {
    /// These message entries mention paths now known to be files, so they
    /// link them now.
    Found(Vec<usize>),
    /// A link was clicked: show its file.
    Open(Located),
    /// A link Kit draws in a message or a tool's output was clicked
    /// ([`crate::link_menu::on_url_click`]).
    Url(String),
    /// Such a link was right-clicked at `at`, the pointer: show its menu.
    UrlMenu { url: String, at: Point<Pixels> },
    /// A file link was right-clicked at `at`: show its menu.
    FileMenu { file: FileLink, at: Point<Pixels> },
    /// Link `url` was clicked, or right-clicked at `at`, and opens no file
    /// ([`PathLinks::follow`]), or may not from where it is written: `why`,
    /// if it is for the user to know.
    NoFile {
        url: String,
        at: Option<Point<Pixels>>,
        why: Option<String>,
    },
}

/// A file a link opens, as [`PathLinks::resolve`] finds it, and where in
/// it: its path is from the session's folder if the file is in it, else
/// absolute, as [`crate::folders::read_file`] takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Located(Target);

impl Located {
    pub(crate) fn target(&self) -> &Target {
        &self.0
    }

    /// The whole of `path`, from the folder or absolute, as a test names it.
    #[cfg(test)]
    pub(crate) fn test(path: &str) -> Self {
        Self(Target {
            path: path.to_owned(),
            line: None,
            column: None,
        })
    }
}

/// The paths a session's messages and tool calls mention, and which are
/// files in its folder or its added directories.
pub(crate) struct PathLinks {
    /// The session's folder.
    place: Place,
    /// The roots its paths are found from, as [`slashed_root`] writes
    /// them: its folder, then its added directories in its order.
    roots: Vec<String>,
    workspaces: Entity<Workspaces>,
    /// Per entry, the paths a message mentions: found off the UI thread,
    /// as finding them parses its Markdown, 60 ms for 531 real messages
    /// (605 KB) in a release build.
    mentions: Vec<Scanned>,
    /// How many entries older history put before the first, so far: a
    /// scan finds its entry where it moved.
    prepended: usize,
    /// Every path the messages and tool calls mention, as written, to
    /// look for again in a directory added later.
    wanted: HashSet<String>,
    /// The files those may name, by absolute path ([`candidates`]).
    known: HashMap<String, Known>,
    /// Paths waiting for the next check, which takes them all.
    queue: Vec<String>,
    /// Whether a check runs. One runs at a time: on a remote machine each
    /// is an ssh session on the shared connection, which runs only a few
    /// scripts at once, as [`crate::pictures::Pictures`] says.
    checking: bool,
    /// The file link clicked last, until the machine says it is a file.
    following: Task<()>,
    /// Lists the sessions the messages link to; none in a view without it.
    sidebar: Option<Entity<SidebarView>>,
}

impl EventEmitter<LinksEvent> for PathLinks {}

impl PathLinks {
    /// Checks paths in `place`, a session's folder, and in the added
    /// directories [`Self::set_dirs`] gives.
    pub(crate) fn new(place: Place, workspaces: Entity<Workspaces>) -> Self {
        Self {
            roots: vec![slashed_root(&place.path)],
            place,
            workspaces,
            mentions: Vec::new(),
            prepended: 0,
            wanted: HashSet::new(),
            known: HashMap::new(),
            queue: Vec::new(),
            checking: false,
            following: Task::ready(()),
            sidebar: None,
        }
    }

    pub(crate) fn set_sidebar(&mut self, sidebar: Entity<SidebarView>) {
        self.sidebar = Some(sidebar);
    }

    /// The sidebar, and its row of the session a message here links to by
    /// its `id`, if it lists it.
    pub(crate) fn session<'a>(&self, id: &str, cx: &'a App) -> Option<(&'a SidebarView, &'a Row)> {
        let sidebar = self.sidebar.as_ref()?.read(cx);
        let row = sidebar.list().mentioned(self.machine(), id)?;
        Some((sidebar, row))
    }

    /// The titles of the sessions `ids`, as [`Self::session`] finds each.
    pub(crate) fn session_titles(
        &self,
        ids: &HashSet<&str>,
        cx: &App,
    ) -> HashMap<String, Arc<str>> {
        let Some(sidebar) = self.sidebar.as_ref().filter(|_| !ids.is_empty()) else {
            return HashMap::new();
        };
        let list = sidebar.read(cx).list();
        (list.all_mentioned(self.machine(), ids).into_iter())
            .map(|(id, row)| (id.to_owned(), row.title()))
            .collect()
    }

    /// Finds paths in `dirs` too, the session's added directories as it
    /// lists them, checking again those mentioned already.
    pub(crate) fn set_dirs(&mut self, dirs: &[PathBuf], cx: &mut Context<'_, Self>) {
        let folder = std::iter::once(self.place.path.as_path());
        let roots: Vec<String> = folder
            .chain(dirs.iter().map(PathBuf::as_path))
            .map(slashed_root)
            .collect();
        if self.roots == roots {
            return;
        }
        self.roots = roots;
        let wanted: Vec<String> = self.wanted.iter().cloned().collect();
        self.want(wanted.iter().map(String::as_str), cx);
    }

    /// The machine the session's files are on, through its daemon.
    pub(crate) fn host(&self, cx: &App) -> Result<Host, NoHost> {
        self.workspaces.read(cx).host(&self.place.machine)
    }

    /// The session's machine.
    pub(crate) fn machine(&self) -> &MachineId {
        &self.place.machine
    }

    /// The whole of `path`, from the session's folder unless absolute.
    pub(crate) fn absolute(&self, path: &str) -> String {
        absolute(&self.place.path, path)
    }

    /// `located`, a file a link opens, as its menu offers it: its whole
    /// path, and its path from the root that holds it, if one does.
    pub(crate) fn file_link(&self, located: &Located) -> FileLink {
        let absolute = self.absolute(&located.target().path);
        let relative = self
            .roots
            .iter()
            .find_map(|root| within(root, &absolute))
            .map(str::to_owned);
        FileLink {
            located: located.clone(),
            absolute,
            relative,
        }
    }

    /// The file at `path` in folder `root`, `/` between its names, as a
    /// link's menu offers it.
    pub(crate) fn file_in(&self, root: &Path, path: &str) -> FileLink {
        let absolute = format!("{}/{path}", slashed_root(root));
        self.file_link(&self.located(&absolute, None, None))
    }

    /// The files `path`, as written, may name, in the order they are tried.
    fn candidates<'a>(&'a self, path: &'a str) -> impl Iterator<Item = String> + 'a {
        candidates(&self.roots, path)
    }

    /// The file `path`, as written, names, by absolute path: the first
    /// it may name that is known to be one. One checked again may still
    /// turn out to be an earlier one, which then takes its place.
    fn file(&self, path: &str) -> Option<String> {
        let is_file = |candidate: &String| self.known.get(candidate) == Some(&Known::File);
        self.candidates(path).find(is_file)
    }

    /// The file `target`, as a text writes it, names, as a link opens it;
    /// `None` until it is known to be a file.
    pub(crate) fn resolve(&self, target: &Target) -> Option<Located> {
        let file = self.file(&target.path)?;
        Some(self.located(&file, target.line, target.column))
    }

    /// `file`, by absolute path, at a line and column of it.
    fn located(&self, file: &str, line: Option<NonZeroU32>, column: Option<NonZeroU32>) -> Located {
        let path = within(&self.roots[0], file).unwrap_or(file).to_owned();
        Located(Target { path, line, column })
    }

    /// Opens the file link `url` goes to, or with `at` shows its menu
    /// there, once the machine says it is one; [`LinksEvent::NoFile`] if
    /// it isn't. `folder` is that of the file the link is in, as
    /// [`Target::path`] writes it; a message has none. A link followed
    /// since takes its place.
    pub(crate) fn follow(
        &mut self,
        folder: Option<&str>,
        url: &str,
        at: Option<Point<Pixels>>,
        cx: &mut Context<'_, Self>,
    ) {
        self.following = Task::ready(());
        let url = url.to_owned();
        let Some(link) = FileUrl::parse(&url) else {
            return cx.emit(LinksEvent::NoFile { url, at, why: None });
        };
        let shown = url.split('#').next().unwrap_or(&url).to_owned();
        let tried = linked(&self.roots, folder, &link);
        if tried.is_empty() {
            let why = Some(format!("{shown} is outside this session's folders."));
            return cx.emit(LinksEvent::NoFile { url, at, why });
        }
        let host = self.host(cx);
        self.following = cx.spawn(async move |this, cx| {
            let found = check(host, &tried).await;
            let _ = this.update(cx, |this, cx| {
                let file = found.map(|files| tried.into_iter().find(|file| files.contains(file)));
                let located =
                    file.map(|file| file.map(|file| this.located(&file, link.line, link.column)));
                cx.emit(match (located, at) {
                    (Ok(Some(file)), None) => LinksEvent::Open(file),
                    (Ok(Some(file)), Some(at)) => LinksEvent::FileMenu {
                        file: this.file_link(&file),
                        at,
                    },
                    (Ok(None), at) => LinksEvent::NoFile {
                        url,
                        at,
                        why: Some(format!("{shown} isn't a file in this session's folders.")),
                    },
                    (Err(why), at) => LinksEvent::NoFile {
                        url,
                        at,
                        why: Some(format!("Can't open {shown}: {why}")),
                    },
                });
            });
        });
    }

    /// Checks the files those of `paths`, as written, may name that
    /// aren't checked yet. [`LinksEvent::Found`] says when some turn out
    /// to be files.
    pub(crate) fn want<'a>(
        &mut self,
        paths: impl IntoIterator<Item = &'a str>,
        cx: &mut Context<'_, Self>,
    ) {
        for path in paths {
            self.wanted.insert(path.to_owned());
            let unknown: Vec<String> = self
                .candidates(path)
                .filter(|candidate| !self.known.contains_key(candidate))
                .collect();
            for candidate in unknown {
                self.known.insert(candidate.clone(), Known::Checking);
                self.queue.push(candidate);
            }
        }
        self.check_next(cx);
    }

    /// Finds the paths message entry `ix` mentions in its Markdown
    /// `parts`, unless it has in these, and checks them. Once they are
    /// found, [`LinksEvent::Found`] names the entry if some are known to
    /// be files.
    pub(crate) fn scan(&mut self, ix: usize, parts: &[&str], cx: &mut Context<'_, Self>) {
        let hash = text_hash(parts);
        if self.mentions.len() <= ix {
            self.mentions.resize_with(ix + 1, Scanned::default);
        }
        if self.mentions[ix].hash == hash {
            return;
        }
        self.mentions[ix] = Scanned {
            hash,
            parts: Vec::new(),
        };
        let sources: Vec<String> = parts.iter().map(|&part| part.to_owned()).collect();
        let prepended = self.prepended;
        let scan = cx.background_spawn(async move {
            let scan = |source: &String| mention::scan(source);
            sources.iter().map(scan).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let parts = scan.await;
            let _ = this.update(cx, |this, cx| {
                let ix = ix + this.prepended - prepended;
                // The entry changed, or went, while it was scanned.
                let Some(scanned) = this.mentions.get_mut(ix).filter(|it| it.hash == hash) else {
                    return;
                };
                let mentioned = parts.iter().flatten();
                let paths: Vec<String> = mentioned
                    .map(|mention| mention.target.path.clone())
                    .collect();
                scanned.parts = parts;
                if paths.iter().any(|path| this.file(path).is_some()) {
                    cx.emit(LinksEvent::Found(vec![ix]));
                }
                this.want(paths.iter().map(String::as_str), cx);
            });
        })
        .detach();
    }

    /// Makes room for `added` entries put before the first, as older
    /// history loads.
    pub(crate) fn prepend(&mut self, added: usize) {
        self.mentions
            .splice(0..0, std::iter::repeat_with(Scanned::default).take(added));
        self.prepended += added;
    }

    /// Forgets the paths entries from `from` on mention.
    pub(crate) fn forget_from(&mut self, from: usize) {
        self.mentions.truncate(from);
    }

    /// The message entries that mention a path, as written, that `wanted`
    /// takes.
    pub(crate) fn mentioning(&self, wanted: impl Fn(&str) -> bool) -> Vec<usize> {
        let mentions = |scanned: &Scanned| {
            let mut mentions = scanned.parts.iter().flatten();
            mentions.any(|mention| wanted(&mention.target.path))
        };
        let entries = self.mentions.iter().enumerate();
        entries
            .filter_map(|(ix, scanned)| mentions(scanned).then_some(ix))
            .collect()
    }

    /// Message entry `ix`'s Markdown parts `sources` as its text views show
    /// them: with the paths known to be files written as links, labelled
    /// among all of the message's ([`mention::mark`]); as written until its
    /// paths are found in these.
    pub(crate) fn shown(&self, ix: usize, sources: &[&str]) -> Vec<String> {
        let file = |path: &str| self.file(path);
        match self.mentions.get(ix) {
            Some(scanned) => scanned.shown(sources, file),
            None => sources.iter().map(|&source| source.to_owned()).collect(),
        }
    }

    /// Checks again the files that weren't, as a turn that ended may have
    /// written them.
    pub(crate) fn retry(&mut self, cx: &mut Context<'_, Self>) {
        for (path, known) in &mut self.known {
            if *known == Known::Missing {
                *known = Known::Checking;
                self.queue.push(path.clone());
            }
        }
        self.check_next(cx);
    }

    /// Checks every path waiting, unless a check runs.
    fn check_next(&mut self, cx: &mut Context<'_, Self>) {
        if self.checking || self.queue.is_empty() {
            return;
        }
        self.checking = true;
        let paths = std::mem::take(&mut self.queue);
        let host = self.workspaces.read(cx).host(&self.place.machine);
        cx.spawn(async move |this, cx| {
            let found = check(host, &paths).await;
            let _ = this.update(cx, |this, cx| {
                this.checking = false;
                let files = found.unwrap_or_default();
                for path in paths {
                    let known = if files.contains(&path) {
                        Known::File
                    } else {
                        Known::Missing
                    };
                    this.known.insert(path, known);
                }
                if !files.is_empty() {
                    let names_one = |path: &str| {
                        let mut candidates = this.candidates(path);
                        candidates.any(|candidate| files.contains(&candidate))
                    };
                    let entries = this.mentioning(names_one);
                    cx.emit(LinksEvent::Found(entries));
                }
                this.check_next(cx);
            });
        })
        .detach();
    }
}

/// `root`, a session's folder or added directory as its machine names
/// it, as [`Target::path`] writes an absolute path, so the paths a text
/// names compare with it and join onto it: a Windows one with `/` between
/// its names, its drive's letter upper case and without the `\\?\` of a
/// verbatim path, which would take `/` as part of a name; with no `/` at
/// its end, so `/` itself is empty. Windows opens a path so written as it
/// does with `\`.
pub(crate) fn slashed_root(root: &Path) -> String {
    let text = root.to_string_lossy();
    let mut slashed = if text.starts_with('/') {
        text.into_owned()
    } else {
        let text = text
            .strip_prefix(r"\\?\")
            .map_or(text.as_ref(), |rest| rest);
        let text = match text.strip_prefix(r"UNC\") {
            Some(share) => format!(r"\\{share}"),
            None => text.to_owned(),
        };
        text.replace('\\', "/")
    };
    if slashed.as_bytes().get(1) == Some(&b':') {
        slashed[..1].make_ascii_uppercase();
    }
    slashed.trim_end_matches('/').to_owned()
}

/// The whole of `path`, as [`Target::path`] writes it, from `folder` unless
/// absolute.
pub(crate) fn absolute(folder: &Path, path: &str) -> String {
    if is_absolute(path) {
        path.to_owned()
    } else {
        format!("{}/{path}", slashed_root(folder))
    }
}

/// What of `file` is under `root`, both as [`slashed_root`] writes them,
/// if `root` holds it: compared name by name, so `/w/api` holds
/// `/w/api/a.rs` but not `/w/apis/a.rs`, and for a Windows root, from a
/// drive or a network share, in either case, as Windows names files.
pub(crate) fn within<'a>(root: &str, file: &'a str) -> Option<&'a str> {
    let head = file.get(..root.len())?;
    let windows = root.as_bytes().get(1) == Some(&b':') || root.starts_with("//");
    let same = if windows {
        head.eq_ignore_ascii_case(root)
    } else {
        head == root
    };
    file[root.len()..].strip_prefix('/').filter(|_| same)
}

/// Whether `path`, as [`Target::path`] writes it, is absolute: from `/` or
/// from a Windows drive, as `C:/`.
fn is_absolute(path: &str) -> bool {
    path.starts_with('/') || path.as_bytes().get(1..3) == Some(b":/")
}

/// The files a relative `path`, as [`Target::path`] writes it, may name,
/// by absolute path, in the order they are tried: from each of `roots`, as
/// [`slashed_root`] writes them, in turn. An absolute one is itself, if
/// one of `roots` holds it, and none else.
fn candidates<'a>(roots: &'a [String], path: &'a str) -> impl Iterator<Item = String> + 'a {
    let absolute = is_absolute(path);
    let tried = roots
        .iter()
        .filter(move |root| !absolute || within(root, path).is_some())
        .map(move |root| {
            if absolute {
                path.to_owned()
            } else {
                format!("{root}/{path}")
            }
        });
    // An absolute path is itself however many roots hold it.
    tried.take(if absolute { 1 } else { usize::MAX })
}

/// The files Markdown link `link` may name, by absolute path, in the order
/// they are tried: from `folder`, that of the file it is in, or for a
/// message from each of `roots` in turn; only those one of `roots` holds.
fn linked(roots: &[String], folder: Option<&str>, link: &FileUrl) -> Vec<String> {
    let from = match folder {
        Some(folder) if is_absolute(folder) => vec![folder.to_owned()],
        Some(folder) => vec![format!("{}/{folder}", roots[0])],
        None => roots.to_vec(),
    };
    let held = |file: &String| {
        let mut roots = roots.iter();
        roots.any(|root| root == file || within(root, file).is_some())
    };
    let mut files: Vec<String> = from
        .iter()
        .filter_map(|from| link.path_from(from))
        .filter(held)
        .collect();
    // An absolute path is itself however many roots there are.
    files.dedup();
    files
}

/// Which of `paths`, absolute, are files, through `host`.
///
/// # Errors
///
/// Says why if the machine can't be read.
async fn check(host: Result<Host, NoHost>, paths: &[String]) -> Result<HashSet<String>, String> {
    let host = host.map_err(|why| why.to_string())?;
    let is_file = host.is_file(paths).await.map_err(|why| why.to_string())?;
    Ok(paths
        .iter()
        .zip(is_file)
        .filter(|(_, is_file)| *is_file)
        .map(|(path, _)| path.clone())
        .collect())
}

/// Where in its line tool call `tool` names a file, and that file, as
/// written: the main argument of its card's `verb(argument)` line, when
/// that is one path, perhaps with a range of lines, as in
/// `read_file(src/main.rs:1-40)`, which goes to the first. The range is
/// that of the path and its first line, so `-40` stays after it.
pub(crate) fn card_target(tool: &ToolCall) -> Option<(Range<usize>, Target)> {
    let card = tool.card()?;
    if card.header() != tool.label() {
        return None;
    }
    primary_target(card.header(), card.primary()?)
}

/// Where in `header` its argument at `range` names a file, and that file,
/// as [`card_target`] says.
fn primary_target(header: &str, range: Range<usize>) -> Option<(Range<usize>, Target)> {
    let primary = header.get(range.clone())?;
    let first_line = primary.rsplit_once('-').and_then(|(head, last)| {
        let numbered = !last.is_empty() && last.bytes().all(|byte| byte.is_ascii_digit());
        (numbered && head.contains(':')).then_some(head)
    });
    let path = first_line.unwrap_or(primary);
    let target = Target::whole(path)?;
    Some((range.start..range.start + path.len(), target))
}

/// The paths message entry of a session mentions, part by part, as
/// found in the text whose [`text_hash`] is `hash`. Until they are found,
/// none.
#[derive(Default)]
struct Scanned {
    hash: u64,
    parts: Vec<Vec<Mention>>,
}

impl Scanned {
    /// `sources` with the paths `file` finds a file for written as links,
    /// labelled by those files, if they are the text the paths were found
    /// in; else as written, as their ranges are another text's.
    fn shown(&self, sources: &[&str], file: impl Fn(&str) -> Option<String>) -> Vec<String> {
        let parts = if self.hash == text_hash(sources) {
            self.parts.as_slice()
        } else {
            &[]
        };
        let confirmed: Vec<(&str, String)> = parts
            .iter()
            .flatten()
            .filter_map(|mention| {
                let path = mention.target.path.as_str();
                file(path).map(|file| (path, file))
            })
            .collect();
        let by_file = mention::labels(confirmed.iter().map(|(_, file)| file.as_str()));
        let labels: HashMap<&str, String> = confirmed
            .iter()
            .map(|(path, file)| (*path, by_file[file.as_str()].clone()))
            .collect();
        sources
            .iter()
            .enumerate()
            .map(|(part, source)| {
                let mentions = parts.get(part).map_or(&[][..], Vec::as_slice);
                mention::mark(source, mentions, &labels).unwrap_or_else(|| (*source).to_owned())
            })
            .collect()
    }
}

/// A hash of a message's Markdown parts, to know the text [`Scanned`]
/// found its paths in.
fn text_hash(parts: &[&str]) -> u64 {
    let mut hasher = DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

/// A path link a message's Markdown holds, as [`Plugin`] parses it.
struct Parsed {
    target: Target,
    label: SharedString,
    written: Written,
}

/// The Markdown plugin that draws the path links [`mention::mark`] wrote
/// in a message: each, while `links` knows its path is a file, as
/// [`link`] draws it; else its text as written.
pub(crate) struct Plugin {
    pub(crate) links: Entity<PathLinks>,
}

impl MarkdownPlugin for Plugin {
    fn name(&self) -> &'static str {
        "path-link"
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let mdast::Node::Link(link) = node else {
            return None;
        };
        let target = Target::from_url(&link.url)?;
        let [child] = link.children.as_slice() else {
            return None;
        };
        let (text, written) = match child {
            mdast::Node::Text(text) => (text.value.clone(), Written::Prose),
            mdast::Node::InlineCode(code) => (code.value.clone(), Written::Code),
            _ => return None,
        };
        let label = link.title.clone().unwrap_or_else(|| target.path.clone());
        let markdown = cx.node_source(child).unwrap_or(&text).to_owned();
        Some(
            MarkdownNode::new(
                "path-link",
                Parsed {
                    target,
                    label: label.into(),
                    written,
                },
            )
            .text(text.clone())
            .markdown(markdown)
            .accessibility_label(text),
        )
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let parsed = node.data::<Parsed>()?;
        // Only a path checked here: Markdown can hold such a link itself.
        let located = self.links.read(cx).resolve(&parsed.target)?;
        let start = node.source_range().map_or(0, |range| range.start);
        let size = match parsed.written {
            Written::Prose => context.font_size(),
            // Kit's inline code size (gpui-base `text/node.rs`).
            Written::Code => context.font_size() * 0.875,
        };
        let element = link(
            ElementId::from(SharedString::from(format!("path-link-{start}"))),
            &located,
            &parsed.label,
            Style {
                written: parsed.written,
                size,
            },
            &self.links,
            cx,
        );
        Some(InlineElement::new(element))
    }
}

/// How [`link`] sets its text.
#[derive(Clone, Copy)]
pub(crate) struct Style {
    pub(crate) written: Written,
    /// The text's size.
    pub(crate) size: Pixels,
}

/// A link to `located`'s file that reads `label`: the file's icon, and the label,
/// its folders dimmer, with `:line` after it, dimmer, if it has one. A
/// click shows the file ([`LinksEvent::Open`]); hovering shows its whole
/// path. Its accessibility label is that path.
pub(crate) fn link(
    id: ElementId,
    located: &Located,
    label: &str,
    style: Style,
    links: &Entity<PathLinks>,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let target = located.target();
    let (folders, name) = match label.rsplit_once('/') {
        Some((folders, name)) => (Some(format!("{folders}/")), name),
        None => (None, label),
    };
    let position = target.line.map(|line| match target.column {
        Some(column) => format!(":{line}:{column}"),
        None => format!(":{line}"),
    });
    let dim = |text: String| div().opacity(DIM).child(text);
    let whole: SharedString = target.display().into();
    let (open, links) = (located.clone(), links.clone());
    let (menu, menu_links) = (located.clone(), links.clone());
    div()
        .id(id)
        .test_support()
        .on_mouse_down(MouseButton::Right, move |event, _, cx| {
            cx.stop_propagation();
            menu_links.update(cx, |links, cx| {
                let file = links.file_link(&menu);
                cx.emit(LinksEvent::FileMenu {
                    file,
                    at: event.position,
                });
            });
        })
        .aria_label(whole.clone())
        .tooltip(crate::tooltip::unless_menu(move || {
            Tooltip::new(whole.clone())
        }))
        .child(
            Link::new("link")
                // Underlined only under the pointer.
                .text_decoration_none()
                .text_size(style.size)
                .when(style.written == Written::Code, |this| {
                    this.font_family(theme.mono_font_family.clone())
                })
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let open = open.clone();
                    links.update(cx, |_, cx| cx.emit(LinksEvent::Open(open)));
                })
                .child(
                    h_flex()
                        .gap(style.size * 0.2)
                        .child(
                            Icon::new(file_icon(name))
                                .with_size(style.size * 0.9)
                                .flex_shrink_0(),
                        )
                        .child(
                            h_flex()
                                .children(folders.map(dim))
                                .child(name.to_owned())
                                .children(position.map(dim)),
                        ),
                ),
        )
}

/// How much of the link's color its folders and line take.
const DIM: f32 = 0.65;

#[cfg(test)]
mod tests {
    use super::*;

    /// A tool line's path links with its first line, and the rest of a
    /// range of lines stays after it.
    #[test]
    fn a_tool_lines_path_keeps_its_range_of_lines() {
        let header = "read_file(src/main.rs:1-40)";
        let (range, target) = primary_target(header, 10..26).unwrap();
        assert_eq!(&header[range.end..], "-40)");
        assert_eq!(target.display(), "src/main.rs:1");
        let (range, _) = primary_target("edit(src/a.rs)", 5..13).unwrap();
        assert_eq!(range, 5..13);
    }

    /// A message's paths link only in the text they were found in: in
    /// any other, such as part of it a replay holds, their ranges are
    /// another text's, and it shows as written.
    #[test]
    fn paths_link_only_in_the_text_they_were_found_in() {
        let text = "See src/a.rs here.";
        let scanned = Scanned {
            hash: text_hash(&[text]),
            parts: vec![mention::scan(text)],
        };
        let file = |path: &str| Some(format!("/w/{path}"));
        let shown = scanned.shown(&[text], file);
        assert!(shown[0].contains("](rho-ui-path:src/a.rs"), "{shown:?}");
        assert_eq!(scanned.shown(&["See"], file), ["See"]);
    }

    /// A Markdown link goes to a file by its path, escaped or not, at the
    /// line written after it either way: from the folder of the file it is
    /// in, or in a message from each of the session's folders. One that
    /// leaves them all, or names no file, goes nowhere.
    #[test]
    fn a_link_goes_to_a_file() {
        type Case = (
            Option<&'static str>,
            &'static str,
            &'static [&'static str],
            (u32, u32),
        );
        let message = None;
        let docs = Some("docs");
        let unix: &[Case] = &[
            (
                message,
                "src/a.rs",
                &["/w/app/src/a.rs", "/w/lib/src/a.rs"],
                (0, 0),
            ),
            (
                message,
                "a.rs#L12",
                &["/w/app/a.rs", "/w/lib/a.rs"],
                (12, 0),
            ),
            (message, "../lib/a.rs", &["/w/lib/a.rs"], (0, 0)),
            (message, ".", &["/w/app", "/w/lib"], (0, 0)),
            (message, "../a.rs", &[], (0, 0)),
            (message, "%2e%2e/%2e%2e/etc/passwd", &[], (0, 0)),
            (message, "/etc/passwd", &[], (0, 0)),
            (message, "/w/app/a.rs#L12-L20", &["/w/app/a.rs"], (12, 0)),
            (message, "/w/app/a.rs#L12C3", &["/w/app/a.rs"], (12, 3)),
            (
                message,
                "/w/app/../lib/a.rs:12:3",
                &["/w/lib/a.rs"],
                (12, 3),
            ),
            (message, "file:///w/app/a%23.rs", &["/w/app/a#.rs"], (0, 0)),
            (docs, "a.md#setup", &["/w/app/docs/a.md"], (0, 0)),
            (docs, "my%20notes.md", &["/w/app/docs/my notes.md"], (0, 0)),
            (docs, "my notes.md", &["/w/app/docs/my notes.md"], (0, 0)),
            (docs, "../src/a.rs#L3", &["/w/app/src/a.rs"], (3, 0)),
            (docs, "../../../a.rs", &[], (0, 0)),
            (Some(""), "a.md", &["/w/app/a.md"], (0, 0)),
            (Some("100%:v1"), "a.md", &["/w/app/100%:v1/a.md"], (0, 0)),
            (Some("/w/lib/docs"), "../b.md", &["/w/lib/b.md"], (0, 0)),
        ];
        let windows: &[Case] = &[
            (message, r"C:\w\a.rs:4", &["C:/w/a.rs"], (4, 0)),
            (message, "file:///c:/w/a.rs", &["C:/w/a.rs"], (0, 0)),
            (
                Some("//srv/share/x"),
                "../b.md",
                &["//srv/share/b.md"],
                (0, 0),
            ),
            (Some("//srv/share/x"), "../../b.md", &[], (0, 0)),
            (Some("//srv/share/x"), "C:/w/b.md", &["C:/w/b.md"], (0, 0)),
        ];
        for (roots, cases) in [
            (["/w/app", "/w/lib"], unix),
            (["C:/w", "//srv/share"], windows),
        ] {
            let roots = roots.map(str::to_owned);
            for &(folder, url, files, at) in cases {
                let link = FileUrl::parse(url).expect(url);
                assert_eq!(linked(&roots, folder, &link), files, "{url} in {folder:?}");
                let number = |place: Option<NonZeroU32>| place.map_or(0, NonZeroU32::get);
                assert_eq!((number(link.line), number(link.column)), at, "{url}");
            }
        }
        for url in [
            "#setup",
            "https://example.com/a.rs",
            "mailto:me@example.com",
            "tel:5551234",
            "localhost:3000",
            "//example.com/a.rs",
            r"\\host\share\a.rs",
            "file://host/share/a.rs",
        ] {
            assert_eq!(FileUrl::parse(url), None, "{url}");
        }
    }

    /// A relative path is tried from the session's folder, then from each
    /// added directory in turn; an absolute one only where one of them
    /// holds it, folder by folder. Windows roots, however written, take
    /// the paths a text names on Windows, as [`Target::parse`] writes them,
    /// in either case.
    /// Lexical, so it runs the same on every platform.
    #[test]
    fn a_path_is_tried_from_each_root_in_turn() {
        let unix = ["/lead", "/w/api/", "/w/web"];
        let windows = [
            r"C:\lead",
            r"\\?\c:\w\api\",
            "C:/w/web",
            r"\\?\UNC\host\share",
        ];
        let cases: [(&[&str], &str, &[&str]); 11] = [
            (
                &unix,
                "src/a.rs",
                &["/lead/src/a.rs", "/w/api/src/a.rs", "/w/web/src/a.rs"],
            ),
            (&unix, "/w/web/src/a.rs", &["/w/web/src/a.rs"]),
            (&unix, "/w/apis/a.rs", &[]),
            (&unix, "/etc/hosts", &[]),
            (&unix, "/W/api/a.rs", &[]),
            (&["/"], "/etc/hosts", &["/etc/hosts"]),
            (
                &windows,
                "src/a.rs",
                &[
                    "C:/lead/src/a.rs",
                    "C:/w/api/src/a.rs",
                    "C:/w/web/src/a.rs",
                    "//host/share/src/a.rs",
                ],
            ),
            (
                &windows,
                "C:/w/api/docs/guide.md",
                &["C:/w/api/docs/guide.md"],
            ),
            (&windows, "C:/W/API/a.rs", &["C:/W/API/a.rs"]),
            (&windows, "C:/w/apis/a.rs", &[]),
            (&windows, "D:/w/api/a.rs", &[]),
        ];
        for (roots, path, want) in cases {
            let roots: Vec<String> = roots
                .iter()
                .map(|root| slashed_root(Path::new(root)))
                .collect();
            let tried: Vec<String> = candidates(&roots, path).collect();
            assert_eq!(tried, want, "{path} from {roots:?}");
        }
    }
}
