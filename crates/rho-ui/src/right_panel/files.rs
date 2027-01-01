//! The Files surface: the files in the folder of the session its tab
//! belongs to, as a tree, and any one of them below it: text to edit
//! ([`edit`]), the rest previewed.
//! In a git repository it lists what git sees: tracked files
//! that are there, and untracked ones `.gitignore` doesn't leave out;
//! outside one, every file under the folder. It reads them on the
//! session's machine when it opens, when its session comes back on screen
//! or its turn ends ([`super::RightPanel`] says when), and on Refresh, and
//! the open file with them. A new list or text shows from where the reader
//! was, and a read that fails leaves the last one up, under why. A path link
//! in the transcript shows its file here ([`FilesSurface::reveal`]), at its
//! line, even one outside the folder, in one of the session's added
//! directories.

mod edit;
pub(super) mod keys;
mod markdown;
mod read;
mod tree;

use std::{collections::HashSet, ffi::OsStr, path::Path, sync::Arc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{TestSupportExt as _, TextSelection};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{default_context_menu, Editor, EditorState, Position, Rope},
    list::ListItem,
    native_menu::NativeMenu,
    resizable::{resizable_panel, v_resizable},
    spinner::Spinner,
    tooltip::Tooltip,
    tree::{tree, TreeEntry, TreeEvent, TreeState},
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, rems, AnyElement, AppContext as _, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, WeakEntity, Window,
};

use rho_ui_core::{Files, HostFile};

use self::edit::{indent_of, with_folders, Difference, ReadOnly};
use self::markdown::MarkdownPreview;
use self::read::{first_page, is_markdown, limit, Cut, Found, Part, Read};
use self::tree::{items, list, nodes_with, Node};
use super::{
    failed_read,
    follow::{follow, follow_offset, Followed},
    links::TabLinks,
    message, message_with_action,
    quoted_lines::{self, Line, Of},
    RefreshAt,
};
use crate::decoded::{self, Shape};
use crate::design::space;
use crate::{
    composer::{self, ComposerState, Quoted, Quotes},
    design::{IconLine, OnIconLine as _, TOOL},
    download,
    folders::{self, ReadError},
    held_menu::{Foot, HeldMenu},
    keys::in_page,
    machines::Place,
    path_links::{self, Located},
    row_keys::RowCursor,
    unsaved_files::{same_text, FileKey, Forms, Loaded, Now, Typed, Unsaved, UnsavedFiles},
    web_gaps::Gap,
    words::size,
    workspaces::{tilde, Workspaces},
    AddToPrompt,
};

/// What the file list shows.
enum Status {
    /// Nothing read yet.
    Loading,
    /// The last read failed with no files to show, and why.
    Failed(ReadError),
    /// The files in [`FilesSurface::tree`], which may be none; and if the
    /// last read failed since, why, which shows over them.
    Ready { failed: Option<ReadError> },
}

/// Which text of the open file [`FilesSurface::editor`] holds. It takes
/// another at the next render, as setting its text takes a window, which
/// reads finish without.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    /// The file's own, as read the so-manieth time ([`OpenFile::read_no`]).
    Read(u64),
    /// The file's own, from before the last read.
    Older,
    /// The user's, at this revision ([`crate::unsaved_files::Unsaved`]).
    Unsaved(u64),
}

/// The file opened from the tree, or from a path link.
struct OpenFile {
    /// From the session's folder, or absolute for a file outside it,
    /// which a path link opens, as [`folders::read_file`] takes it.
    path: SharedString,
    key: FileKey,
    /// `None` until the first read of it comes.
    read: Option<Result<Read, SharedString>>,
    /// Why the last read failed, if it did since the one that found
    /// [`Self::read`], which it shows over.
    failed: Option<SharedString>,
    /// The whole file, which an edit starts from; `None` until a read finds
    /// it, and while only a part of it was read.
    now: Option<Now>,
    /// Goes up with each read that found something else.
    read_no: u64,
    /// `None` while the editor holds another file, if any.
    shown: Option<Shown>,
    /// The version of the file whose text the editor last held, which what
    /// is typed there next edits. It is never a later one than the user saw.
    held: Option<Arc<Loaded>>,
    /// The editor's text, as last put there or taken from there.
    holds: Option<Rope>,
    /// What the user has unsaved there, if anything.
    typed: Typed,
    forms: Forms,
    /// Whether the user tried to type where they can't.
    tried: bool,
    difference: Option<Difference>,
    markdown: Option<Entity<MarkdownPreview>>,
    /// Which text [`Self::markdown`] shows, or will once it is parsed.
    previewed: Option<Shown>,
    parsing: Task<()>,
    source: bool,
    /// How much of it to show, if it is text.
    part: Part,
    /// How much of its text [`Self::read`] holds, unless all.
    cut: Option<Cut>,
    /// Whether [`FilesSurface::editor`] holds it unwrapped and uncolored, as
    /// it was once more than [`PAGE_STYLED`] in a page. It stays so, as only a
    /// new editor, with nothing to undo, could go back.
    plain: bool,
    /// The read under way; a newer one replaces it.
    load: Option<Task<()>>,
    /// Where to put the caret once the editor shows the text.
    jump: Option<Position>,
}

