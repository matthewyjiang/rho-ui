//! A list of changed files, drawn with Kit's diff view, for whoever has
//! their patches ([`super::DiffSurface`], and the Changes tab of a pull
//! request). It reads nothing itself: it
//! shows the files it is given ([`ChangesView::set_groups`]), and new ones
//! with the line at the top of the view still there ([`Spot`]), the same
//! files folded and the same lines selected.
//!
//! Kit has no row between files. A group's heading is a file without lines,
//! at the group's name, whose header is drawn as the heading.

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    path::Path,
    rc::Rc,
};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{TestSupportExt as _, TextSelection};
use gpui_kit::component::{
    diff::{
        Diff, DiffEvent, DiffFile, DiffFileStatus, DiffLinePosition, DiffLineRange, DiffSide,
        DiffState,
    },
    h_flex,
    menu::{PopupMenu, PopupMenuItem},
    tooltip::Tooltip,
    ActiveTheme as _, ElementExt as _, Icon, Sizable as _, StyledExt as _, ThemeStyled as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, rems, App, AppContext as _, Bounds, ClipboardItem, Context, ElementId, Entity,
    EventEmitter, FocusHandle, Focusable as _, InteractiveElement as _, IntoElement,
    LongPressEvent, MouseButton, ParentElement as _, Pixels, Rems, Render, Role, ScrollEvent,
    SharedString, StatefulInteractiveElement as _, Styled as _, TouchPhase, Window,
};
use rho_ui_core::PullRequestId;

use super::group::{split, Group};
use crate::{
    composer::{self, ComposerState, Quoted, Quotes},
    design::space,
    held_menu::{HeldMenu, HeldMenuExt as _},
    highlight,
    live_diff::LiveDiff,
    right_panel::{
        follow::{follow, Followed},
        links::TabLinks,
        quoted_lines::{find, Line, Of, Place},
    },
};

/// The file whose header is drawn highest in the view, and where: the one
/// the view starts in, as Kit pins its header there once it scrolls past.
type TopHeader = Rc<RefCell<Option<(Pixels, SharedString)>>>;

/// Where the files listed are.
#[derive(Clone)]
enum Files {
    /// In the session's folder, whose links offer each its menu.
    OnDisk(TabLinks),
    /// In a pull request. Their names end as far from the panel's side as
    /// the rest of its page.
    InPullRequest {
        inset: Rems,
        /// Which, as a message names it.
        name: SharedString,
        links: TabLinks,
    },
}

impl Files {
    fn links(&self) -> &TabLinks {
        match self {
            Self::OnDisk(links) | Self::InPullRequest { links, .. } => links,
        }
    }

    /// What a pull request's page keeps at the sides.
    fn inset(&self) -> Option<Rems> {
        match *self {
            Self::OnDisk(_) => None,
            Self::InPullRequest { inset, .. } => Some(inset),
        }
    }

    /// The menu of the file at `path` in the repository at `top`.
    fn menu(
        &self,
        top: &Path,
        path: &str,
        menu: PopupMenu,
        cx: &mut Context<'_, PopupMenu>,
    ) -> PopupMenu {
        match self {
            Self::OnDisk(links) => {
                links.file_menu(crate::link_menu::FileMenu::Link, top, path, menu, cx)
            }
            Self::InPullRequest { .. } => {
                let path = path.to_owned();
                let copy = PopupMenuItem::new("Copy path").icon(Lucide::Copy);
                menu.item(copy.on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                }))
            }
        }
    }
}

/// The view starts in another file than it did, or went to this one, which
/// near the end may show under others: it is the last told of until the view
/// starts in yet another.
pub(in crate::right_panel) struct AtFile(pub(in crate::right_panel) SharedString);

impl EventEmitter<AtFile> for ChangesView {}

/// The diff doesn't have the line it was to go to; it shows the line's file.
pub(in crate::right_panel) struct LineGone;

impl EventEmitter<LineGone> for ChangesView {}

