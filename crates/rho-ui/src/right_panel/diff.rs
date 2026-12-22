//! The Diff surface: the uncommitted changes in the repository of the
//! session its tab belongs to, staged or not, with its untracked files, as
//! `git` on the session's machine reports them through its daemon
//! (`rho/git/diff`), drawn with Kit's diff view.
//! It reads them when it opens, when its session comes back on screen or
//! its turn ends ([`super::RightPanel`] says when), and on Refresh, and
//! parses them off the UI thread. New changes show with the line at the top
//! of the view still there ([`Spot`]), and a read that fails leaves the
//! last ones up, under why.
//! A patch over [`PATCH_LIMIT`] shows the whole files that fit, and says
//! where it stopped.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    diff::{Diff, DiffFile, DiffFileStatus, DiffLinePosition, DiffLineRange, DiffSide, DiffState},
    h_flex,
    spinner::Spinner,
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, ElementExt as _, StyledExt as _, ThemeStyled as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, AppContext as _, BackgroundExecutor, Context, ElementId, Entity,
    FocusHandle, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window,
};

use rho_ui_core::{Host, Patch};

use super::{
    failed_read,
    follow::{follow, Followed},
    links::TabLinks,
    message, message_with_action, RefreshAt,
};
use crate::design::{space, IconLine};
use crate::{
    design::OnIconLine as _,
    folders::NoHost,
    held_menu::{HeldMenu, HeldMenuExt as _},
    live_diff::LiveDiff,
    machines::Place,
    workspaces::Workspaces,
};

/// The most of the patch the surface parses and shows, in bytes; past it,
/// the whole files that fit, and the summary says where it stopped.
/// In a debug build, an 8 MiB patch of 363 new Rust files parsed in 79 ms
/// off the UI thread, and giving it to Kit's diff view took 26 ms on it,
/// with 7 ms frames after; 2 MiB took 27 ms and 5 ms.
const PATCH_LIMIT: u64 = 8 << 20;

/// What a read of the changes found.
enum Changes {
    /// The session's folder isn't in a git repository.
    NotGit,
    /// The patch, and the files parsed from it.
    Patch(Patch, Vec<DiffFile>),
}

/// What the surface shows.
enum Status {
    /// Nothing read yet.
    Loading,
    /// The session's folder isn't in a git repository.
    NotGit,
    /// The last read failed with no changes to show, and why.
    Failed(SharedString),
    /// The changes in [`DiffSurface::state`], which may be none; and if the
    /// last read failed since, why, which shows over them.
    Ready { failed: Option<SharedString> },
}

/// The file whose header is drawn highest in the view, and where: the one
/// the view starts in, as Kit pins its header there once it scrolls past.
type TopHeader = Rc<RefCell<Option<(Pixels, SharedString)>>>;

/// The Diff surface of [`super::RightPanel`], for one session.
pub(super) struct DiffSurface {
    workspaces: Entity<Workspaces>,
    /// The session's folder.
    place: Place,
    links: TabLinks,
    /// The menu open on a file's header.
    menu: Entity<HeldMenu>,
    state: Entity<DiffState>,
    top_header: TopHeader,
    /// The files of [`Self::patch`] until the next render puts them in
    /// [`Self::state`]. Where the reader is comes from how that was last
    /// drawn, which may be several reads ago behind another tab.
    unshown: Option<Vec<DiffFile>>,
    status: Status,
    /// The last patch read, so a read that finds the same changes leaves
    /// the view, and its scroll position, alone.
    patch: Patch,
    /// The read under way; a newer one replaces it.
    load: Task<()>,
    /// Whether that read hasn't landed yet.
    reading: bool,
}

impl DiffSurface {
    pub(super) fn new(
        workspaces: Entity<Workspaces>,
        place: Place,
        links: TabLinks,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let mut this = Self {
            workspaces,
            place,
            links,
            menu: cx.new(|_| HeldMenu::default()),
            state: cx.new(|cx| DiffState::new([], cx)),
            top_header: TopHeader::default(),
            unshown: None,
            status: Status::Loading,
            patch: Patch::default(),
            load: Task::ready(()),
            reading: false,
        };
        this.reload(cx);
        this
    }