/// The Files surface of [`super::RightPanel`], for one session.
pub(super) struct FilesSurface {
    workspaces: Entity<Workspaces>,
    unsaved: Entity<UnsavedFiles>,
    /// The session's folder.
    place: Place,
    links: TabLinks,
    tree: Entity<TreeState>,
    /// The row the keyboard is at, which the tree selects.
    cursor: RowCursor<SharedString>,
    /// The menu open on a file of the tree.
    menu: Entity<HeldMenu>,
    /// The highlighted row's.
    foot: Foot,
    /// The folders opened in the tree, which a new list keeps open.
    expanded: HashSet<SharedString>,
    status: Status,
    /// The list in the tree, so a read that finds the same files leaves
    /// the tree, and its scroll position, alone.
    listing: Files,
    /// The files the tree shows though the listing lacks them, as they hold
    /// unsaved text: deleted, ignored by git, or outside the folder.
    unlisted: Vec<String>,
    /// The read under way; a newer one replaces it.
    load: Task<()>,
    /// Whether that read hasn't landed yet.
    reading: bool,
    /// The file showing below the tree, if any.
    open: Option<OpenFile>,
    /// A file to select in the tree once its list comes.
    revealing: Option<SharedString>,
    /// Shows the open file; made at the first render that needs it, as
    /// making one takes a window.
    editor: Option<(Entity<EditorState>, Subscription)>,
    _subscriptions: [Subscription; 4],
}

impl FilesSurface {
    pub(super) fn new(
        workspaces: Entity<Workspaces>,
        unsaved: Entity<UnsavedFiles>,
        place: Place,
        links: TabLinks,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        cx.on_release(|this: &mut Self, cx| this.release_preview(cx))
            .detach();
        let tree = cx.new(|cx| TreeState::new(cx));
        let subscriptions = [
            cx.subscribe(&tree, |this: &mut Self, _, event: &TreeEvent, _| {
                match event {
                    TreeEvent::Expanded(id) => this.expanded.insert(id.clone()),
                    TreeEvent::Collapsed(id) => this.expanded.remove(id),
                };
            }),
            cx.observe(&tree, |this: &mut Self, _, cx| {
                this.follow_selection(cx);
                cx.notify();
            }),
            cx.observe(&unsaved, |this: &mut Self, _, cx| this.list_unsaved(cx)),
            cx.subscribe(&unsaved, |this: &mut Self, _, saved, cx| {
                this.saved(saved, cx);
            }),
        ];
        let mut this = Self {
            workspaces,
            unsaved,
            place,
            links,
            tree,
            cursor: RowCursor::new(cx),
            menu: cx.new(|_| HeldMenu::default()),
            foot: Foot::default(),
            expanded: HashSet::new(),
            status: Status::Loading,
            listing: Files::default(),
            unlisted: Vec::new(),
            load: Task::ready(()),
            reading: false,
            open: None,
            revealing: None,
            editor: None,
            _subscriptions: subscriptions,
        };
        this.reload(cx);
        this
    }

    /// Reads the file list again, and the open file, keeping what shows
    /// until they come.
    pub(super) fn reload(&mut self, cx: &mut Context<'_, Self>) {
        let place = &self.place;
        let host = self.workspaces.read(cx).host(&place.machine);
        let folder = place.path.clone();
        let executor = cx.background_executor().clone();
        self.load = cx.spawn(async move |this, cx| {
            let read = list(host, folder, executor).await;
            let _ = this.update(cx, |this, cx| this.listed(read, cx));
        });
        self.reading = true;
        cx.notify();
        if let Some(path) = self.open.as_ref().map(|open| open.path.clone()) {
            self.read_file(path, cx);
        }
    }

    fn listed(&mut self, read: Result<(Files, Vec<Node>), ReadError>, cx: &mut Context<'_, Self>) {
        self.reading = false;
        self.status = match read {
            Ok((listing, nodes)) => {
                let unlisted = self.unlisted_in(&listing, cx);
                if listing != self.listing || unlisted != self.unlisted {
                    let nodes = if unlisted.is_empty() {
                        nodes
                    } else {
                        nodes_with(&listing.paths, &unlisted)
                    };
                    self.set_nodes(&nodes, cx);
                    self.listing = listing;
                    self.unlisted = unlisted;
                }
                Status::Ready { failed: None }
            }
            Err(why) => {
                // As once its folder is gone, which leaves the unsaved text.
                self.list_unlisted(cx);
                match self.status {
                    Status::Loading | Status::Failed(_) if self.unlisted.is_empty() => {
                        Status::Failed(why)
                    }
                    _ => Status::Ready { failed: Some(why) },
                }
            }
        };
        if let Some(path) = self.revealing.take() {
            self.select(&path, cx);
        }
        cx.notify();
    }

    /// The files with unsaved text that `listing` lacks.
    fn unlisted_in(&self, listing: &Files, cx: &gpui_kit::App) -> Vec<String> {
        let mut files = self.unsaved_here(cx);
        files.retain(|file| !listing.paths.contains(file));
        files.sort();
        files
    }

    /// Gives a file with unsaved text a row, even once it is gone.
    fn list_unsaved(&mut self, cx: &mut Context<'_, Self>) {
        cx.notify();
        if matches!(self.status, Status::Ready { .. }) {
            self.list_unlisted(cx);
        }
        let edited = self.edit(cx).is_some();
        let Some(open) = self.open.as_mut().filter(|_| edited) else {
            return;
        };
        // An edit is over all of a file, however much the file grows.
        if open.cut.is_some() && open.part != Part::All {
            self.show_all(cx);
        } else if matches!(open.part, Part::First { .. }) {
            open.part = Part::All;
        }
    }

    fn list_unlisted(&mut self, cx: &mut Context<'_, Self>) {
        let unlisted = self.unlisted_in(&self.listing, cx);
        if unlisted != self.unlisted {
            let nodes = nodes_with(&self.listing.paths, &unlisted);
            self.set_nodes(&nodes, cx);
            self.unlisted = unlisted;
        }
    }

    fn set_nodes(&mut self, nodes: &[Node], cx: &mut Context<'_, Self>) {
        let items = items(nodes, &self.expanded);
        let place = self.cursor.index().filter(|_| self.cursor.has_keyboard());
        self.tree.update(cx, |tree, cx| {
            // The tree forgets which row it selects.
            let selected = tree.selected_item().map(|item| item.id.clone());
            tree.set_items(items, cx);
            let ix = selected
                .and_then(|id| tree.index_of(&id))
                // It's gone: the keyboard, if the tree had it
                // as last drawn, goes to the row in its place,
                // or the last.
                .or_else(|| (0..=place?).rev().find(|&ix| tree.entry(ix).is_some()));
            tree.set_selected_index(ix, cx);
        });
    }

