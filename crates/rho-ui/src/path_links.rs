//! File paths in a session's messages and tool calls, drawn as links to
//! the files: the file's icon ([`crate::attachments::file_icon`]) and its
//! name in the theme's link color, with the full path in a tooltip. A click
//! opens the file in the right panel's Files surface, at the line a
//! `path:42` names ([`LinksEvent::Open`]).
//!
//! Only a path that is a file in the session's folder, on the session's
//! machine, links: [`PathLinks`] checks the paths a session mentions, a
//! batch at a time, with [`EXISTS_SCRIPT`] there or the file system here,
//! and a text draws as written until its paths are checked. A message's
//! Markdown is given to Kit with its confirmed paths written as links
//! ([`mention::mark`]), which [`Plugin`] draws: a link is atomic in a line,
//! as Kit draws a plugin's node, and the rest of the text is Kit's own.

pub(crate) mod mention;

use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    hash::{DefaultHasher, Hash as _, Hasher as _},
    ops::Range,
    path::Path,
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
    IntoElement, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
};

pub(crate) use mention::{Mention, Target, Written};
use rho_ui_core::ToolCall;

use crate::{
    attachments::file_icon,
    folders::{find, Deadline, Reader},
    machines::Place,
    workspaces::Workspaces,
};

/// The POSIX `sh` script that says which of the paths given after its
/// first argument, a folder, are files from that folder: [`CHECKED`], then
/// each that is, ended by a NUL. It fails if the folder isn't one. Read
/// with [`parse_checked`]; [`check_here`] does the same here.
pub(crate) const EXISTS_SCRIPT: &str = r#"unset CDPATH
cd -- "$1" || exit
shift
printf 'rho-ui-exists\0'
for path; do
  if [ -f "$path" ]; then printf '%s\0' "$path"; fi
done
"#;

/// Printed before the files, so whatever a login file prints comes first
/// and is skipped.
const CHECKED: &[u8] = b"rho-ui-exists\0";

/// What is known of a path.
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
    Open(Target),
}

/// The paths a session's messages and tool calls mention, and which are
/// files in its folder.
pub(crate) struct PathLinks {
    place: Place,
    /// `place`'s path, as [`mention::scan`] takes it.
    folder: String,
    workspaces: Entity<Workspaces>,
    /// Per entry, the paths a message mentions: found off the UI thread,
    /// as finding them parses its Markdown, 60 ms for 531 real messages
    /// (605 KB) in a release build.
    mentions: Vec<Scanned>,
    known: HashMap<String, Known>,
    /// Paths waiting for the next check, which takes them all.
    queue: Vec<String>,
    /// Whether a check runs. One runs at a time: on a remote machine each
    /// is an ssh session on the shared connection, which runs only a few
    /// scripts at once, as [`crate::pictures::Pictures`] says.
    checking: bool,
}

impl EventEmitter<LinksEvent> for PathLinks {}

impl PathLinks {
    /// Checks paths in `place`, a session's folder.
    pub(crate) fn new(place: Place, workspaces: Entity<Workspaces>) -> Self {
        Self {
            folder: place.path.to_string_lossy().into_owned(),
            place,
            workspaces,
            mentions: Vec::new(),
            known: HashMap::new(),
            queue: Vec::new(),
            checking: false,
        }
    }

    /// The session's folder, as [`mention::scan`] takes it.
    pub(crate) fn folder(&self) -> &str {
        &self.folder
    }

    /// Whether `path`, from the session's folder, is known to be a file.
    pub(crate) fn is_file(&self, path: &str) -> bool {
        self.known.get(path) == Some(&Known::File)
    }