    /// Reads the session's changes again, keeping what shows until they
    /// come.
    pub(super) fn reload(&mut self, cx: &mut Context<'_, Self>) {
        let place = &self.place;
        let host = self.workspaces.read(cx).host(&place.machine);
        let cwd = place.path.clone();
        let executor = cx.background_executor().clone();
        self.load = cx.spawn(async move |this, cx| {
            let read = read(host, cwd, executor).await;
            let _ = this.update(cx, |this, cx| this.loaded(read, cx));
        });
        self.reading = true;
        cx.notify();
    }

    fn loaded(&mut self, read: Result<Changes, String>, cx: &mut Context<'_, Self>) {
        self.reading = false;
        self.status = match read {
            Ok(Changes::NotGit) => Status::NotGit,
            Ok(Changes::Patch(patch, files)) => {
                if patch != self.patch {
                    self.unshown = Some(files);
                    self.patch = patch;
                }
                Status::Ready { failed: None }
            }
            Err(why) => match self.status {
                Status::Ready { .. } => Status::Ready {
                    failed: Some(why.into()),
                },
                Status::Loading | Status::NotGit | Status::Failed(_) => Status::Failed(why.into()),
            },
        };
        cx.notify();
    }

    /// Shows `files` in place of the last ones, from the same place, with
    /// the same files folded and the same lines selected.
    ///
    /// They go in a state of their own: one that has been drawn can only
    /// scroll a line to under the pinned header, which would move the view
    /// by the header's height each time, while a new one puts it at the top.
    fn show(&mut self, files: Vec<DiffFile>, window: &mut Window, cx: &mut Context<'_, Self>) {
        let old = self.state.read(cx);
        let folded: Vec<SharedString> = old
            .files()
            .iter()
            .map(|file| file.path().clone())
            .filter(|path| old.is_file_collapsed(path))
            .collect();
        let selected = old
            .selected_lines()
            .and_then(|range| follow_range(&range, old.files(), &files));
        let spot = Spot::of(old, self.top_header.borrow().as_ref().map(|(_, path)| path))
            .and_then(|spot| spot.follow(old.files(), &files));
        // On a file's header too, which goes with the old state.
        let focused = old.focus_handle(cx).contains_focused(window, cx);
        self.state = cx.new(|cx| {
            let mut state = DiffState::new(files, cx);
            state.set_files_collapsed(folded, true, cx);
            state.set_selected_lines(selected, cx);
            match spot {
                Some(Spot::Line(line)) => state.scroll_to_line(line, cx),
                Some(Spot::File(path)) => state.scroll_to_file(&path, cx),
                // Folding scrolls to the first line of code.
                None => {
                    if let Some(path) = state.files().first().map(|file| file.path().clone()) {
                        state.scroll_to_file(&path, cx);
                    }
                }
            }
            state
        });
        if focused {
            window.focus(&self.state.focus_handle(cx), cx);
        }
    }

    /// The files changed, for UI tests.
    #[cfg(test)]
    pub(super) fn paths(&self, cx: &gpui_kit::App) -> Vec<String> {
        let shown = self.state.read(cx).files();
        let files = self.unshown.as_deref().unwrap_or(shown);
        files.iter().map(|file| file.path().to_string()).collect()
    }

    /// The text at the top of the view: a line, or a file's path; and the
    /// files folded, for UI tests.
    #[cfg(test)]
    pub(super) fn place(&self, cx: &gpui_kit::App) -> (Option<String>, Vec<String>) {
        let state = self.state.read(cx);
        let header = self.top_header.borrow();
        let top = match Spot::of(state, header.as_ref().map(|(_, path)| path)) {
            Some(Spot::File(path)) => Some(path.to_string()),
            Some(Spot::Line(line)) => state
                .files()
                .iter()
                .flat_map(DiffFile::source_lines)
                .find_map(|(at, text)| (at == line).then(|| text.to_string())),
            None => None,
        };
        let mut folded = self.paths(cx);
        folded.retain(|path| state.is_file_collapsed(path));
        (top, folded)
    }

