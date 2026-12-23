//! The Files surface: the files in the folder of the session its tab
//! belongs to, as a tree, and any one of them previewed read-only below it.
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

pub(super) mod keys;
mod markdown;

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Editor, EditorState, Position},
    list::ListItem,
    resizable::{resizable_panel, v_resizable},
    spinner::Spinner,
    tooltip::Tooltip,
    tree::{tree, TreeEntry, TreeEvent, TreeItem, TreeState},
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, img, point, rems, AnyElement, AppContext as _, BackgroundExecutor, Context, Entity,
    InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Pixels, Render,
    ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _,
    Subscription, Task, WeakEntity, Window,
};

use rho_ui_core::{Files, Host, HostFile};

use self::markdown::{Markdown, MarkdownPreview};
use super::{
    failed_read,
    follow::{follow, follow_offset, Followed},
    links::TabLinks,
    message, message_with_action, RefreshAt,
};
use crate::design::space;
use crate::{
    attachments::ImagePreview,
    design::{IconLine, OnIconLine as _, TOOL},
    download,
    folders::{self, NoHost, ReadError},
    held_menu::{Foot, HeldMenu},
    keys::in_page,
    machines::Place,
    path_links::{self, Located},
    row_keys::RowCursor,
    web_gaps::Gap,
    work::deferred::size,
    workspaces::{tilde, Workspaces},
};

/// The most of the file list the surface reads, in bytes of paths; past
/// it the list says it stopped. 8 MiB held 114,000 paths copied from a
/// 32,000-file monorepo (t3code); in a debug build, parsing and sorting
/// them off the UI thread took 235 ms and making the tree's items on it
/// 46 ms.
const LIST_LIMIT: usize = 8 << 20;

/// The largest text file the surface opens, in bytes. Kit's editor is made for
/// up to about 50,000 lines: 2 MiB of rho-ui's own Rust is 55,000, which
/// the editor took in 215 ms in a debug build.
const FILE_LIMIT: usize = 2 << 20;

/// How much of a longer text file a page shows until asked for all of it,
/// in bytes. A page has one thread, which Kit blocks to color a file, and
/// to wrap one that replaces another in its editor: rho-ui's own Rust took
/// a release build 2.8 ms a KiB for the first and 2.4 ms for the second in
/// Chromium, so 1.9 MB took 9.7 s, and this much 0.3 s, colors alone.
const PAGE_PART: usize = 96 << 10;

/// The most text a page wraps, colors or previews as Markdown, in bytes: it
/// took 0.6 s to wrap and 0.7 s to color. More of it shows plain.
const PAGE_STYLED: usize = 256 << 10;

/// How much of a file is searched for a NUL to call it binary, as git
/// does.
const BINARY_PROBE: usize = 8000;

/// A folder or file of the tree, as [`nodes`] sorts them.
#[derive(Debug, PartialEq, Eq)]
struct Node {
    name: String,
    /// From the session's folder: the tree's ID for it.
    path: String,
    /// What a folder holds; `None` for a file.
    children: Option<Vec<Node>>,
}

/// What a read of the open file found.
#[derive(Debug)]
enum Read {
    Text(String),
    /// Text that previews as Markdown, and as its source on request.
    Markdown(Arc<Markdown>),
    Image(ImagePreview),
    /// A PDF's first page.
    #[cfg_attr(
        target_family = "wasm",
        expect(dead_code, reason = "a page can't draw one")
    )]
    Pdf(ImagePreview),
    /// A PDF in a page, which has no `pdftocairo` to draw it with.
    PdfInPage,
    /// It holds a NUL, so it isn't text.
    Binary,
    /// Over [`FILE_LIMIT`].
    TooLarge,
    /// It isn't there, or isn't a file.
    Gone,
}

/// How much of a text file to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// All, as the desktop does.
    Whole,
    /// In a page, the first [`PAGE_PART`], or up to as much after the start
    /// of line `reach`, from 0.
    First { reach: u32 },
    /// In a page, all, once asked for.
    All,
}

/// That only the first part of a text file shows, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cut {
    shown: usize,
    of: usize,
}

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