/// The list. With no files, it draws nothing but a menu still open.
pub(in crate::right_panel) struct ChangesView {
    files: Rc<Files>,
    /// The menu open on a file's header.
    menu: Entity<HeldMenu>,
    groups: Rc<[Group]>,
    /// The files and headings folded, those [`Self::state`] doesn't have
    /// included: a folded heading's files are left out of it.
    folded: HashSet<SharedString>,
    state: Entity<DiffState>,
    top_header: TopHeader,
    /// Whether [`Self::state`] is behind [`Self::groups`] or the headings
    /// folded, which the next render mends. Where the reader is comes from
    /// how the state was last drawn, which may be several patches ago behind
    /// another tab.
    stale: bool,
    /// The file it started in as last drawn.
    at: Option<SharedString>,
    /// Whether [`Self::state`] was drawn yet.
    is_drawn: bool,
    /// The file to go to, and the line of it, once it is drawn.
    sought: Option<(SharedString, Option<DiffLinePosition>)>,
    /// How many draws are left until it is where it went: Kit makes the
    /// header it pins before it places the rows, which near the end can't
    /// go as far up as asked, so the first draw may start in the file it
    /// went to and the second in one before.
    landing: u8,
    pointer: Rc<RefCell<Pointer>>,
}

impl ChangesView {
    /// One of files in the session's folder.
    pub(in crate::right_panel) fn new(links: TabLinks, cx: &mut Context<'_, Self>) -> Self {
        Self::of(Files::OnDisk(links), cx)
    }

    /// One of the files a pull request changes, which needn't be on disk.
    pub(in crate::right_panel) fn of_pull_request(
        id: &PullRequestId,
        inset: Rems,
        links: TabLinks,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let name = id.to_string().into();
        Self::of(Files::InPullRequest { inset, name, links }, cx)
    }

    fn of(files: Files, cx: &mut Context<'_, Self>) -> Self {
        Self {
            files: Rc::new(files),
            menu: cx.new(|_| HeldMenu::default()),
            groups: Rc::default(),
            folded: HashSet::new(),
            state: cx.new(|cx| highlight::diff([], cx)),
            top_header: TopHeader::default(),
            stale: false,
            at: None,
            is_drawn: false,
            sought: None,
            landing: 0,
            pointer: Rc::default(),
        }
    }

    /// Keeps `inset` at the sides of the names of a pull request's files.
    pub(in crate::right_panel) fn set_inset(&mut self, inset: Rems) {
        if let Files::InPullRequest { inset: now, .. } = Rc::make_mut(&mut self.files) {
            *now = inset;
        }
    }

    /// Goes to the file at `path`, open, at `line` of it if given.
    pub(in crate::right_panel) fn go_to(
        &mut self,
        path: SharedString,
        line: Option<DiffLinePosition>,
        cx: &mut Context<'_, Self>,
    ) {
        // A folded heading's files are left out of the state.
        let heading = split(&path).0.map(str::to_owned);
        self.state.update(cx, |state, cx| {
            if let Some(heading) = heading.filter(|heading| state.is_file_collapsed(heading)) {
                state.set_file_collapsed(&heading, false, cx);
                self.stale = true;
            }
        });
        self.sought = Some((path, line));
        cx.notify();
    }

    /// The file it started in as last drawn.
    pub(in crate::right_panel) fn at(&self) -> Option<&SharedString> {
        self.at.as_ref()
    }

    /// Whether nothing is scrolled past, as last drawn.
    pub(in crate::right_panel) fn is_at_top(&self, cx: &App) -> bool {
        let header = self.top_header.borrow();
        Spot::of(self.state.read(cx), header.as_ref().map(|(_, path)| path)).is_none()
    }