    /// Checks those of `paths` not checked yet. [`LinksEvent::Found`]
    /// says when some turn out to be files.
    pub(crate) fn want<'a>(
        &mut self,
        paths: impl IntoIterator<Item = &'a str>,
        cx: &mut Context<'_, Self>,
    ) {
        for path in paths {
            if !self.known.contains_key(path) {
                self.known.insert(path.to_owned(), Known::Checking);
                self.queue.push(path.to_owned());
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
        let folder = self.folder.clone();
        let sources: Vec<String> = parts.iter().map(|&part| part.to_owned()).collect();
        let scan = cx.background_spawn(async move {
            let scan = |source: &String| mention::scan(source, &folder);
            sources.iter().map(scan).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let parts = scan.await;
            let _ = this.update(cx, |this, cx| {
                // The entry changed, or went, while it was scanned.
                let Some(scanned) = this.mentions.get_mut(ix).filter(|it| it.hash == hash) else {
                    return;
                };
                let mentioned = parts.iter().flatten();
                let paths: Vec<String> = mentioned
                    .map(|mention| mention.target.path.clone())
                    .collect();
                scanned.parts = parts;
                if paths.iter().any(|path| this.is_file(path)) {
                    cx.emit(LinksEvent::Found(vec![ix]));
                }
                this.want(paths.iter().map(String::as_str), cx);
            });
        })
        .detach();
    }

    /// Forgets the paths entries from `from` on mention.
    pub(crate) fn forget_from(&mut self, from: usize) {
        self.mentions.truncate(from);
    }

    /// The message entries that mention a path `wanted` takes.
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
        let is_file = |path: &str| self.is_file(path);
        match self.mentions.get(ix) {
            Some(scanned) => scanned.shown(sources, is_file),
            None => sources.iter().map(|&source| source.to_owned()).collect(),
        }
    }

    /// Checks again the paths that weren't files, as a turn that ended
    /// may have written them.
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
        let reader = self.workspaces.read(cx).reader(&self.place.machine);
        let folder = self.place.path.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let found = check(reader, &folder, paths.clone(), &executor).await;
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
                    let entries = this.mentioning(|path| files.contains(path));
                    cx.emit(LinksEvent::Found(entries));
                }
                this.check_next(cx);
            });
        })
        .detach();
    }
}