/// What [`FilesSurface::editor`] holds of the open file. It takes text at
/// the next render, as setting its text takes a window, which reads finish
/// without.
#[derive(Clone, Copy, PartialEq, Eq)]
enum InEditor {
    /// Nothing: another file, if any.
    Nothing,
    /// An earlier read of it.
    Earlier,
    /// Its latest text.
    Latest,
}

/// The file opened from the tree, or from a path link.
struct OpenFile {
    /// From the session's folder, or absolute for a file outside it,
    /// which a path link opens, as [`folders::read_file`] takes it.
    path: SharedString,
    /// `None` until the first read of it comes.
    read: Option<Result<Read, SharedString>>,
    /// Why the last read failed, if it did since the one that found
    /// [`Self::read`], which it shows over.
    failed: Option<SharedString>,
    in_editor: InEditor,
    markdown: Option<Entity<MarkdownPreview>>,
    source: bool,
    /// How much of it to show, if it is text.
    part: Part,
    /// How much of its text [`Self::read`] holds, unless all.
    cut: Option<Cut>,
    /// Whether [`FilesSurface::editor`] holds it unwrapped and uncolored,
    /// as more than [`PAGE_STYLED`] in a page.
    plain: bool,
    /// The read under way; a newer one replaces it.
    load: Task<()>,
    /// Whether that read hasn't landed yet.
    reading: bool,
    /// Where to put the caret once the editor shows the text.
    jump: Option<Position>,
}

/// The Files surface of [`super::RightPanel`], for one session.
pub(super) struct FilesSurface {
    workspaces: Entity<Workspaces>,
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
    editor: Option<Entity<EditorState>>,
    _subscriptions: [Subscription; 2],
}