    /// Gives it the keyboard, to scroll with.
    pub(in crate::right_panel) fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.state.focus_handle(cx), cx);
    }

    /// Goes to what is sought, but only in a state drawn before: until it
    /// is, Kit doesn't know the height of the header pinned over the line.
    fn seek(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        if !self.is_drawn {
            let view = cx.entity_id();
            window.on_next_frame(move |_, cx| cx.notify(view));
            return;
        }
        let Some((path, line)) = self.sought.take() else {
            return;
        };
        let is_gone = self.state.update(cx, |state, cx| {
            state.set_file_collapsed(&path, false, cx);
            let is_gone = line.as_ref().is_some_and(|line| !state.has_line(line));
            match line.filter(|_| !is_gone) {
                Some(line) => state.scroll_to_line(line, cx),
                None => state.scroll_to_file(&path, cx),
            }
            is_gone
        });
        self.landing = 2;
        cx.emit(AtFile(path));
        if is_gone {
            cx.emit(LineGone);
        }
    }

    /// Tells of the file the view starts in, as it was just drawn.
    fn drawn_at(&mut self, path: SharedString, cx: &mut Context<'_, Self>) {
        self.is_drawn = true;
        let is_landing = self.landing > 0;
        if is_landing {
            self.landing -= 1;
            cx.notify();
        }
        if self.at.as_ref() != Some(&path) {
            self.at = Some(path.clone());
            // Told as it went there, or will be.
            if !is_landing && self.sought.is_none() {
                cx.emit(AtFile(path));
            }
        }
    }

    /// Has the view show `groups` in place of what it shows, from where the
    /// reader is, drawn or behind another tab. It does so even for the same
    /// files, which highlights them anew: whoever has the patches compares
    /// them with the last ones, and leaves the view alone if nothing changed.
    pub(in crate::right_panel) fn set_groups(
        &mut self,
        groups: Vec<Group>,
        cx: &mut Context<'_, Self>,
    ) {
        self.groups = groups.into();
        self.stale = true;
        cx.notify();
    }

    /// The groups given last, drawn yet or not.
    pub(in crate::right_panel) fn groups(&self) -> &[Group] {
        &self.groups
    }

    /// Leaves a heading's files out as it is folded, and brings them back as
    /// it is opened.
    fn on_folded(&mut self, _: Entity<DiffState>, event: &DiffEvent, cx: &mut Context<'_, Self>) {
        if let DiffEvent::FileCollapsed(path) | DiffEvent::FileExpanded(path) = event {
            if heading(&self.groups, path).is_some() {
                self.stale = true;
                cx.notify();
            }
        }
    }

    /// The files and headings folded now, of those still in the list.
    fn folded(&self, cx: &App) -> HashSet<SharedString> {
        let state = self.state.read(cx);
        let shown: HashSet<_> = state.files().iter().map(DiffFile::path).collect();
        let files = self.groups.iter().flat_map(|group| &group.files);
        let names = self.groups.iter().filter_map(|group| group.name.as_ref());
        files
            .map(DiffFile::path)
            .chain(names)
            .filter(|path| {
                if shown.contains(path) {
                    state.is_file_collapsed(path)
                } else {
                    self.folded.contains(*path)
                }
            })
            .cloned()
            .collect()
    }

    /// Shows the groups in place of the last ones, from the same place, with
    /// the same files folded and the same lines selected.
    ///
    /// They go in a state of their own: one that has been drawn can only
    /// scroll a line to under the pinned header, which would move the view
    /// by the header's height each time, while a new one puts it at the top.
    fn show(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.folded = self.folded(cx);
        self.is_drawn = false;
        let files: Vec<DiffFile> = self
            .groups
            .iter()
            .flat_map(|group| {
                let heading = group.name.clone();
                let open = heading.as_ref().is_none_or(|it| !self.folded.contains(it));
                let files = group.files.iter().filter(move |_| open).cloned();
                heading
                    .map(|name| DiffFile::unchanged(name, ""))
                    .into_iter()
                    .chain(files)
            })
            .collect();
        let folded = self.folded.clone();
        let old = self.state.read(cx);
        let selected = old
            .selected_lines()
            .and_then(|range| follow_range(&range, old.files(), &files));
        let spot = Spot::of(old, self.top_header.borrow().as_ref().map(|(_, path)| path))
            .and_then(|spot| spot.follow(old.files(), &files));
        // On a file's header too, which goes with the old state.
        let focused = old.focus_handle(cx).contains_focused(window, cx);
        self.state = cx.new(|cx| {
            let mut state = highlight::diff(files, cx);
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
        cx.subscribe(&self.state, Self::on_folded).detach();
        if focused {
            window.focus(&self.state.focus_handle(cx), cx);
        }
        composer::offer_anew(&cx.entity(), window, cx);
    }

    /// The text at the top of the view: a line, or a file's path; and the
    /// files folded, for UI tests.
    #[cfg(test)]
    pub(in crate::right_panel) fn place(&self, cx: &App) -> (Option<String>, Vec<String>) {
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
        let folds = self.folded(cx);
        let files = self.groups.iter().flat_map(|group| &group.files);
        let names = self.groups.iter().filter_map(|group| group.name.as_ref());
        let folded = names.chain(files.map(DiffFile::path));
        let folded = folded.filter(|path| folds.contains(*path));
        let folded = folded.map(ToString::to_string).collect();
        (top, folded)
    }
}

/// Where in the changes the pointer selects text: Kit tells no lines of that.
#[derive(Default)]
struct Pointer {
    is_down: bool,
    /// The line of the letter it is over.
    over: Option<DiffLinePosition>,
    /// The line of the last letter it was over while it was down.
    selected: Option<DiffLinePosition>,
}

impl Pointer {
    fn hover(&mut self, over: Option<DiffLinePosition>) {
        if self.is_down && over.is_some() {
            self.selected.clone_from(&over);
        }
        self.over = over;
    }

    fn press(&mut self) {
        self.is_down = true;
        self.selected.clone_from(&self.over);
    }

    /// Follows what Kit's hover doesn't tell.
    fn listen(this: &Rc<RefCell<Self>>, window: &mut Window) {
        // Another letter comes under it as it rests.
        let pointer = Rc::clone(this);
        window.on_mouse_event(move |_: &ScrollEvent, phase, _, _| {
            if phase.capture() {
                pointer.borrow_mut().over = None;
            }
        });
        // A finger's selection has none.
        let pointer = Rc::clone(this);
        window.on_mouse_event(move |event: &LongPressEvent, phase, _, _| {
            if phase.capture() && event.phase == TouchPhase::Started {
                pointer.borrow_mut().selected = None;
            }
        });
    }
}

impl Quotes for ChangesView {
    fn composer(&self, cx: &App) -> Option<Entity<ComposerState>> {
        self.files.links().composer(cx)
    }

    fn quoted(&self, _: &mut Window, cx: &mut App) -> Option<Quoted> {
        let state = self.state.read(cx);
        let text = state.selected_text(cx);
        let trimmed = text.trim_end_matches('\n');
        if let Some(range) = state.selected_lines() {
            let file = file_at(state.files(), range.path())?;
            let lines = lines_in(file, &range)?;
            return self.in_file(file, cx, |place| {
                // Kit tells which lines are removed, but not which of those
                // before the change are still there.
                if is_before(&range) && lines.len() < trimmed.split('\n').count() {
                    let (first, last) = (range.start(), range.end());
                    return Some(place.quote_before(first.min(last), first.max(last), trimmed));
                }
                place.quote(&lines)
            });
        }
        if trimmed.trim().is_empty() {
            return None;
        }
        let at = self.pointer.borrow().selected.clone();
        let file = if let Some(at) = &at {
            file_at(state.files(), at.path()).filter(|file| has_text(file, trimmed))
        } else {
            // A finger's selection.
            let mut files = state.files().iter().filter(|file| has_text(file, trimmed));
            files.next().filter(|_| files.next().is_none())
        };
        let Some(file) = file else {
            return Quoted::passage(trimmed);
        };
        let lines = lines_of(file, trimmed, at.as_ref());
        self.in_file(file, cx, |place| match lines {
            Some(lines) => place.quote(&lines),
            None => place.quote_text(trimmed),
        })
    }

    fn deselect(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        (self.state).update(cx, |state, cx| state.set_selected_lines(None, cx));
        TextSelection::clear(window, cx);
    }
}

impl ChangesView {
    /// Has `quote` quote lines of `file`.
    fn in_file(
        &self,
        file: &DiffFile,
        cx: &App,
        quote: impl FnOnce(Place<'_>) -> Option<Quoted>,
    ) -> Option<Quoted> {
        let (name, path) = split(file.path());
        let (path, of) = match &*self.files {
            Files::OnDisk(links) => {
                let group = self.groups.iter().find(|it| it.name.as_deref() == name)?;
                (links.path_in(&group.top, path, cx)?, Of::File)
            }
            Files::InPullRequest { name, .. } => (path.to_owned(), Of::PullRequest(name)),
        };
        let language = file.language();
        quote(Place {
            path: &path,
            of,
            language: &language,
        })
    }
}

/// Whether `range` is numbered as the file was before the change.
fn is_before(range: &DiffLineRange) -> bool {
    (range.side(), range.end_side()) == (DiffSide::Original, DiffSide::Original)
}

fn file_at<'a>(files: &'a [DiffFile], path: &SharedString) -> Option<&'a DiffFile> {
    files.iter().find(|file| file.path() == path)
}