    /// Shows the file `located` names below the tree, its caret at
    /// its line, and selects its row in the tree, opening the folders down
    /// to it. A file the tree doesn't list, as one git ignores or one
    /// outside the folder, named by its absolute path, shows all the same,
    /// with no row selected.
    pub(super) fn reveal(&mut self, located: &Located, cx: &mut Context<'_, Self>) {
        let target = located.target();
        let path = SharedString::from(target.path.clone());
        match self.status {
            Status::Ready { .. } => self.select(&path, cx),
            Status::Loading | Status::Failed(_) => self.revealing = Some(path.clone()),
        }
        if self.open.as_ref().is_none_or(|open| open.path != path) {
            self.open_file(path.clone(), cx);
        }
        let mut more = false;
        if let Some(open) = &mut self.open {
            let zero_based =
                |number: Option<std::num::NonZeroU32>| number.map_or(0, |n| n.get() - 1);
            open.source = target.line.is_some();
            open.jump = target
                .line
                .map(|line| Position::new(line.get() - 1, zero_based(target.column)));
            // The read under way, if any, takes it from here.
            if let (Part::First { reach }, Some(at)) = (&mut open.part, open.jump) {
                *reach = at.line.max(*reach);
                more = open.lacks(at) && !open.is_reading();
            }
        }
        if more {
            self.read_file(path, cx);
        }
        cx.notify();
    }

    /// Selects `path`'s row in the tree, if it lists it, opening the
    /// folders down to it, which stay open.
    fn select(&mut self, path: &SharedString, cx: &mut Context<'_, Self>) {
        let listed = self.tree.update(cx, |tree, cx| {
            tree.reveal_item(path, ScrollStrategy::Center, cx);
            let ix = tree.index_of(path);
            tree.set_selected_index(ix, cx);
            ix.is_some()
        });
        if listed {
            let folders = path.match_indices('/').map(|(at, _)| path[..at].to_owned());
            self.expanded.extend(folders.map(SharedString::from));
        }
    }

    /// Shows the file at `path`, from the session's folder or absolute, below the tree.
    fn open_file(&mut self, path: SharedString, cx: &mut Context<'_, Self>) {
        self.release_preview(cx);
        let key = self.key(&path);
        let edited = self.unsaved.read(cx).get(&key).is_some();
        self.open = Some(OpenFile {
            path: path.clone(),
            key,
            read: None,
            failed: None,
            now: None,
            read_no: 0,
            shown: None,
            held: None,
            holds: None,
            typed: Typed::Text,
            forms: Forms::default(),
            tried: false,
            difference: None,
            markdown: None,
            previewed: None,
            parsing: Task::ready(()),
            source: false,
            part: match (in_page(cx), edited) {
                (true, false) => Part::First { reach: 0 },
                (true, true) => Part::All,
                (false, _) => Part::Whole,
            },
            cut: None,
            plain: false,
            load: None,
            jump: None,
        });
        self.read_file(path, cx);
    }

    /// Reads the open file at `path` again.
    fn read_file(&mut self, path: SharedString, cx: &mut Context<'_, Self>) {
        let Some(open) = &mut self.open else {
            return;
        };
        let place = &self.place;
        let host = self.workspaces.read(cx).host(&place.machine);
        let folder = place.path.clone();
        let executor = cx.background_executor().clone();
        let (key, saves) = (open.key.clone(), self.unsaved.read(cx).saves(&open.key));
        // Not read only to say that it can't show.
        if in_page(cx) && language(&path).eq_ignore_ascii_case("pdf") {
            return self.file_read(&path, Ok(Found::other(Read::PdfInPage)), cx);
        }
        open.load = Some(cx.spawn(async move |this, cx| {
            let file = folders::read_file(host, &folder, &path, limit(&path)).await;
            // As it is now: a link may have asked for more since.
            let part = this.read_with(cx, |this, _| {
                this.open.as_ref().map_or(Part::Whole, |open| open.part)
            });
            let part = part.unwrap_or(Part::Whole);
            let read = match file {
                Ok(HostFile::Bytes(bytes)) if bytes.starts_with(b"%PDF-") => {
                    executor
                        .spawn(async move { first_page(bytes).await.map(Found::other) })
                        .await
                }
                Ok(file) => executor.spawn(async move { Read::find(file, part) }).await,
                Err(why) => Err(why.to_string()),
            };
            let _ = this.update(cx, |this, cx| {
                // It may be from before a save that landed meanwhile.
                if this.unsaved.read(cx).saves(&key) != saves {
                    if this.open.as_ref().is_some_and(|open| open.path == path) {
                        this.read_file(path, cx);
                    }
                    return;
                }
                this.file_read(&path, read, cx);
                // A link asked for a line past this part as it was made.
                let behind = this.open.as_ref().is_some_and(|open| {
                    open.path == path
                        && open.part != part
                        && open.jump.is_some_and(|at| open.lacks(at))
                });
                if behind {
                    this.read_file(path, cx);
                }
            });
        }));
        cx.notify();
    }