impl FilesSurface {
    pub(super) fn new(
        workspaces: Entity<Workspaces>,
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
        ];
        let mut this = Self {
            workspaces,
            place,
            links,
            tree,
            cursor: RowCursor::new(cx),
            menu: cx.new(|_| HeldMenu::default()),
            foot: Foot::default(),
            expanded: HashSet::new(),
            status: Status::Loading,
            listing: Files::default(),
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
                if listing != self.listing {
                    let items = items(&nodes, &self.expanded);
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
                    self.listing = listing;
                }
                Status::Ready { failed: None }
            }
            Err(why) => match self.status {
                Status::Ready { .. } => Status::Ready { failed: Some(why) },
                Status::Loading | Status::Failed(_) => Status::Failed(why),
            },
        };
        if let Some(path) = self.revealing.take() {
            self.select(&path, cx);
        }
        cx.notify();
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
                more = open.lacks(at) && !open.reading;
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
        self.open = Some(OpenFile {
            path: path.clone(),
            read: None,
            failed: None,
            in_editor: InEditor::Nothing,
            markdown: None,
            source: false,
            part: if in_page(cx) {
                Part::First { reach: 0 }
            } else {
                Part::Whole
            },
            cut: None,
            plain: false,
            load: Task::ready(()),
            reading: false,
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
        // Not read only to say that it can't show.
        if in_page(cx) && language(&path).eq_ignore_ascii_case("pdf") {
            return self.file_read(&path, Ok((Read::PdfInPage, None)), cx);
        }
        open.load = cx.spawn(async move |this, cx| {
            let file = folders::read_file(host, &folder, &path, limit(&path)).await;
            // As it is now: a link may have asked for more since.
            let part = this.read_with(cx, |this, _| {
                this.open.as_ref().map_or(Part::Whole, |open| open.part)
            });
            let part = part.unwrap_or(Part::Whole);
            let read = match file {
                Ok(HostFile::Bytes(bytes)) if bytes.starts_with(b"%PDF-") => {
                    executor
                        .spawn(async move { Ok((first_page(bytes).await?, None)) })
                        .await
                }
                Ok(file) => {
                    let path = path.clone();
                    executor
                        .spawn(async move { Read::new(file, &path, part) })
                        .await
                }
                Err(why) => Err(why.to_string()),
            };
            let _ = this.update(cx, |this, cx| {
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
        });
        open.reading = true;
        cx.notify();
    }

    fn file_read(
        &mut self,
        path: &SharedString,
        read: Result<(Read, Option<Cut>), String>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(open) = self.open.as_mut().filter(|open| open.path == *path) else {
            return;
        };
        cx.notify();
        open.reading = false;
        open.failed = None;
        let read = read.map(|(read, cut)| {
            open.cut = cut;
            read
        });
        let read = match (&open.read, read) {
            (Some(Ok(_)), Err(why)) => {
                open.failed = Some(why.into());
                return;
            }
            (Some(Ok(old)), Ok(new)) if old.shows_as(&new) => return,
            (_, read) => read.map_err(SharedString::from),
        };
        open.release_image(cx);
        open.markdown = match (&read, open.markdown.take()) {
            (Ok(Read::Markdown(text)), Some(preview)) => {
                preview.update(cx, |preview, cx| preview.set_text(Arc::clone(text), cx));
                Some(preview)
            }
            (Ok(Read::Markdown(text)), None) => {
                let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
                let (folder, links) = (folder.to_owned(), self.links.clone());
                Some(cx.new(|cx| MarkdownPreview::new(Arc::clone(text), folder, links, cx)))
            }
            _ => None,
        };
        if open.in_editor == InEditor::Latest {
            open.in_editor = InEditor::Earlier;
        }
        open.read = Some(read);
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

    /// The open file's path and the text its preview shows, for UI tests.
    #[cfg(test)]
    pub(super) fn open_file_text(&self, cx: &gpui_kit::App) -> Option<(String, String)> {
        let open = self.open.as_ref()?;
        if let Some(preview) = open.markdown.as_ref().filter(|_| !open.source) {
            return Some((open.path.to_string(), preview.read(cx).text().to_owned()));
        }
        let editor = self.editor.as_ref()?;
        let text = (open.in_editor == InEditor::Latest).then(|| editor.read(cx).value())?;
        Some((open.path.to_string(), text.to_string()))
    }

    /// The first line that the open file's preview draws whole, for UI
    /// tests.
    #[cfg(test)]
    pub(super) fn top_line(&self, cx: &gpui_kit::App) -> Option<String> {
        let open = self.open.as_ref()?;
        if let Some(preview) = open.markdown.as_ref().filter(|_| !open.source) {
            return preview.read(cx).top_line(cx);
        }
        let editor = self.editor.as_ref()?.read(cx);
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
        let at = self.editor.as_ref()?.read(cx).cursor_position();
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
        let tree = tree(&self.tree, move |_, entry, _, _, cx| {
            let row = render_entry(entry, &view, muted);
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
                    links.file_menu(&folder, &entry.item().id, menu, cx)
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
        editor: &mut Option<Entity<EditorState>>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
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
                    .loading(open.reading)
                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx)));
                message_with_action(why.clone(), None, Some(retry.into_any_element()))
            }
            Some(Ok(Read::Gone)) => message("This file isn't there anymore.", None),
            Some(Ok(Read::PdfInPage)) => message_with_action(Gap::Pdf.why(), None, offer),
            Some(Ok(Read::Binary)) => {
                message_with_action("No preview for this file type.", None, offer)
            }
            Some(Ok(Read::TooLarge)) => message_with_action(
                format!(
                    "This file is over {} MiB, too large to show here.",
                    limit(&open.path) >> 20
                ),
                None,
                // One over an image's limit is over a download's too.
                offer.filter(|_| limit(&open.path) == FILE_LIMIT),
            ),
            Some(Ok(Read::Image(preview) | Read::Pdf(preview))) => {
                // Kit has no uncropped, fit-to-pane image tile.
                div()
                    .id("files-image")
                    .test_support()
                    .aria_label(preview.label())
                    .size_full()
                    .p_3()
                    .child(
                        img(crate::decoded::source(&preview.image()))
                            .size_full()
                            .object_fit(ObjectFit::Contain)
                            .with_fallback(|| message("Could not decode this image.", None)),
                    )
                    .into_any_element()
            }
            Some(Ok(Read::Markdown(_))) if !open.source => div()
                .size_full()
                .id("files-markdown")
                .test_support()
                .px_4()
                .py_3()
                .text_sm()
                .children(open.markdown.clone())
                .into_any_element(),
            Some(Ok(Read::Text(_) | Read::Markdown(_))) => {
                Self::render_text(open, editor, window, cx)
            }
        }
    }

    /// `open`'s text, in the editor.
    fn render_text(
        open: &mut OpenFile,
        editor: &mut Option<Entity<EditorState>>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let text = match &open.read {
            Some(Ok(read)) => read.text().unwrap_or_default(),
            _ => "",
        };
        let plain = open.part.shows_plain(text);
        let was_plain = std::mem::replace(&mut open.plain, plain);
        // A new editor wraps a file as it is drawn, one that held another
        // file all at once, which would block a page. One that shows plain
        // text can't go back.
        if in_page(cx) && open.in_editor == InEditor::Nothing || was_plain && !plain {
            *editor = None;
            open.in_editor = InEditor::Nothing;
        }
        let editor =
            editor.get_or_insert_with(|| cx.new(|cx| EditorState::new(window, cx).folding(false)));
        let unstyle =
            |editor: &mut EditorState, window: &mut Window, cx: &mut Context<'_, EditorState>| {
                if plain && !was_plain {
                    editor.set_highlighter("text", cx);
                    editor.set_soft_wrap(false, window, cx);
                }
            };
        match std::mem::replace(&mut open.in_editor, InEditor::Latest) {
            InEditor::Nothing => {
                let language = language(&open.path);
                editor.update(cx, |editor, cx| {
                    editor.set_highlighter(language, cx);
                    unstyle(editor, window, cx);
                    editor.set_value(text.to_owned(), window, cx);
                });
            }
            InEditor::Earlier => {
                editor.update(cx, |editor, cx| {
                    replace_text(editor, text, unstyle, window, cx);
                });
            }
            InEditor::Latest => {}
        }
        // A line past the part shown waits for the read that has it.
        let waits = open.reading && open.jump.is_some_and(|at| open.lacks(at));
        if let Some(at) = open.jump.take_if(|_| !waits) {
            editor.update(cx, |editor, cx| editor.set_cursor_position(at, window, cx));
        }
        div()
            .id("files-text")
            .test_support()
            .size_full()
            .child(
                Editor::new(editor)
                    .readonly(true)
                    .bordered(false)
                    .h_full()
                    .aria_label(open.path.clone()),
            )
            .into_any_element()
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
                    .loading(open.reading && open.part == Part::All)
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

    /// The selected file below the tree.
    fn render_file(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let open = self.open.as_mut()?;
        let path = open.path.clone();
        let body = Self::render_preview(open, &mut self.editor, window, cx);
        let failed = open.failed.as_ref().map(|why| {
            let retry = cx.listener(|this, _, _, cx| this.reload(cx));
            failed_read("files-open", why.clone(), |button| {
                button.loading(open.reading).on_click(retry)
            })
        });
        let cut = open.cut.map(|cut| Self::render_cut(open, cut, cx));
        let home = self.workspaces.read(cx).home(&self.place.machine);
        let (name, folder) = header_parts(&path, home.as_deref());
        let whole = path;
        let line = IconLine::of(rems(0.75), window, cx);
        let theme = cx.theme();
        let header = h_flex()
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
                    })),
            )
            .when(matches!(open.read, Some(Ok(Read::Pdf(_)))), |row| {
                row.child("Page 1")
            })
            .when(open.markdown.is_some(), |row| {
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
            );
        Some(
            v_flex()
                .size_full()
                .child(header)
                .children(failed)
                .children(cut)
                .child(div().flex_1().min_h_0().child(body))
                .into_any_element(),
        )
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
                .child(div().min_w_0().truncate().child(item.label.clone())),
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
                    if self.listing.paths.is_empty() {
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
    editor.set_value(text.to_owned(), window, cx);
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

/// The token Kit's highlighter finds a syntax by: the file's extension,
/// else its name, as for a `Makefile`.
fn language(path: &str) -> String {
    let path = Path::new(path);
    path.extension()
        .or_else(|| path.file_name())
        .map_or_default(|token| token.to_string_lossy().into_owned())
}

/// Lists the files in `folder` through `host`, up to [`LIST_LIMIT`], and
/// sorts them into a tree on `executor`.
async fn list(
    host: Result<Host, NoHost>,
    folder: PathBuf,
    executor: BackgroundExecutor,
) -> Result<(Files, Vec<Node>), ReadError> {
    let limit = u64::try_from(LIST_LIMIT).unwrap_or(u64::MAX);
    let listed = host?.files(&folder, limit).await?;
    executor
        .spawn(async move {
            let nodes = nodes(&listed.paths);
            Ok((listed, nodes))
        })
        .await
}

/// `paths` as a tree: in each folder, its folders and then its files, each
/// by name, ignoring case.
fn nodes(paths: &[String]) -> Vec<Node> {
    #[derive(Default)]
    struct Folder<'a> {
        folders: BTreeMap<&'a str, Folder<'a>>,
        files: Vec<&'a str>,
    }

    fn sorted<'a>(names: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
        let mut names: Vec<&str> = names.collect();
        names.sort_by_cached_key(|name| (name.to_lowercase(), *name));
        names
    }

    fn into_nodes(mut folder: Folder<'_>, prefix: &str) -> Vec<Node> {
        let path = |name: &str| {
            if prefix.is_empty() {
                name.to_owned()
            } else {
                format!("{prefix}/{name}")
            }
        };
        let names = sorted(folder.folders.keys().copied());
        let folders = names.into_iter().map(|name| {
            let inner = folder.folders.remove(name).unwrap_or_default();
            let path = path(name);
            Node {
                name: name.to_owned(),
                children: Some(into_nodes(inner, &path)),
                path,
            }
        });
        let mut nodes: Vec<Node> = folders.collect();
        nodes.extend(
            sorted(folder.files.into_iter())
                .into_iter()
                .map(|name| Node {
                    name: name.to_owned(),
                    path: path(name),
                    children: None,
                }),
        );
        nodes
    }

    let mut root = Folder::default();
    for path in paths {
        let (parents, name) = path.rsplit_once('/').unwrap_or(("", path));
        let mut folder = &mut root;
        for part in parents.split('/').filter(|part| !part.is_empty()) {
            folder = folder.folders.entry(part).or_default();
        }
        folder.files.push(name);
    }
    into_nodes(root, "")
}