    /// "3 files changed, +12 −4", and Refresh.
    fn render_summary(&self, window: &Window, cx: &Context<'_, Self>) -> impl IntoElement {
        let files = self.state.read(cx).files();
        let (added, deleted) = files.iter().fold((0, 0), |(added, deleted), file| {
            (added + file.additions(), deleted + file.deletions())
        });
        let mut count = match files.len() {
            1 => "1 file changed".to_owned(),
            count => format!("{count} files changed"),
        };
        if self.patch.truncated {
            count = format!(
                "The first {count}: the diff stops at {} MiB",
                PATCH_LIMIT >> 20
            );
        }
        let line = IconLine::of(gpui_kit::rems(0.75), window, cx);
        let theme = cx.theme();
        h_flex()
            .id("diff-summary")
            .test_support()
            .aria_label(count.clone())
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
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .on_icon_line(line)
                    .child(count),
            )
            .child(line_counts(added, deleted, cx).on_icon_line(line))
            .child(self.refresh_button(RefreshAt::Toolbar, cx))
    }

    fn refresh_button(&self, at: RefreshAt, cx: &Context<'_, Self>) -> Button {
        super::refresh_button("diff-refresh", at)
            .loading(self.reading)
            .on_click(cx.listener(|this, _, _, cx| this.reload(cx)))
    }

    /// The changes, or that there are none.
    fn render_changes(&self, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        if self.state.read(cx).files().is_empty() {
            let text = if self.patch.truncated {
                format!(
                    "The changes are over {} MiB, too large to show here.",
                    PATCH_LIMIT >> 20
                )
            } else {
                "No uncommitted changes.".to_owned()
            };
            return message_with_action(
                text,
                None,
                Some(
                    self.refresh_button(RefreshAt::Message, cx)
                        .into_any_element(),
                ),
            );
        }
        let forget = Rc::clone(&self.top_header);
        let header = Header {
            topmost: Rc::clone(&self.top_header),
            repository: self.patch.top.clone(),
            links: self.links.clone(),
            menu: self.menu.clone(),
            changes: self.state.focus_handle(cx),
        };
        v_flex()
            .size_full()
            .child(self.render_summary(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    // Runs before the headers inside are placed.
                    .on_prepaint(move |_, _, _| *forget.borrow_mut() = None)
                    .child(LiveDiff::new(
                        &self.state,
                        Diff::new(&self.state)
                            .soft_wrap(true)
                            .render_header(move |file, window, cx| {
                                file_header(file, &header, window, cx)
                            })
                            .size_full(),
                    )),
            )
            .into_any_element()
    }
}

/// Where the reader is in the changes.
#[derive(Debug, PartialEq, Eq)]
enum Spot {
    /// At a file's header.
    File(SharedString),
    /// At a line of a file.
    Line(DiffLinePosition),
}

impl Spot {
    /// What `state` draws at the top of the view, which starts in the file
    /// at `header`. `None` at the very top, and before it was drawn.
    fn of(state: &DiffState, header: Option<&SharedString>) -> Option<Self> {
        let path = header?;
        let ix = state.files().iter().position(|file| file.path() == path)?;
        let lines: Vec<DiffLinePosition> = state.files()[ix]
            .source_lines()
            .map(|(line, _)| line)
            .collect();
        // Either is a line further up when the view shows none of its side,
        // and one of another file isn't at the top of this one.
        let top = |side| {
            let line = state.top_visible_line(side)?;
            lines.iter().position(|at| *at == line)
        };
        let top = match (top(DiffSide::Original), top(DiffSide::Modified)) {
            // A removed line above the view, whose top is among added ones.
            (Some(removed), Some(line))
                if removed < line && lines[line - 1].side() == DiffSide::Modified =>
            {
                Some(line)
            }
            (Some(removed), _) => Some(removed),
            (None, line) => line,
        };
        match top.unwrap_or(0) {
            0 => (ix > 0).then(|| Self::File(path.clone())),
            line => Some(Self::Line(lines[line].clone())),
        }
    }