    fn file_read(
        &mut self,
        path: &SharedString,
        read: Result<Found, String>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(open) = self.open.as_mut().filter(|open| open.path == *path) else {
            return;
        };
        cx.notify();
        open.load = None;
        open.failed = None;
        let read = read.map(|found| {
            open.cut = found.cut;
            open.now = found.now;
            found.read
        });
        if let (Ok(_), Some(now)) = (&read, &open.now) {
            self.unsaved
                .update(cx, |files, cx| files.found(&open.key, now, cx));
        }
        let read = match (&open.read, read) {
            (Some(Ok(_)), Err(why)) => {
                open.failed = Some(why.into());
                return;
            }
            (Some(Ok(old)), Ok(new)) if old.shows_as(&new) => return,
            (_, read) => read.map_err(SharedString::from),
        };
        open.release_image(cx);
        open.read_no += 1;
        open.read = Some(read);
        // Now, not as it is next drawn, which may be a while in a hidden tab.
        self.settle_preview(cx);
    }

    fn release_preview(&mut self, cx: &mut gpui_kit::App) {
        if let Some(open) = &self.open {
            open.release_image(cx);
        }
        self.open = None;
    }

    /// Restores the full-height tree.
    fn close_file(&mut self, cx: &mut Context<'_, Self>) {
        self.release_preview(cx);
        cx.notify();
    }

    /// Shows all of the open file, which a page showed the first part of.
    fn show_all(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(open) = &mut self.open {
            open.part = Part::All;
            open.tried = false;
            let path = open.path.clone();
            self.read_file(path, cx);
        }
    }

    /// Downloads the open file.
    fn download(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(open) = &self.open {
            let host = self.workspaces.read(cx).host(&self.place.machine);
            let path = path_links::absolute(&self.place.path, &open.path);
            download::file(host, &self.place.machine, path, window, cx);
        }
    }

    /// The lines selected in the editor, by whole lines as a message quotes
    /// them.
    fn selected_in(&self, open: &OpenFile, cx: &gpui_kit::App) -> Option<Quoted> {
        let editor = self.editor.as_ref()?.0.read(cx);
        let range = editor.selected_range();
        if range.is_empty() || open.shown.is_none() {
            return None;
        }
        let text = editor.value();
        let first = text[..range.start].matches('\n').count();
        // A line selected with its end isn't the next one too.
        let selected = &text[range];
        let selected = selected.strip_suffix('\n').unwrap_or(selected);
        let last = first + selected.matches('\n').count();
        let lines: Vec<_> = (text.split('\n').enumerate())
            .skip(first)
            .take(last - first + 1)
            .map(|(ix, text)| Line {
                number: ix + 1,
                is_removed: false,
                text,
            })
            .collect();
        self.place_of(open, cx).quote(&lines)
    }