/// The lines of `file` and those removed from it, in the change's order.
fn all_lines(file: &DiffFile) -> impl Iterator<Item = Line<'_>> {
    file.source_lines().map(|(at, text)| Line {
        number: at.line(),
        is_removed: at.side() == DiffSide::Original,
        text,
    })
}

/// Those of them that `range` selects. On one side alone, the other's aren't.
fn lines_in<'a>(file: &'a DiffFile, range: &DiffLineRange) -> Option<Vec<Line<'a>>> {
    let ends = [
        (range.side(), range.start()),
        (range.end_side(), range.end()),
    ]
    .map(|(side, line)| (side == DiffSide::Original, line));
    let [(is_removed, start), (is_end_removed, end)] = ends;
    if is_removed == is_end_removed {
        let numbers = start.min(end)..=start.max(end);
        let lines = all_lines(file)
            .filter(|line| line.is_removed == is_removed && numbers.contains(&line.number));
        return Some(lines.collect());
    }
    let lines: Vec<_> = all_lines(file).collect();
    let [a, b] = ends.map(|end| {
        lines
            .iter()
            .position(|line| (line.is_removed, line.number) == end)
    });
    let (a, b) = (a?, b?);
    Some(lines[a.min(b)..=a.max(b)].to_vec())
}

/// Whether `text` is somewhere on one side of `file`.
fn has_text(file: &DiffFile, text: &str) -> bool {
    [false, true].into_iter().any(|is_removed| {
        let lines = all_lines(file).filter(|line| line.is_removed == is_removed);
        let lines: Vec<_> = lines.map(|line| line.text).collect();
        lines.join("\n").contains(text)
    })
}