/// Which of `paths`, from `folder`, are files, read through `reader`.
///
/// # Errors
///
/// As [`Reader::query`]: the machine isn't connected, `folder` isn't a
/// folder, or the script printed something else.
async fn check(
    reader: Reader,
    folder: &Path,
    paths: Vec<String>,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<HashSet<String>, String> {
    let mut args = vec![folder.as_os_str().to_owned()];
    args.extend(paths.iter().map(OsString::from));
    let folder = folder.to_path_buf();
    reader
        .query(
            executor,
            move || check_here(&folder, &paths),
            EXISTS_SCRIPT,
            args,
            Deadline::Script,
            |output| parse_checked(&output),
        )
        .await
}

/// Which of `paths`, from `folder`, are files on this machine, as
/// [`EXISTS_SCRIPT`] says there. Blocks; call it off the UI thread.
///
/// # Errors
///
/// Says why if `folder` isn't one.
fn check_here(folder: &Path, paths: &[String]) -> Result<HashSet<String>, String> {
    if !folder.is_dir() {
        return Err(format!("{} isn't a folder.", folder.display()));
    }
    Ok(paths
        .iter()
        .filter(|path| folder.join(path).is_file())
        .cloned()
        .collect())
}

/// The files [`EXISTS_SCRIPT`] printed.
fn parse_checked(output: &[u8]) -> Result<HashSet<String>, String> {
    let at = find(output, CHECKED).ok_or("The path check printed something else.")?;
    Ok(output[at + CHECKED.len()..]
        .split(|&byte| byte == 0)
        .filter(|field| !field.is_empty())
        .map(|field| String::from_utf8_lossy(field).into_owned())
        .collect())
}

/// Where in its line tool call `tool` names a file under `folder`, and
/// that file: the main argument of its card's `verb(argument)` line, when
/// that is one path, perhaps with a range of lines, as in
/// `read_file(src/main.rs:1-40)`, which goes to the first. The range is
/// that of the path and its first line, so `-40` stays after it.
pub(crate) fn card_target(tool: &ToolCall, folder: &str) -> Option<(Range<usize>, Target)> {
    let card = tool.card()?;
    if card.header() != tool.label() {
        return None;
    }
    primary_target(card.header(), card.primary()?, folder)
}

/// Where in `header` its argument at `range` names a file under `folder`,
/// and that file, as [`card_target`] says.
fn primary_target(
    header: &str,
    range: Range<usize>,
    folder: &str,
) -> Option<(Range<usize>, Target)> {
    let primary = header.get(range.clone())?;
    let first_line = primary.rsplit_once('-').and_then(|(head, last)| {
        let numbered = !last.is_empty() && last.bytes().all(|byte| byte.is_ascii_digit());
        (numbered && head.contains(':')).then_some(head)
    });
    let path = first_line.unwrap_or(primary);
    let target = Target::whole(path, folder)?;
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
    /// `sources` with the paths `is_file` confirms written as links, if
    /// they are the text the paths were found in; else as written, as
    /// their ranges are another text's.
    fn shown(&self, sources: &[&str], is_file: impl Fn(&str) -> bool) -> Vec<String> {
        let parts = if self.hash == text_hash(sources) {
            self.parts.as_slice()
        } else {
            &[]
        };
        let confirmed = parts
            .iter()
            .flatten()
            .map(|mention| mention.target.path.as_str())
            .filter(|path| is_file(path));
        let labels = mention::labels(confirmed);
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
        if !self.links.read(cx).is_file(&parsed.target.path) {
            return None;
        }
        let start = node.source_range().map_or(0, |range| range.start);
        let size = match parsed.written {
            Written::Prose => context.font_size(),
            // Kit's inline code size (gpui-base `text/node.rs`).
            Written::Code => context.font_size() * 0.875,
        };
        let element = link(
            ElementId::from(SharedString::from(format!("path-link-{start}"))),
            &parsed.target,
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

/// A link to `target` that reads `label`: the file's icon, and the label,
/// its folders dimmer, with `:line` after it, dimmer, if it has one. A
/// click shows the file ([`LinksEvent::Open`]); hovering shows its whole
/// path. Its accessibility label is that path.
pub(crate) fn link(
    id: ElementId,
    target: &Target,
    label: &str,
    style: Style,
    links: &Entity<PathLinks>,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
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
    let (open, links) = (target.clone(), links.clone());
    div()
        .id(id)
        .test_support()
        .aria_label(whole.clone())
        .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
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
        let (range, target) = primary_target(header, 10..26, "/w").unwrap();
        assert_eq!(&header[range.end..], "-40)");
        assert_eq!(target.display(), "src/main.rs:1");
        let (range, _) = primary_target("edit(src/a.rs)", 5..13, "/w").unwrap();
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
            parts: vec![mention::scan(text, "/w")],
        };
        let shown = scanned.shown(&[text], |_| true);
        assert!(shown[0].contains("](rho-ui-path:src/a.rs"), "{shown:?}");
        assert_eq!(scanned.shown(&["See"], |_| true), ["See"]);
    }

    /// Says which of the paths are files from the folder: not a folder,
    /// nor one that isn't there, nor one outside it; and fails for a
    /// folder that isn't there. `check` checks paths from a folder.
    fn finds_the_files(check: impl Fn(&Path, &[String]) -> Result<HashSet<String>, String>) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src/sub")).unwrap();
        std::fs::write(dir.path().join("src/a.rs"), "").unwrap();
        std::fs::write(dir.path().join("my file.md"), "").unwrap();
        let paths: Vec<String> = ["src/a.rs", "src/sub", "src/gone.rs", "my file.md", "-n"]
            .map(str::to_owned)
            .into();
        let found = check(dir.path(), &paths).unwrap();
        let want: HashSet<String> = ["src/a.rs", "my file.md"].map(str::to_owned).into();
        assert_eq!(found, want);
        assert!(
            check(&dir.path().join("gone"), &paths).is_err(),
            "no folder"
        );
    }

    #[test]
    fn checking_here_finds_the_files() {
        finds_the_files(check_here);
    }

    /// [`EXISTS_SCRIPT`], which checks a remote machine's paths, finds the
    /// same.
    #[cfg(unix)]
    #[test]
    fn the_exists_script_finds_the_files() {
        finds_the_files(|folder, paths| {
            let mut args = vec![folder.as_os_str().to_owned()];
            args.extend(paths.iter().map(OsString::from));
            crate::local::test::sh(EXISTS_SCRIPT, &args).and_then(|output| parse_checked(&output))
        });
    }
}