    fn place_of<'a>(&self, open: &'a OpenFile, cx: &gpui_kit::App) -> quoted_lines::Place<'a> {
        quoted_lines::Place {
            path: &open.path,
            of: if self.edit(cx).is_some() {
                Of::Unsaved
            } else {
                Of::File
            },
            language: language(&open.path),
        }
    }

    /// The open file's path and the text its preview shows, for UI tests.
    #[cfg(test)]
    pub(super) fn open_file_text(&self, cx: &gpui_kit::App) -> Option<(String, String)> {
        let open = self.open.as_ref()?;
        if let Some(preview) = open.markdown.as_ref().filter(|_| !open.source) {
            return Some((open.path.to_string(), preview.read(cx).text().to_owned()));
        }
        let (editor, _) = self.editor.as_ref()?;
        let text = (open.shown == self.latest(cx)).then(|| editor.read(cx).value())?;
        Some((open.path.to_string(), text.to_string()))
    }

    /// The editor of the open file, for UI tests.
    #[cfg(test)]
    pub(super) fn file_editor(&self) -> Option<Entity<EditorState>> {
        self.editor.as_ref().map(|(editor, _)| editor.clone())
    }

    /// The text to show.
    fn latest(&self, cx: &gpui_kit::App) -> Option<Shown> {
        let open = self.open.as_ref()?;
        let edit = self.unsaved.read(cx).get(&open.key);
        Some(edit.map_or(Shown::Read(open.read_no), |edit| {
            Shown::Unsaved(edit.revision)
        }))
    }

    /// The first line that the open file's preview draws whole, for UI
    /// tests.
    #[cfg(test)]
    pub(super) fn top_line(&self, cx: &gpui_kit::App) -> Option<String> {
        let open = self.open.as_ref()?;
        if let Some(preview) = open.markdown.as_ref().filter(|_| !open.source) {
            return preview.read(cx).top_line(cx);
        }
        let editor = self.editor.as_ref()?.0.read(cx);
        let top = editor.scroll_offset().y;
        let row = editor.line_height()?;
        let map = editor.display_map();
        let text = editor.value();
        let mut lines = text.split('\n').enumerate();
        let (_, line) = lines
            .find(|(ix, _)| row * map.buffer_line_to_display_row(*ix) + top >= Pixels::ZERO)?;
        Some(line.to_owned())
    }

    /// Why the last listing failed, if it did, for UI tests.
    #[cfg(test)]
    pub(super) fn failure(&self) -> Option<ReadError> {
        match &self.status {
            Status::Failed(why) => Some(why.clone()),
            Status::Ready { failed } => failed.clone(),
            Status::Loading => None,
        }
    }

    /// Where the open file's caret is, from 0, and the file the tree
    /// selects, for UI tests.
    #[cfg(test)]
    pub(super) fn caret(&self, cx: &gpui_kit::App) -> Option<(u32, u32, Option<String>)> {
        let at = self.editor.as_ref()?.0.read(cx).cursor_position();
        let selected = self
            .tree
            .read(cx)
            .selected_item()
            .map(|item| item.id.to_string());
        Some((at.line, at.character, selected))
    }

    /// The folder's name and how many files it holds, and Refresh.
    fn render_summary(&self, window: &Window, cx: &Context<'_, Self>) -> impl IntoElement {
        let count = self.listing.paths.len();
        let mut text = match count {
            1 => "1 file".to_owned(),
            count => format!("{count} files"),
        };
        if self.listing.truncated {
            text = format!("First {text} (truncated)");
        }
        let folder = self
            .place
            .path
            .file_name()
            .map_or_default(|name| name.to_string_lossy().into_owned());
        let line = IconLine::of(rems(0.75), window, cx);
        let theme = cx.theme();
        h_flex()
            .id("files-summary")
            .test_support()
            .aria_label(text.clone())
            .flex_shrink_0()
            .gap(space::SIBLING)
            .pl_4()
            .pr_3()
            .py_1()
            .border_b_1()
            .border_color(theme.border)
            .text_color(theme.muted_foreground)
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .on_icon_line(line)
                    .child(folder),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .on_icon_line(line)
                    .child(text),
            )
            .child(self.refresh_button(RefreshAt::Toolbar, cx))
    }

    fn refresh_button(&self, at: RefreshAt, cx: &Context<'_, Self>) -> Button {
        super::refresh_button("files-refresh", at)
            .loading(self.reading)
            .on_click(cx.listener(|this, _, _, cx| this.reload(cx)))
    }

    /// The tree of files; a click on a file opens it, and a right click
    /// opens its menu.
    fn render_tree(&self, window: &Window, cx: &Context<'_, Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let muted = cx.theme().muted_foreground;
        let (links, folder) = (self.links.clone(), self.place.path.clone());
        let (held, foot) = (self.menu.clone(), self.foot.clone());
        let unsaved = with_folders(self.unsaved_here(cx));
        let tree = tree(&self.tree, move |_, entry, _, _, cx| {
            let marked = unsaved.contains(entry.item().id.as_str()) && !entry.is_expanded();
            let mark = marked.then(|| edit::dot("files-row-unsaved", cx));
            let row = render_entry(entry, &view, muted, mark);
            let Some(view) = view.upgrade() else {
                return row;
            };
            let (view, id) = (view.read(cx), &entry.item().id);
            let row = view.cursor.mark(row, id, cx);
            if view.cursor.at() == Some(id) {
                view.foot.of(row)
            } else {
                row
            }
        })
        .context_menu(move |_, entry, none, window, cx| {
            if !entry.is_folder() {
                let file = |menu, _: &mut Window, cx: &mut Context<'_, _>| {
                    links.file_menu(
                        crate::link_menu::FileMenu::Tree,
                        &folder,
                        &entry.item().id,
                        menu,
                        cx,
                    )
                };
                foot.open(&held, file, window, cx);
            }
            none
        });
        let tree = div().id("files-tree").size_full().child(tree);
        self.keyed(tree, window, cx)
    }

    fn render_preview(
        open: &mut OpenFile,
        editor: &mut Option<(Entity<EditorState>, Subscription)>,
        unsaved: &Entity<UnsavedFiles>,
        read_only: Option<&ReadOnly>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let edit = unsaved.read(cx).get(&open.key);
        if let Some(difference) = Self::render_difference(open, edit) {
            return difference;
        }
        // The user's text shows whatever a read of the file says.
        let latest = edit.map_or(Shown::Read(open.read_no), |edit| {
            Shown::Unsaved(edit.revision)
        });
        if let Some(len) = open.text_len(edit) {
            if open.previews(edit) && !open.source {
                return Self::render_markdown(open);
            }
            // Text too long to preview stays in the editor once it isn't.
            open.source = true;
            let text = (open.shown != Some(latest)).then(|| match (edit, &open.read) {
                (Some(edit), _) => edit.text.to_string(),
                (None, Some(Ok(read))) => read.text().map_or_default(ToString::to_string),
                (None, _) => String::new(),
            });
            let plain = open.part.shows_plain(len);
            return Self::render_text(open, (latest, text, plain), editor, read_only, window, cx);
        }
        let page = in_page(cx);
        let offer = page.then(|| {
            Button::new("files-message-download")
                .outline()
                .with_size(TOOL)
                .icon(Icon::new(Lucide::Download))
                .label("Download")
                .on_click(cx.listener(|this, _, window, cx| this.download(window, cx)))
                .into_any_element()
        });
        match &open.read {
            None => message("Reading the file…", Some(Spinner::new().into_any_element())),
            Some(Err(why)) => {
                let retry = super::refresh_button("files-open-refresh", RefreshAt::Message)
                    .loading(open.is_reading())
                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx)));
                message_with_action(why.clone(), None, Some(retry.into_any_element()))
            }
            Some(Ok(Read::Gone)) => message("This file isn't there anymore.", None),
            Some(Ok(Read::PdfInPage)) => message_with_action(Gap::Pdf.why(), None, offer),
            Some(Ok(Read::Binary)) => {
                message_with_action("No preview for this file type", None, offer)
            }
            Some(Ok(Read::TooLarge)) => message_with_action(
                format!(
                    "This file is over {} MiB, too large to show here.",
                    limit(&open.path) >> 20
                ),
                None,
                offer,
            ),
            Some(Ok(Read::Image(preview) | Read::Pdf(preview))) => {
                // Kit has no uncropped, fit-to-pane image tile.
                div()
                    .id("files-image")
                    .test_support()
                    .aria_label(preview.label())
                    .size_full()
                    .p_3()
                    .child(decoded::playing(&preview.image(), Shape::default(), || {
                        message("Could not decode this image.", None)
                    }))
                    .into_any_element()
            }
            // Shown above.
            Some(Ok(Read::Text(_))) => div().into_any_element(),
        }
    }

    fn render_markdown(open: &OpenFile) -> AnyElement {
        if open.markdown.is_none() {
            return message("Reading the file…", Some(Spinner::new().into_any_element()));
        }
        div()
            .size_full()
            .id("files-markdown")
            .test_support()
            .px_4()
            .py_3()
            .text_sm()
            .children(open.markdown.clone())
            .into_any_element()
    }

    /// The latest text of `open`, the file's or the user's, in the editor,
    /// which takes `text` unless it holds it already, unstyled if `plain`.
    fn render_text(
        open: &mut OpenFile,
        (latest, text, plain): (Shown, Option<String>, bool),
        editor: &mut Option<(Entity<EditorState>, Subscription)>,
        read_only: Option<&ReadOnly>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        // A new editor wraps a file as it is drawn, one that held another
        // file all at once, which would block a page.
        if in_page(cx) && open.shown.is_none() {
            *editor = None;
        }
        let (editor, _) = editor.get_or_insert_with(|| {
            let editor = cx.new(|cx| {
                let mut editor = EditorState::new(window, cx)
                    .folding(false)
                    .auto_close(false);
                editor.set_highlighter_factory(crate::highlight::editor(), cx);
                editor
            });
            let edited = cx.observe(&editor, |this: &mut Self, editor, cx| {
                this.edited(&editor, cx);
            });
            (editor, edited)
        });
        let shown = open.shown;
        let takes = text.filter(|text| shown.is_none() || !same_text(editor.read(cx).text(), text));
        // A word being composed ends in the text it began in, and what was typed
        // since `edited` last heard is the user's.
        let waits = takes.is_some() && shown.is_some() && {
            let editor = editor.read(cx);
            editor.is_composing() || open.holds.as_ref() != Some(editor.text())
        };
        if !waits {
            open.shown = Some(latest);
        }
        if let Some(text) = takes.filter(|_| !waits) {
            let unstyles = plain && !open.plain;
            open.plain |= plain;
            let unstyle =
                |editor: &mut EditorState, window: &mut Window, cx: &mut Context<'_, _>| {
                    if unstyles {
                        editor.set_highlighter("text", cx);
                        editor.set_soft_wrap(false, window, cx);
                    }
                };
            editor.update(cx, |editor, cx| {
                if shown.is_some() {
                    return replace_text(editor, &text, unstyle, window, cx);
                }
                editor.set_highlighter(language(&open.path).to_owned(), cx);
                editor.set_tab_size(indent_of(&text), cx);
                unstyle(editor, window, cx);
                editor.set_value(text, window, cx);
            });
            open.holds = Some(editor.read(cx).text().clone());
            composer::offer_anew(&cx.entity(), window, cx);
        }
        if !waits && matches!(latest, Shown::Read(_)) {
            let now = open.now.as_ref().and_then(Now::text).cloned();
            open.hold(now.as_ref());
        }
        // A line past the part shown waits for the read that has it.
        let comes = open.is_reading() && open.jump.is_some_and(|at| open.lacks(at));
        if let Some(at) = open.jump.take_if(|_| !comes) {
            editor.update(cx, |editor, cx| editor.set_cursor_position(at, window, cx));
        }
        let text = div().id("files-text").test_support().size_full().child(
            Editor::new(editor)
                .readonly(read_only.is_some())
                .context_menu(context_menu(cx.weak_entity()))
                .bordered(false)
                .h_full()
                .aria_label(open.path.clone()),
        );
        Self::editable(text, read_only, cx).into_any_element()
    }

    /// That only the first part of `open` shows, and Show all.
    fn render_cut(open: &OpenFile, cut: Cut, cx: &Context<'_, Self>) -> impl IntoElement {
        let bytes = |bytes| size(u64::try_from(bytes).unwrap_or(u64::MAX));
        h_flex()
            .id("files-cut")
            .test_support()
            .flex_shrink_0()
            .gap(space::SIBLING)
            .px_4()
            .py_1()
            .text_xs()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_color(cx.theme().muted_foreground)
            .child(format!("First {} of {}", bytes(cut.shown), bytes(cut.of)))
            .child(
                Button::new("files-show-all")
                    .ghost()
                    .with_size(TOOL)
                    .label("Show all")
                    .loading(open.is_reading() && open.part == Part::All)
                    .on_click(cx.listener(|this, _, _, cx| this.show_all(cx))),
            )
    }

    /// Downloads the open file, from a page.
    fn download_button(cx: &Context<'_, Self>) -> Button {
        Button::new("files-download")
            .ghost()
            .with_size(TOOL)
            .icon(Icon::new(Lucide::Download))
            .accessibility_label("Download")
            .tooltip("Download")
            .on_click(cx.listener(|this, _, window, cx| this.download(window, cx)))
    }

    /// The open file's name and folder, and what can be done with it.
    fn render_header(
        open: &OpenFile,
        edit: Option<&Unsaved>,
        home: Option<&Path>,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> impl IntoElement {
        let (name, folder) = header_parts(&open.path, home);
        let whole = open.path.clone();
        let line = IconLine::of(rems(0.75), window, cx);
        let theme = cx.theme();
        h_flex()
            .id("files-open-file")
            .test_support()
            .flex_shrink_0()
            .gap_1()
            .pl_2()
            .pr_3()
            .py_1()
            .text_xs()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .id("files-open-path")
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .on_icon_line(line)
                    .tooltip(crate::tooltip::unless_menu(move || {
                        Tooltip::new(whole.clone())
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            // Keep the file's name.
                            .text_ellipsis_start()
                            .when(folder.is_some(), gpui_kit::Styled::flex_shrink_0)
                            .child(name),
                    )
                    .children(folder.map(|folder| {
                        let folder = div().min_w_0().truncate().child(folder);
                        folder.text_color(theme.muted_foreground)
                    }))
                    .children(edit.map(|_| edit::dot("files-unsaved", cx))),
            )
            .when(matches!(open.read, Some(Ok(Read::Pdf(_)))), |row| {
                row.child("Page 1")
            })
            .children(edit.map_or_default(|edit| Self::edit_buttons(edit, cx)))
            .when(open.previews(edit), |row| {
                let (icon, label) = if open.source {
                    (Lucide::Eye, "Preview Markdown")
                } else {
                    (Lucide::FileCode, "Show source")
                };
                row.child(
                    Button::new("files-toggle-source")
                        .ghost()
                        .with_size(TOOL)
                        .icon(Icon::new(icon))
                        .accessibility_label(label)
                        .tooltip(label)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(open) = &mut this.open {
                                open.source = !open.source;
                                cx.notify();
                            }
                        })),
                )
            })
            .when(in_page(cx), |row| row.child(Self::download_button(cx)))
            .child(
                Button::new("files-close")
                    .ghost()
                    .with_size(TOOL)
                    .icon(Icon::new(Lucide::X))
                    .accessibility_label("Close preview")
                    .on_click(cx.listener(|this, _, _, cx| this.close_file(cx))),
            )
    }

    /// The selected file below the tree.
    fn render_file(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        self.settle_preview(cx);
        let read_only = self.read_only(cx);
        let open = self.open.as_mut()?;
        let (editor, unsaved) = (&mut self.editor, &self.unsaved);
        let body = Self::render_preview(open, editor, unsaved, read_only.as_ref(), window, cx);
        let files = self.unsaved.read(cx);
        let edit = files.get(&open.key);
        let notice = Self::notice(
            open,
            edit,
            read_only,
            (&self.place.machine, files.kept()),
            cx,
        );
        let failed = open.failed.as_ref().map(|why| {
            let retry = cx.listener(|this, _, _, cx| this.reload(cx));
            failed_read("files-open", why.clone(), |button| {
                button.loading(open.is_reading()).on_click(retry)
            })
        });
        let cut = open.cut.filter(|_| edit.is_none() && notice.is_none());
        let cut = cut.map(|cut| Self::render_cut(open, cut, cx));
        let home = self.workspaces.read(cx).home(&self.place.machine);
        let header = Self::render_header(open, edit, home.as_deref(), window, cx);
        let text = format!("{}-{}", open.path, open.source);
        let root = composer::follow(v_flex().relative(), self, &text, window, cx);
        Some(
            root.size_full()
                .child(header)
                .children(failed)
                .children(notice)
                .children(cut)
                .child(div().flex_1().min_h_0().child(body))
                .into_any_element(),
        )
    }
}