    /// This place of `old` in `new`, or the nearest one left.
    fn follow(self, old: &[DiffFile], new: &[DiffFile]) -> Option<Self> {
        let path = match &self {
            Self::File(path) => path,
            Self::Line(line) => line.path(),
        };
        let has = |path: &SharedString| new.iter().any(|file| file.path() == path);
        if !has(path) {
            let ix = old.iter().position(|file| file.path() == path)?;
            let (before, after) = old.split_at(ix);
            let left = after.iter().chain(before.iter().rev());
            let left = left.map(DiffFile::path).find(|path| has(path));
            return left.cloned().map(Self::File);
        }
        match self {
            Self::File(_) => Some(self),
            Self::Line(line) => {
                let path = line.path().clone();
                let went = follow_line(&line, old, new);
                Some(went.map_or(Self::File(path), |(line, _)| Self::Line(line)))
            }
        }
    }
}

/// Where `line`, of a file in `old`, is in `new`.
fn follow_line(
    line: &DiffLinePosition,
    old: &[DiffFile],
    new: &[DiffFile],
) -> Option<(DiffLinePosition, Followed)> {
    let lines = |files: &'_ [DiffFile]| -> Option<Vec<(DiffLinePosition, SharedString)>> {
        let file = files.iter().find(|file| file.path() == line.path())?;
        let lines = file.source_lines();
        Some(lines.map(|(at, text)| (at, text.clone())).collect())
    };
    let (old, new) = (lines(old)?, lines(new)?);
    let at = old.iter().position(|(at, _)| at == line)?;
    let went = follow(&texts(&old), &texts(&new), at)?;
    Some((new[went.at()].0.clone(), went))
}

/// What tells one line of a file's changes from another, wherever it is.
fn texts(lines: &[(DiffLinePosition, SharedString)]) -> Vec<(DiffSide, &str)> {
    lines
        .iter()
        .map(|(at, text)| (at.side(), text.as_str()))
        .collect()
}

/// The lines `range` selects in `old`, in `new`, if both ends are there.
fn follow_range(
    range: &DiffLineRange,
    old: &[DiffFile],
    new: &[DiffFile],
) -> Option<DiffLineRange> {
    let end = |side, line| {
        let line = DiffLinePosition::new(range.path().clone(), side, line);
        let (line, went) = follow_line(&line, old, new)?;
        went.same().map(|_| line)
    };
    let start = end(range.side(), range.start())?;
    let end = end(range.end_side(), range.end())?;
    let range = DiffLineRange::new(range.path().clone(), start.side(), start.line(), end.line());
    Some(range.with_end_side(end.side()))
}

/// Use the same order, spacing and colours for the patch and each file.
fn line_counts(added: usize, deleted: usize, cx: &App) -> impl gpui_kit::Styled + IntoElement {
    let theme = cx.theme();
    h_flex()
        .flex_shrink_0()
        .gap(space::SIBLING)
        .text_xs()
        .font_medium()
        .child(div().text_color(theme.green).child(format!("+{added}")))
        .child(div().text_color(theme.red).child(format!("−{deleted}")))
}

/// What the files' headers share.
struct Header {
    /// Which is drawn above the others, as each notes.
    topmost: TopHeader,
    /// The repository's top folder, which the files' paths are from.
    repository: PathBuf,
    links: TabLinks,
    menu: Entity<HeldMenu>,
    /// The keyboard's place in the changes, which scrolls them.
    changes: FocusHandle,
}