/// Those that `text`, selected by its letters, is in, on one side as Kit
/// selects it: at `pointed` or, if that isn't known, where it only is once.
fn lines_of<'a>(
    file: &'a DiffFile,
    text: &str,
    pointed: Option<&DiffLinePosition>,
) -> Option<Vec<Line<'a>>> {
    let on_side = |is_removed| {
        let lines: Vec<_> = all_lines(file)
            .filter(|line| line.is_removed == is_removed)
            .collect();
        let near = pointed.map(|at| {
            let before = lines.iter().take_while(|line| line.number < at.line());
            before.count()
        });
        let texts: Vec<_> = lines.iter().map(|line| line.text).collect();
        let (first, last) = find(&texts, text, near)?;
        Some(lines[first..=last].to_vec())
    };
    match pointed.map(DiffLinePosition::side) {
        Some(side) => on_side(side == DiffSide::Original),
        None => match (on_side(false), on_side(true)) {
            (Some(_), Some(_)) => None,
            (there, removed) => there.or(removed),
        },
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
pub(in crate::right_panel) fn line_counts(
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

/// How a file changed, unless only its lines did.
pub(in crate::right_panel) fn status_word(status: DiffFileStatus) -> Option<&'static str> {
    match status {
        DiffFileStatus::Added => Some("Added"),
        DiffFileStatus::Deleted => Some("Deleted"),
        DiffFileStatus::Renamed => Some("Renamed"),
        DiffFileStatus::Copied => Some("Copied"),
        _ => None,
    }
}

/// What the files' headers share.
struct Header {
    /// Which is drawn above the others, as each notes.
    topmost: TopHeader,
    groups: Rc<[Group]>,
    /// Whether the headers drawn now are the list's rows. The copy Kit pins
    /// over the list is drawn before them, as the list is laid out.
    rows: Rc<Cell<bool>>,
    files: Rc<Files>,
    menu: Entity<HeldMenu>,
    /// The keyboard's place in the changes, which scrolls them.
    changes: FocusHandle,
}

/// The group whose heading `file` is, as [`ChangesView::show`] lists it.
fn heading<'a>(groups: &'a [Group], file: &SharedString) -> Option<&'a Group> {
    groups
        .iter()
        .find(|group| group.name.as_ref() == Some(file))
}