/// The editor's own menu, and **Add to prompt** for what is selected.
fn context_menu(
    files: WeakEntity<FilesSurface>,
) -> impl Fn(NativeMenu, &mut Window, &mut gpui_kit::App) -> NativeMenu {
    move |menu, _, cx| {
        let Some(files) = files.upgrade() else {
            return menu;
        };
        let files = files.read(cx);
        let Some((editor, _)) = &files.editor else {
            return menu;
        };
        let editor = editor.read(cx);
        let menu = default_context_menu(menu, editor.context_menu_capabilities());
        if files.composer(cx).is_none() {
            return menu;
        }
        let is_empty = editor.selected_range().is_empty();
        menu.separator()
            .menu_with_disabled("Add to prompt", is_empty, Box::new(AddToPrompt))
    }
}

/// What the open file's header reads: its path from the folder, or for a
/// file outside it, at `path` absolute, its name and then the folder it
/// is in, `~` for `home`, so a long path still shows the name.
fn header_parts(path: &str, home: Option<&Path>) -> (String, Option<String>) {
    let file = Path::new(path);
    match (file.has_root(), file.parent(), file.file_name()) {
        (true, Some(folder), Some(name)) => (
            name.to_string_lossy().into_owned(),
            Some(tilde(folder, home)),
        ),
        _ => (path.to_owned(), None),
    }
}