/// `file`'s header: its path (old → new for a rename), lines added in
/// green and removed in red, as the summary above shows them, and how the
/// file changed when it was added, deleted or renamed. It is a Tab stop,
/// for the keyboard to open its menu.
fn file_header(
    file: &DiffFile,
    header: &Header,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let name: SharedString = match (file.original_path(), file.modified_path()) {
        (Some(old), Some(new)) if old != new => format!("{old} → {new}").into(),
        _ => file.path().clone(),
    };
    let status = match file.status() {
        DiffFileStatus::Added => Some("Added"),
        DiffFileStatus::Deleted => Some("Deleted"),
        DiffFileStatus::Renamed => Some("Renamed"),
        DiffFileStatus::Copied => Some("Copied"),
        _ if file.is_binary() => Some("Binary"),
        _ => None,
    };
    let counted = file.additions() + file.deletions() > 0;
    let whole = name.clone();
    let (top, path) = (Rc::clone(&header.topmost), file.path().clone());
    let (repository, links) = (header.repository.clone(), header.links.clone());
    let changes = header.changes.clone();
    let menu_path = path.clone();
    // A file git no longer tracks but that is still there is listed twice:
    // deleted, and added.
    let id = SharedString::from(match file.status() {
        DiffFileStatus::Deleted => format!("diff-deleted-file-{path}"),
        _ => format!("diff-file-{path}"),
    });
    let focus = window.use_keyed_state((ElementId::from(id.clone()), "focus"), cx, |_, cx| {
        cx.focus_handle().tab_stop(true)
    });
    let focus = focus.read(cx).clone();
    let theme = cx.theme();
    h_flex()
        .id(id)
        .test_support()
        .role(Role::Group)
        .aria_label(name.clone())
        .track_focus(&focus)
        .rounded(theme.radius)
        .when(focus.is_focused(window), |this| {
            this.focus_ring_style(window, cx)
        })
        // A click goes on taking the keyboard to the changes, to scroll
        // them.
        .on_any_mouse_down(move |_, window, cx| {
            window.focus(&changes, cx);
            window.prevent_default();
        })
        .on_prepaint(move |bounds, _, _| {
            let mut top = top.borrow_mut();
            if top.as_ref().is_none_or(|(y, _)| bounds.top() < *y) {
                *top = Some((bounds.top(), path));
            }
        })
        .w_full()
        .min_w_0()
        .gap(space::SIBLING)
        .child(
            div()
                .id(name.clone())
                .flex_1()
                .min_w_0()
                .truncate()
                // Keep the filename and, on a rename, the destination.
                .text_ellipsis_start()
                .font_semibold()
                .tooltip(crate::tooltip::unless_menu(move || {
                    Tooltip::new(whole.clone())
                }))
                .child(name),
        )
        .children(status.map(|status| {
            div()
                .flex_shrink_0()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(status)
        }))
        .when(counted, |this| {
            this.child(line_counts(file.additions(), file.deletions(), cx))
        })
        .held_menu(&header.menu, move |menu, _, cx| {
            links.file_menu(&repository, &menu_path, menu, cx)
        })
}

impl Render for DiffSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        if matches!(self.status, Status::Ready { .. }) {
            if let Some(files) = self.unshown.take() {
                self.show(files, window, cx);
            }
        }
        let changes = match &self.status {
            Status::Loading => message(
                "Reading the changes…",
                Some(Spinner::new().into_any_element()),
            ),
            Status::NotGit => message("This session's folder isn't in a git repository.", None),
            Status::Failed(why) => message_with_action(
                why.clone(),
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
                    failed_read("diff", why.clone(), |button| {
                        button.loading(self.reading).on_click(retry)
                    })
                }))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(self.render_changes(window, cx)),
                )
                .into_any_element(),
        };
        // Whatever the changes become, their menu is in sight while open.
        div().size_full().child(self.menu.clone()).child(changes)
    }
}

/// Reads the changes at `cwd` through `host`, and parses them on
/// `executor`.
async fn read(
    host: Result<Host, NoHost>,
    cwd: PathBuf,
    executor: BackgroundExecutor,
) -> Result<Changes, String> {
    let host = host.map_err(|why| why.to_string())?;
    let patch = host
        .diff(&cwd, PATCH_LIMIT)
        .await
        .map_err(|why| why.to_string())?;
    let Some(patch) = patch else {
        return Ok(Changes::NotGit);
    };
    executor
        .spawn(async move {
            let files = DiffFile::parse(&String::from_utf8_lossy(&patch.bytes))
                .map_err(|error| format!("Couldn't read git's diff: {error}"))?;
            Ok(Changes::Patch(patch, files))
        })
        .await
}