/// The tree's items for `nodes`, the folders in `expanded` open.
fn items(nodes: &[Node], expanded: &HashSet<SharedString>) -> Vec<TreeItem> {
    nodes
        .iter()
        .map(|node| {
            let id = SharedString::from(node.path.clone());
            let item = TreeItem::new(id.clone(), node.name.clone());
            match &node.children {
                None => item,
                Some(children) => item
                    .expanded(expanded.contains(&id))
                    .children(items(children, expanded)),
            }
        })
        .collect()
}

fn limit(path: &str) -> usize {
    match language(path).to_ascii_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "pdf" => crate::pictures::FILE_LIMIT,
        _ => FILE_LIMIT,
    }
}

impl OpenFile {
    /// Whether `at` is past the part of the text that was read.
    fn lacks(&self, at: Position) -> bool {
        let Some(Ok(read)) = self.read.as_ref().filter(|_| self.cut.is_some()) else {
            return false;
        };
        let text = read.text().unwrap_or_default();
        usize::try_from(at.line).unwrap_or(usize::MAX) > text.matches('\n').count()
    }

    fn release_image(&self, cx: &mut gpui_kit::App) {
        if let Some(Ok(Read::Image(image) | Read::Pdf(image))) = &self.read {
            crate::decoded::release(&image.image(), cx);
        }
    }
}