/// The heading over `group`'s files: its name, and the lines its files add
/// and remove, on a background that sets it over the files' own headers.
fn group_header(name: SharedString, group: &Group, header: &Header, cx: &App) -> impl IntoElement {
    let (added, deleted) = lines_changed(&group.files);
    let theme = cx.theme();
    h_flex()
        .id(SharedString::from(format!("diff-group-{name}")))
        .test_support()
        .role(Role::Heading)
        .aria_label(name.clone())
        .on_prepaint(note_top(&header.topmost, name.clone()))
        .w_full()
        .min_w_0()
        .gap(space::SIBLING)
        .relative()
        // All of Kit's bar, which has the chevron before this and room
        // around it (gpui-component 1.1.0 `diff/mod.rs`, `file_header_bar`).
        // See-through, as it is drawn over the chevron.
        .child(
            div()
                .absolute()
                .left(rems(-1.75))
                .right(rems(-0.75))
                .top(rems(-0.25))
                .bottom(rems(-0.25))
                .bg(theme.foreground.opacity(0.06)),
        )
        .child(Icon::new(Lucide::FolderGit2).small())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_semibold()
                .child(name),
        )
        .when(added + deleted > 0, |this| {
            this.child(line_counts(added, deleted, cx))
        })
}

/// The lines `files` add and remove.
pub(in crate::right_panel) fn lines_changed<'a>(
    files: impl IntoIterator<Item = &'a DiffFile>,
) -> (usize, usize) {
    files.into_iter().fold((0, 0), |(added, deleted), file| {
        (added + file.additions(), deleted + file.deletions())
    })
}

/// Notes in `topmost` a header placed for `path`, if none is above it.
fn note_top(
    topmost: &TopHeader,
    path: SharedString,
) -> impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static {
    let topmost = Rc::clone(topmost);
    move |bounds, _, _| {
        let mut top = topmost.borrow_mut();
        if top.as_ref().is_none_or(|(y, _)| bounds.top() < *y) {
            *top = Some((bounds.top(), path));
        }
    }
}

/// `file`'s header: its path (old → new for a rename), lines added in
/// green and removed in red, and how the file changed when it was added,
/// deleted or renamed. It is a Tab stop, for the keyboard to open its menu.
/// The one pinned over the list names its group too, whose heading may be
/// out of view.
fn file_header(
    file: &DiffFile,
    header: &Header,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let (group, path) = split(file.path());
    let group = header.groups.iter().find(|it| it.name.as_deref() == group);
    // The paths, as `word` words each.
    let named = |word: &dyn Fn(&str) -> String| -> SharedString {
        match (file.original_path(), file.modified_path()) {
            (Some(old), Some(new)) if old != new => format!("{} → {}", word(old), word(new)),
            _ => word(file.path()),
        }
        .into()
    };
    let name = named(&|key| split(key).1.to_owned());
    let whole = named(&|key| match split(key) {
        (Some(group), path) => format!("{group}/{path}"),
        (None, path) => path.to_owned(),
    });
    let status = status_word(file.status()).or_else(|| file.is_binary().then_some("Binary"));
    let counted = file.additions() + file.deletions() > 0;
    let pinned_in = group.and_then(|group| group.name.clone().filter(|_| !header.rows.get()));
    let repository = group.map_or_default(|group| group.top.clone());
    let files = Rc::clone(&header.files);
    let changes = header.changes.clone();
    let menu_path = path.to_owned();
    let inset = header.files.inset();
    let path = file.path();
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
        .aria_label(whole.clone())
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
        .on_prepaint(note_top(&header.topmost, path.clone()))
        .w_full()
        .min_w_0()
        // Kit's own 12 px end the bar.
        .when_some(inset, |this, inset| this.pr(rems(inset.0 - 0.75)).py_0p5())
        .gap(space::SIBLING)
        .children(pinned_in.map(|group| {
            let mut group = div()
                .id("diff-pinned-group")
                .test_support()
                .min_w_0()
                .truncate()
                .text_ellipsis_start()
                .text_color(theme.muted_foreground)
                .child(format!("{group} ·"));
            // Where both don't fit, more of the file's name stays.
            group.style().flex_shrink = Some(3.);
            group
        }))
        .child(
            div()
                .id(path.clone())
                .flex_auto()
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
            files.menu(&repository, &menu_path, menu, cx)
        })
}