/// A row of the tree: a folder's icon, open or shut, or a file's, and its
/// name, indented by its depth. A file's row opens it in `view`.
fn render_entry(
    entry: &TreeEntry,
    view: &WeakEntity<FilesSurface>,
    muted: gpui_kit::Hsla,
    mark: Option<impl IntoElement>,
) -> ListItem {
    let item = entry.item();
    let icon = match (entry.is_folder(), entry.is_expanded()) {
        (true, true) => Lucide::FolderOpen,
        (true, false) => Lucide::Folder,
        (false, _) => Lucide::File,
    };
    let depth = u16::try_from(entry.depth()).unwrap_or(u16::MAX);
    let indent = 0.75 + f32::from(depth);
    let row = ListItem::new(SharedString::from(format!("files-entry-{}", item.id)))
        .accessibility_label(item.label.clone())
        .p_0()
        .text_sm()
        // Said here too, as the highlighted row is what is read out.
        .when(entry.is_folder(), |row| {
            row.aria_expanded(entry.is_expanded())
        })
        .child(
            // Padded here, not on the row, so the keyboard's highlight goes
            // around all of it.
            h_flex()
                .pl(rems(indent))
                .pr_2()
                .py_0p5()
                .gap_2()
                .min_w_0()
                .child(Icon::new(icon).small().text_color(muted))
                .child(div().min_w_0().truncate().child(item.label.clone()))
                .children(mark),
        );
    if entry.is_folder() {
        // The tree opens and shuts a folder on its own.
        return row;
    }
    let (view, path) = (view.clone(), item.id.clone());
    row.on_click(move |_, _, cx| {
        let _ = view.update(cx, |this, cx| this.open_file(path.clone(), cx));
    })
}