/// Whether the file at `path` previews as Markdown.
fn is_markdown(path: &str) -> bool {
    matches!(
        language(path).to_ascii_lowercase().as_str(),
        "md" | "markdown" | "mdown"
    )
}

impl Read {
    /// The text it found, if it did.
    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Markdown(text) => Some(&text.source),
            Self::Image(_)
            | Self::Pdf(_)
            | Self::PdfInPage
            | Self::Binary
            | Self::TooLarge
            | Self::Gone => None,
        }
    }

    /// Whether `later`, of the same file, found the same to show, so the
    /// preview can stay as it is.
    fn shows_as(&self, later: &Self) -> bool {
        match (self, later) {
            (Self::Image(old), Self::Image(new)) | (Self::Pdf(old), Self::Pdf(new)) => {
                old.image().id == new.image().id
            }
            (old, new) => old.text().is_some() && old.text() == new.text(),
        }
    }

    /// What `read`, of the file at `path`, found, with `part` of it if it is
    /// text, and what that left out.
    fn new(read: HostFile, path: &str, part: Part) -> Result<(Self, Option<Cut>), String> {
        let mut cut = None;
        let read = match read {
            HostFile::Bytes(bytes)
                if matches!(
                    image::guess_format(&bytes),
                    Ok(image::ImageFormat::Png
                        | image::ImageFormat::Jpeg
                        | image::ImageFormat::Gif
                        | image::ImageFormat::WebP)
                ) =>
            {
                let preview = ImagePreview::from_file(bytes)?;
                let (width, height) = preview.pixels();
                let frame = u64::from(width) * u64::from(height) * 4;
                let budget = u64::from(crate::pictures::MAX_SIDE).pow(2) * 4;
                let frames = crate::pictures::frames(preview.image().bytes(), budget / frame + 1);
                if frame * frames > budget {
                    return Err(format!(
                        "Image preview needs at least {} bytes decoded. The limit is {} MiB.",
                        frame * frames,
                        budget >> 20
                    ));
                }
                Self::Image(preview)
            }
            HostFile::Bytes(bytes) if bytes.len() > FILE_LIMIT => {
                return Err(format!(
                    "Text previews are limited to {} MiB. This file is {} bytes.",
                    FILE_LIMIT >> 20,
                    bytes.len()
                ))
            }
            HostFile::Bytes(bytes) if bytes[..bytes.len().min(BINARY_PROBE)].contains(&0) => {
                Self::Binary
            }
            HostFile::Bytes(bytes) => {
                let mut text = String::from_utf8_lossy(&bytes).into_owned();
                let of = text.len();
                text.truncate(part.end(&text));
                cut = (text.len() < of).then_some(Cut {
                    shown: text.len(),
                    of,
                });
                if is_markdown(path) && !part.shows_plain(&text) {
                    Self::Markdown(Arc::new(Markdown::new(text)))
                } else {
                    Self::Text(text)
                }
            }
            HostFile::TooLarge => Self::TooLarge,
            HostFile::Gone => Self::Gone,
        };
        Ok((read, cut))
    }
}