impl Render for ChangesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        if std::mem::take(&mut self.stale) {
            self.show(window, cx);
        }
        // Whatever the files become, their menu is in sight while open.
        let view = div().child(self.menu.clone());
        if self.groups.is_empty() {
            return view;
        }
        if self.sought.is_some() {
            self.seek(window, cx);
        }
        let (forget, drawn) = (Rc::clone(&self.top_header), Rc::clone(&self.top_header));
        let (at, this) = (self.at.clone(), cx.weak_entity());
        // Else only another file is news.
        let awaited = self.landing > 0 || !self.is_drawn;
        let is_on_disk = matches!(*self.files, Files::OnDisk(_));
        let pointer = Rc::clone(&self.pointer);
        let (pressed, released) = (Rc::clone(&pointer), Rc::clone(&pointer));
        let (released_out, listening) = (Rc::clone(&pointer), Rc::clone(&pointer));
        let view = composer::follow(view.relative(), self, "", window, cx);
        let rows = Rc::<Cell<bool>>::default();
        let laid_out = Rc::clone(&rows);
        let header = Rc::new(Header {
            topmost: Rc::clone(&self.top_header),
            groups: Rc::clone(&self.groups),
            rows,
            files: Rc::clone(&self.files),
            menu: self.menu.clone(),
            changes: self.state.focus_handle(cx),
        });
        view.size_full()
            .capture_any_mouse_down(move |_, _, _| pressed.borrow_mut().press())
            .capture_any_mouse_up(move |_, _, _| released.borrow_mut().is_down = false)
            .on_mouse_up_out(MouseButton::Left, move |_, _, _| {
                released_out.borrow_mut().is_down = false;
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, (), window, _| Pointer::listen(&listening, window),
                )
                .absolute(),
            )
            // Runs before the rows inside are laid out and placed, but after
            // the header pinned over them is made.
            .on_prepaint(move |_, _, _| {
                *forget.borrow_mut() = None;
                laid_out.set(true);
            })
            .child(LiveDiff::new(
                &self.state,
                Diff::new(&self.state)
                    .soft_wrap(true)
                    .on_text_hover(move |at, _, _, _| {
                        let at = at.map(|at| at.position().clone());
                        pointer.borrow_mut().hover(at);
                    })
                    .render_header({
                        let header = Rc::clone(&header);
                        move |file, window, cx| match heading(&header.groups, file.path()) {
                            Some(group) => group_header(file.path().clone(), group, &header, cx)
                                .into_any_element(),
                            None => file_header(file, &header, window, cx).into_any_element(),
                        }
                    })
                    // Kit says that a heading's file has no changes.
                    .notice(move |file, _, cx| {
                        let group = heading(&header.groups, file.path())?;
                        let note = group.note.clone().map(|note| {
                            div()
                                .id(SharedString::from(format!("diff-note-{}", file.path())))
                                .test_support()
                                .px_3()
                                .py_2()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(note)
                        });
                        Some(div().children(note))
                    })
                    .when(!is_on_disk, gpui_kit::Styled::border_0)
                    .size_full(),
            ))
            // After the headers were placed.
            .child(div().absolute().on_prepaint(move |_, _, cx| {
                let top = drawn.borrow().as_ref().map(|(_, path)| path.clone());
                if let Some(top) = top.filter(|top| awaited || at.as_ref() != Some(top)) {
                    cx.defer(move |cx| {
                        let _ = this.update(cx, |this, cx| this.drawn_at(top, cx));
                    });
                }
            }))
    }
}