impl Render for FilesSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        self.follow_keyboard(window, cx);
        let browser = match &self.status {
            Status::Loading => message(
                "Reading the files…",
                Some(Spinner::new().into_any_element()),
            ),
            Status::Failed(why) => message_with_action(
                why.to_string(),
                None,
                Some(
                    self.refresh_button(RefreshAt::Message, cx)
                        .into_any_element(),
                ),
            ),
            Status::Ready { failed } => v_flex()
                .size_full()
                .children(failed.as_ref().map(|why| {
                    let retry = cx.listener(|this, _, _, cx| this.reload(cx));
                    failed_read("files", why.to_string().into(), |button| {
                        button.loading(self.reading).on_click(retry)
                    })
                }))
                .map(|list| {
                    if self.listing.paths.is_empty() && self.unlisted.is_empty() {
                        let refresh = self.refresh_button(RefreshAt::Message, cx);
                        list.child(div().flex_1().min_h_0().child(message_with_action(
                            "This folder has no files.",
                            None,
                            Some(refresh.into_any_element()),
                        )))
                    } else {
                        list.child(self.render_summary(window, cx))
                            .child(self.render_tree(window, cx))
                    }
                })
                .into_any_element(),
        };
        // Whatever the list becomes, its menu is in sight while it is open.
        let browser = div()
            .size_full()
            .child(self.menu.clone())
            .child(browser)
            .into_any_element();
        let Some(file) = self.render_file(window, cx) else {
            return browser;
        };
        v_resizable("files-split")
            .child(resizable_panel().child(browser))
            .child(resizable_panel().child(file))
            .into_any_element()
    }
}

/// Replaces the text of `editor` with `text`, a later read of the same file,
/// with the line at the top of the view where it was, and the selection too
/// if its ends are still there. `restyle` readies the editor for it.
fn replace_text(
    editor: &mut EditorState,
    text: &str,
    restyle: impl FnOnce(&mut EditorState, &mut Window, &mut Context<'_, EditorState>),
    window: &mut Window,
    cx: &mut Context<'_, EditorState>,
) {
    let old = editor.value();
    let old_lines: Vec<&str> = old.split('\n').collect();
    let new_lines: Vec<&str> = text.split('\n').collect();

    let scrolled = editor.scroll_offset();
    // At the start of the file, the reader stays there.
    let top = editor
        .line_height()
        .filter(|_| scrolled.y < Pixels::ZERO)
        .and_then(|row| {
            let map = editor.display_map();
            let first = editor.visible_row_range()?.start;
            let (line, rows) = (first..old_lines.len())
                .filter_map(|line| Some((line, map.buffer_line_to_display_row_range(line)?)))
                .find(|(_, rows)| row * rows.end + scrolled.y > Pixels::ZERO)?;
            let below = row * rows.start + scrolled.y;
            Some((row, follow(&old_lines, &new_lines, line)?, below))
        });

    let went = |offset| follow_offset(&old, text, offset);
    let caret = went(editor.cursor()).map_or(0, Followed::at);
    let mut selections: Vec<_> = editor
        .selections()
        .into_iter()
        .filter_map(|(range, reversed)| {
            let (start, end) = (went(range.start)?.same()?, went(range.end)?.same()?);
            (start <= end).then_some((start..end, reversed))
        })
        .collect();
    if selections.is_empty() {
        selections.push((caret..caret, false));
    }

    restyle(editor, window, cx);
    // One undo step, which brings back what was there.
    editor.replace_all(text.to_owned(), window, cx);
    editor.set_selections(selections, cx);
    // Last, as moving the caret scrolls to it.
    let y = top.map_or(Pixels::ZERO, |(row, went, below)| {
        let below = match went {
            Followed::Same(_) => below,
            Followed::Near(_) => Pixels::ZERO,
        };
        let start = editor.display_map().buffer_line_to_display_row(went.at());
        below - row * start
    });
    editor.set_scroll_offset(point(scrolled.x, y), cx);
}

impl Quotes for FilesSurface {
    fn composer(&self, cx: &gpui_kit::App) -> Option<Entity<ComposerState>> {
        self.links.composer(cx)
    }

    fn quoted(&self, window: &mut Window, cx: &mut gpui_kit::App) -> Option<Quoted> {
        let open = self.open.as_ref()?;
        if open.difference.is_some() {
            return None;
        }
        let Some(preview) = open.markdown.as_ref().filter(|_| !open.source) else {
            return self.selected_in(open, cx);
        };
        if !TextSelection::has_selection(window, cx) {
            return None;
        }
        let text = preview.read(cx).selected_text(cx);
        self.place_of(open, cx).quote_text(&text)
    }

    fn deselect(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        TextSelection::clear(window, cx);
        if let Some((editor, _)) = &self.editor {
            editor.update(cx, |editor, cx| {
                let cursor = editor.cursor();
                editor.set_selected_range(cursor..cursor, cx);
            });
        }
    }
}

/// The token a syntax is found by: the file's extension,
/// else its name, as for a `Makefile`.
fn language(path: &str) -> &str {
    let path = Path::new(path);
    let token = path.extension().or_else(|| path.file_name());
    token.and_then(OsStr::to_str).unwrap_or_default()
}

impl OpenFile {
    /// How long the latest text of it is, the user's or its own, if any.
    fn text_len(&self, edit: Option<&Unsaved>) -> Option<usize> {
        match (edit, &self.read) {
            (Some(edit), _) => Some(edit.text.len()),
            (None, Some(Ok(read))) => read.text().map(|text| text.len()),
            (None, _) => None,
        }
    }

    /// Whether that text can show as rendered Markdown.
    fn previews(&self, edit: Option<&Unsaved>) -> bool {
        is_markdown(&self.path)
            && (self.text_len(edit)).is_some_and(|len| !self.part.shows_plain(len))
    }

    /// Whether `at` is past the part of the text that was read.
    fn lacks(&self, at: Position) -> bool {
        let Some(Ok(read)) = self.read.as_ref().filter(|_| self.cut.is_some()) else {
            return false;
        };
        let text = read.text().map_or("", |text| text);
        usize::try_from(at.line).unwrap_or(usize::MAX) > text.matches('\n').count()
    }

    fn release_image(&self, cx: &mut gpui_kit::App) {
        if let Some(Ok(Read::Image(image) | Read::Pdf(image))) = &self.read {
            decoded::release(&image.image(), cx);
        }
    }
}