impl Part {
    /// Whether `text`, which it took, is too much for a page to style.
    fn shows_plain(self, text: &str) -> bool {
        self != Self::Whole && text.len() > PAGE_STYLED
    }

    /// Where it ends in `text`: after a whole line, unless that line alone
    /// is over [`PAGE_PART`].
    fn end(self, text: &str) -> usize {
        let Self::First { reach } = self else {
            return text.len();
        };
        let from = match reach {
            0 => 0,
            line => text
                .match_indices('\n')
                .nth(usize::try_from(line).unwrap_or(usize::MAX) - 1)
                // Past the end, a link goes to the last line.
                .map_or(text.len(), |(at, _)| at + 1),
        };
        let end = from + PAGE_PART;
        if end >= text.len() {
            return text.len();
        }
        let end = text.floor_char_boundary(end);
        text[from..end].rfind('\n').map_or(end, |at| from + at)
    }
}

#[cfg(target_family = "wasm")]
fn first_page(_: Vec<u8>) -> std::future::Ready<Result<Read, String>> {
    std::future::ready(Ok(Read::PdfInPage))
}

#[cfg(not(target_family = "wasm"))]
async fn first_page(bytes: Vec<u8>) -> Result<Read, String> {
    use crate::pictures::MAX_SIDE;
    use futures::{AsyncReadExt as _, FutureExt as _};
    use std::{
        io::{Seek as _, Write as _},
        process::Stdio,
    };

    let mut input = tempfile::tempfile().map_err(|why| why.to_string())?;
    input
        .write_all(&bytes)
        .and_then(|()| input.rewind())
        .map_err(|why| why.to_string())?;
    let mut child = async_process::Command::new("pdftocairo")
        .args([
            "-png",
            "-singlefile",
            "-scale-to",
            &MAX_SIDE.to_string(),
            "-",
            "-",
        ])
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|why| {
            if why.kind() == std::io::ErrorKind::NotFound {
                "Install Poppler (pdftocairo) on this computer to preview PDFs.".to_owned()
            } else {
                why.to_string()
            }
        })?;
    // One RGB page plus room for PNG framing. The two local PDF manuals
    // took 0.29–0.36 s at MAX_SIDE; allow slow machines and dense pages.
    let limit = u64::from(MAX_SIDE).pow(2) * 4;
    let render = async {
        let mut png = Vec::new();
        let stdout = child.stdout.take().ok_or("No PDF preview output.")?;
        stdout
            .take(limit + 1)
            .read_to_end(&mut png)
            .await
            .map_err(|why| why.to_string())?;
        if u64::try_from(png.len()).unwrap_or(u64::MAX) > limit {
            return Err(format!(
                "PDF preview exceeds the {} MiB image limit.",
                limit >> 20
            ));
        }
        if !child
            .status()
            .await
            .map_err(|why| why.to_string())?
            .success()
        {
            return Err("Could not render the first page of this PDF.".to_owned());
        }
        ImagePreview::from_file(png).map(Read::Pdf)
    };
    futures::select! {
        page = render.fuse() => page,
        _ = async_io::Timer::after(std::time::Duration::from_secs(15)).fuse() => Err("PDF preview took longer than 15 seconds.".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Folders come before files, and names sort ignoring case.
    #[test]
    fn the_tree_puts_folders_first_by_name() {
        let paths = ["b.txt", "src/z.rs", "A.txt", "Docs/x.md", "src/a/b.rs"];
        let paths: Vec<String> = paths.iter().map(|&path| path.to_owned()).collect();
        let names = |nodes: &[Node]| -> Vec<String> {
            nodes.iter().map(|node| node.path.clone()).collect()
        };
        let tree = nodes(&paths);
        assert_eq!(names(&tree), ["Docs", "src", "A.txt", "b.txt"]);
        let src = tree[1].children.as_deref().unwrap();
        assert_eq!(names(src), ["src/a", "src/z.rs"]);
        assert_eq!(names(src[0].children.as_deref().unwrap()), ["src/a/b.rs"]);
    }

    /// A file shows as text unless a NUL in its start says it is binary,
    /// as git tells them.
    #[test]
    fn a_read_tells_text_from_the_rest() {
        let bytes = |bytes: &[u8]| {
            let read = Read::new(HostFile::Bytes(bytes.to_vec()), "file", Part::Whole);
            read.unwrap().0
        };
        assert!(matches!(bytes(b"fn main() {}\n"), Read::Text(text) if text == "fn main() {}\n"));
        assert!(matches!(bytes(b"\x7fELF\0\0"), Read::Binary));
        let late_nul = [vec![b'x'; BINARY_PROBE], vec![0]].concat();
        assert!(
            matches!(bytes(&late_nul), Read::Text(_)),
            "a NUL past the probe"
        );
    }

    /// A page's first part ends with a whole line, but for a line longer
    /// than the part, and holds the line a link asked for.
    #[test]
    fn a_first_part_ends_with_a_line_and_holds_the_one_asked_for() {
        let first = |reach| Part::First { reach };
        let lines = "0123456\n".repeat(PAGE_PART);
        assert_eq!(first(0).end(&lines), PAGE_PART - 1);
        let asked = u32::try_from(PAGE_PART).unwrap() / 2;
        assert_eq!(first(asked).end(&lines), PAGE_PART * 5 - 1);
        assert_eq!(first(u32::MAX).end(&lines), lines.len(), "past the end");
        assert_eq!(first(0).end(&lines[..PAGE_PART]), PAGE_PART, "it all fits");
        let long = format!("{}\n", "é".repeat(PAGE_PART));
        assert_eq!(first(0).end(&long), PAGE_PART);
        assert_eq!(first(0).end(&format!("x{long}")), PAGE_PART - 1);
        assert_eq!(Part::Whole.end(&lines), lines.len());
    }
}
