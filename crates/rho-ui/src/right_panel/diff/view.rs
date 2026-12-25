//! A list of changed files, drawn with Kit's diff view, for whoever has
//! their patch ([`super::DiffSurface`]). It reads nothing itself: it shows
//! the files it is given ([`ChangesView::set_group`]), and new ones with the
//! line at the top of the view still there ([`Spot`]), the same files
//! folded and the same lines selected.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    diff::{Diff, DiffFile, DiffFileStatus, DiffLinePosition, DiffLineRange, DiffSide, DiffState},
    h_flex,
    tooltip::Tooltip,
    ActiveTheme as _, ElementExt as _, StyledExt as _, ThemeStyled as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, AppContext as _, Context, ElementId, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};

use crate::{
    design::space,
    held_menu::{HeldMenu, HeldMenuExt as _},
    live_diff::LiveDiff,
    right_panel::{
        follow::{follow, Followed},
        links::TabLinks,
    },
};

/// The files one patch changes.
#[derive(Default)]
pub(super) struct Group {
    /// The folder their paths are from, the top of their repository.
    top: PathBuf,
    files: Vec<DiffFile>,
}

impl Group {
    /// The files `patch`, git's, changes in the repository at `top`. An
    /// 8 MiB patch takes long enough to parse
    /// ([`PATCH_LIMIT`](super::PATCH_LIMIT)) to do it off the UI thread.
    ///
    /// # Errors
    ///
    /// Fails, in words for people, if it isn't a patch.
    pub(super) fn parse(top: PathBuf, patch: &[u8]) -> Result<Self, String> {
        let files = DiffFile::parse(&String::from_utf8_lossy(patch))
            .map_err(|error| format!("Couldn't read git's diff: {error}"))?;
        Ok(Self { top, files })
    }
}

/// The file whose header is drawn highest in the view, and where: the one
/// the view starts in, as Kit pins its header there once it scrolls past.
type TopHeader = Rc<RefCell<Option<(Pixels, SharedString)>>>;

/// The list. With no files, it draws nothing but a menu still open.
pub(super) struct ChangesView {
    links: TabLinks,
    /// The menu open on a file's header.
    menu: Entity<HeldMenu>,
    /// The folder the files' paths are from.
    top: PathBuf,
    state: Entity<DiffState>,
    top_header: TopHeader,
    /// The files given until the next render puts them in [`Self::state`].
    /// Where the reader is comes from how that was last drawn, which may be
    /// several patches ago behind another tab.
    unshown: Option<Vec<DiffFile>>,
}

impl ChangesView {
    pub(super) fn new(links: TabLinks, cx: &mut Context<'_, Self>) -> Self {
        Self {
            links,
            menu: cx.new(|_| HeldMenu::default()),
            top: PathBuf::new(),
            state: cx.new(|cx| DiffState::new([], cx)),
            top_header: TopHeader::default(),
            unshown: None,
        }
    }

    /// Has the view show `group` in place of what it shows, from where the
    /// reader is, drawn or behind another tab. It does so even for the same
    /// files, which highlights them anew: whoever has the patch compares it
    /// with the last one, and leaves the view alone if nothing changed.
    pub(super) fn set_group(&mut self, group: Group, cx: &mut Context<'_, Self>) {
        self.top = group.top;
        self.unshown = Some(group.files);
        cx.notify();
    }

    /// The files given last, drawn yet or not.
    pub(super) fn files<'a>(&'a self, cx: &'a App) -> &'a [DiffFile] {
        let shown = self.state.read(cx).files();
        self.unshown.as_deref().unwrap_or(shown)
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

    /// The text at the top of the view: a line, or a file's path; and the
    /// files folded, for UI tests.
    #[cfg(test)]
    pub(super) fn place(&self, cx: &App) -> (Option<String>, Vec<String>) {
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
        let files = self.files(cx).iter().map(DiffFile::path);
        let folded = files.filter(|path| state.is_file_collapsed(path));
        let folded = folded.map(ToString::to_string).collect();
        (top, folded)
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
pub(super) fn line_counts(
    added: usize,
    deleted: usize,
    cx: &App,
) -> impl gpui_kit::Styled + IntoElement {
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
/// green and removed in red, and how the file changed when it was added,
/// deleted or renamed. It is a Tab stop, for the keyboard to open its menu.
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

impl Render for ChangesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        if let Some(files) = self.unshown.take() {
            self.show(files, window, cx);
        }
        // Whatever the files become, their menu is in sight while open.
        let view = div().child(self.menu.clone());
        if self.files(cx).is_empty() {
            return view;
        }
        let forget = Rc::clone(&self.top_header);
        let header = Header {
            topmost: Rc::clone(&self.top_header),
            repository: self.top.clone(),
            links: self.links.clone(),
            menu: self.menu.clone(),
            changes: self.state.focus_handle(cx),
        };
        view.size_full()
            // Runs before the headers inside are placed.
            .on_prepaint(move |_, _, _| *forget.borrow_mut() = None)
            .child(LiveDiff::new(
                &self.state,
                Diff::new(&self.state)
                    .soft_wrap(true)
                    .render_header(move |file, window, cx| file_header(file, &header, window, cx))
                    .size_full(),
            ))
    }
}
