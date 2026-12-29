//! Changed files and their diff, as Changes and the Changes tab of a pull
//! request both show them: a list of the files ([`list`]), and
//! [`ChangesView`]. Whoever has the patches gives them
//! ([`ChangedFiles::set`]) and draws the line that sums them up
//! ([`ChangedFiles::summary`]).
//!
//! The list stands beside the diff where that leaves it room, and else over
//! it. On a phone's page it opens in the diff's place, from the line that
//! sums the changes up. A single file needs no list. It marks the file the
//! diff is at, and moves only to keep that in sight as the diff goes on to
//! another: not on a click in it, nor as new changes come. Nor do these move
//! the diff: over it, the list keeps its height until the user next picks a
//! file, unless they are still at the first one.

mod list;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    diff::DiffLinePosition,
    h_flex,
    list::{List, ListState},
    v_flex, ActiveTheme as _, ElementExt as _, Icon, IndexPath, Sizable as _,
};
use gpui_kit::{
    div, point, relative, rems, AnyElement, App, AppContext as _, Context, Div, Entity,
    EventEmitter, FocusHandle, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Rems, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use rho_ui_core::LeftOutFile;

use self::list::{row_height, FileList, Rows};
use super::{
    diff::{AtFile, ChangesView, Group, LineGone},
    links::TabLinks,
};
use crate::{design::space, window_fit::Room};

/// How wide the list is beside the diff.
const LIST: Rems = rems(21.);

/// The narrowest it stands beside it: 25 rem are left for the diff, as wide
/// as the panel opens.
const WIDE: Rems = rems(LIST.0 + 25.);

/// The user picked a file in the list.
pub(super) struct Picked;

impl EventEmitter<Picked> for ChangedFiles {}

impl EventEmitter<LineGone> for ChangedFiles {}

/// Where the list is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Beside,
    Over,
    /// In the diff's place while open.
    Instead,
}

/// What the list has yet to do about the row it selects, for want of a
/// window.
enum Mark {
    Done,
    /// Select this file's, where it is, or else the one's the diff is at.
    Select(Option<SharedString>),
    /// Select the file's the diff is at, and bring it in sight.
    Follow,
}

/// The files and their diff.
pub(super) struct ChangedFiles {
    view: Entity<ChangesView>,
    list: Entity<ListState<FileList>>,
    /// The list's own, as the Tab stop Kit doesn't make it.
    focus: FocusHandle,
    /// What the text keeps from the panel's sides.
    inset: Rems,
    is_wide: bool,
    /// Whether the user opened the list, where it takes the diff's place.
    is_open: bool,
    /// The file the diff is at.
    at: Option<SharedString>,
    mark: Mark,
    /// How tall a row was last drawn.
    row: Pixels,
    /// How many rows the list over the diff is tall, where they fit.
    rows: usize,
    _subscriptions: [Subscription; 3],
}

impl ChangedFiles {
    /// Of files in a session's folder.
    pub(super) fn on_disk(
        links: TabLinks,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let view = cx.new(|cx| ChangesView::new(links, cx));
        Self::new(view, rems(1.), window, cx)
    }

    /// Of the files a pull request changes.
    pub(super) fn of_pull_request(
        inset: Rems,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let view = cx.new(|cx| ChangesView::of_pull_request(inset, cx));
        Self::new(view, inset, window, cx)
    }

    fn new(
        view: Entity<ChangesView>,
        inset: Rems,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let files = FileList::new(cx.weak_entity());
        let list = cx.new(|cx| ListState::new(files, window, cx));
        let focus = list.focus_handle(cx).tab_stop(true);
        list.update(cx, |list, _| list.delegate_mut().set_focus(focus.clone()));
        Self {
            _subscriptions: [
                cx.subscribe(&view, |this, _, AtFile(path), cx| {
                    // Told again of the one picked, or once new changes came.
                    if this.at.as_ref() != Some(path) {
                        this.at = Some(path.clone());
                        this.mark = Mark::Follow;
                        cx.notify();
                    }
                }),
                cx.subscribe(&view, |_, _, LineGone, cx| cx.emit(LineGone)),
                // The row the arrows were on goes with the keyboard.
                cx.on_focus_out(&focus, window, |this, _, _, cx| {
                    if matches!(this.mark, Mark::Done) {
                        this.mark = Mark::Select(None);
                        cx.notify();
                    }
                }),
            ],
            view,
            list,
            focus,
            inset,
            is_wide: false,
            is_open: false,
            at: None,
            mark: Mark::Done,
            row: Pixels::ZERO,
            rows: 0,
        }
    }

    /// Keeps `inset` at the sides of a pull request's files.
    pub(super) fn set_inset(&mut self, inset: Rems, cx: &mut Context<'_, Self>) {
        self.inset = inset;
        self.view.update(cx, |view, _| view.set_inset(inset));
        cx.notify();
    }

    /// Shows `groups`, and lists the files `left_out` of them too, from
    /// where the reader is in the diff and in the list.
    pub(super) fn set(
        &mut self,
        groups: Vec<Group>,
        left_out: &[LeftOutFile],
        cx: &mut Context<'_, Self>,
    ) {
        let rows = Rows::of(&groups, left_out);
        let list = self.list.read(cx).delegate();
        let is_at_first = self.at.as_ref().is_none_or(|at| {
            let row = list.row_of(at);
            row.is_some_and(|row| list.rows().is_first(row))
        });
        if is_at_first || list.rows().files() <= 1 {
            self.rows = rows.len();
        }
        self.view.update(cx, |view, cx| view.set_groups(groups, cx));
        let row = self.row;
        if matches!(self.mark, Mark::Done) {
            self.mark = Mark::Select(self.list.read(cx).delegate().selected());
        }
        self.list.update(cx, |list, cx| {
            let scroll = list.scroll_handle().base_handle().clone();
            let offset = scroll.offset();
            // Nothing scrolls past the list's top as files come over it.
            if offset.y < Pixels::ZERO {
                let rows_past = |at: &usize| row * (*at + 1) <= -offset.y;
                let count = list.delegate().rows().len();
                let top = (0..count).take_while(rows_past).count();
                if let Some((was, is)) = list.delegate_mut().replace(rows, top) {
                    let y = offset.y + row * was - row * is;
                    scroll.set_offset(point(offset.x, y));
                }
            } else {
                list.delegate_mut().replace(rows, 0);
            }
            cx.notify();
        });
        let list = self.list.read(cx).delegate();
        if (self.at.as_ref()).is_some_and(|at| list.row_of(at).is_none()) {
            // The one picked is gone. The diff may have started in another.
            self.at = self.view.read(cx).at().cloned();
        }
        cx.notify();
    }

    /// The groups given last.
    pub(super) fn groups<'a>(&self, cx: &'a App) -> &'a [Group] {
        self.view.read(cx).groups()
    }

    /// Whether there is any file to show or to list.
    pub(super) fn is_empty(&self, cx: &App) -> bool {
        self.groups(cx).is_empty() && self.files(cx) == 0
    }

    fn files(&self, cx: &App) -> usize {
        self.list.read(cx).delegate().rows().files()
    }

    /// Goes to the file at `path`, at `line` of it if given.
    pub(super) fn go_to(
        &mut self,
        path: SharedString,
        line: Option<DiffLinePosition>,
        cx: &mut Context<'_, Self>,
    ) {
        self.is_open = false;
        self.view.update(cx, |view, cx| view.go_to(path, line, cx));
        cx.notify();
    }

    /// Goes to the file `path`, as the user picked it in the list, whose
    /// rows stay where they are.
    fn pick(&mut self, path: SharedString, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.at = Some(path.clone());
        self.mark = Mark::Select(Some(path.clone()));
        self.rows = self.list.read(cx).delegate().rows().len();
        self.go_to(path, None, cx);
        self.view.update(cx, |view, cx| view.focus(window, cx));
        cx.emit(Picked);
    }

    /// Goes from the list back to the diff, where that was.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.is_open = false;
        // Kit's list forgets its selection on Escape.
        self.mark = Mark::Follow;
        self.view.update(cx, |view, cx| view.focus(window, cx));
        cx.notify();
    }

    /// Opens the list in the diff's place, or closes it.
    fn toggle(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.is_open {
            self.leave(window, cx);
            return;
        }
        self.is_open = true;
        self.mark = Mark::Follow;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn place(&self, window: &Window) -> Place {
        if Room::of(window) == Room::Page {
            Place::Instead
        } else if self.is_wide {
            Place::Beside
        } else {
            Place::Over
        }
    }

    /// The line that sums the changes up, which opens the list where that
    /// takes the diff's place. `label` is what is read out for `line`.
    pub(super) fn summary(
        this: &Entity<Self>,
        id: &'static str,
        label: impl Into<SharedString>,
        line: Div,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let files = this.read(cx);
        let has_diff = !files.groups(cx).is_empty();
        let opens = files.place(window) == Place::Instead && has_diff && files.files(cx) > 1;
        let line = line.w_full().gap(space::SIBLING).text_sm();
        if !opens {
            return h_flex()
                .id(id)
                .test_support()
                .aria_label(label.into())
                .min_h_10()
                .px(files.inset)
                .child(line)
                .into_any_element();
        }
        let chevron = if files.is_open {
            Lucide::ChevronDown
        } else {
            Lucide::ChevronRight
        };
        let chevron = Icon::new(chevron)
            .xsmall()
            .text_color(cx.theme().muted_foreground);
        let this = this.clone();
        Button::new(id)
            .ghost()
            .w_full()
            .h_auto()
            .min_h_10()
            .px(files.inset)
            .rounded(Pixels::ZERO)
            .accessibility_label(label)
            .aria_expanded(files.is_open)
            .on_click(move |_, window, cx| {
                this.update(cx, |this, cx| this.toggle(window, cx));
            })
            .child(line.whitespace_normal().child(chevron))
            .into_any_element()
    }

    /// Selects the row [`Self::mark`] says.
    fn select(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let (file, follows) = match std::mem::replace(&mut self.mark, Mark::Done) {
            Mark::Done => return,
            Mark::Select(file) => (file, false),
            Mark::Follow => (self.at.clone(), true),
        };
        self.list.update(cx, |list, cx| {
            let row_of = |file: Option<SharedString>| list.delegate().row_of(&file?);
            let row = row_of(file).or_else(|| row_of(self.at.clone()));
            list.set_selected_index(row, window, cx);
            if let Some(row) = row.filter(|_| follows) {
                // With the first file, its repository's name.
                let is_first = list.delegate().rows().is_first(row);
                let row = if is_first { IndexPath::new(0) } else { row };
                list.scroll_to_item(row, ScrollStrategy::Nearest, window, cx);
            }
            cx.notify();
        });
    }

    /// `this`, as wide as the tab, which [`Self::is_wide`] goes by.
    fn measured(&self, this: Div, cx: &Context<'_, Self>) -> Div {
        let (files, was_wide) = (cx.weak_entity(), self.is_wide);
        this.on_prepaint(move |bounds, window, _| {
            let is_wide = bounds.size.width >= WIDE.to_pixels(window.rem_size());
            if is_wide != was_wide {
                window.on_next_frame(move |_, cx| {
                    let _ = files.update(cx, |this, cx| {
                        this.is_wide = is_wide;
                        cx.notify();
                    });
                });
            }
        })
    }

    /// The text at the top of the diff, and the files folded, for UI tests.
    #[cfg(test)]
    pub(super) fn diff_place(&self, cx: &App) -> (Option<String>, Vec<String>) {
        self.view.read(cx).place(cx)
    }

    /// The files listed, and whether the diff has each, for UI tests.
    #[cfg(test)]
    pub(super) fn listed(&self, cx: &App) -> Vec<(String, bool)> {
        self.list.read(cx).delegate().listed()
    }

    /// The file the list marks, for UI tests.
    #[cfg(test)]
    pub(super) fn marked(&self, cx: &App) -> Option<String> {
        let marked = self.list.read(cx).delegate().selected();
        marked.map(|file| file.to_string())
    }
}

impl Render for ChangedFiles {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        self.row = row_height(window);
        self.select(window, cx);
        let body = self.measured(div().size_full(), cx);
        let has_diff = !self.groups(cx).is_empty();
        let has_list = self.files(cx) > usize::from(has_diff);
        let place = self.place(window);
        let is_instead = !has_diff || (place == Place::Instead && self.is_open);
        // The rows pad themselves by 8 px, for their background.
        let list = List::new(&self.list)
            .px(rems(self.inset.0 - 0.5))
            .py(space::SIBLING);
        let list = div()
            .id("changed-files")
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .child(list);
        if has_list && is_instead {
            return body.child(list);
        }
        let diff = div().flex_1().min_w_0().min_h_0().child(self.view.clone());
        if !has_list || place == Place::Instead {
            return body.child(diff.size_full());
        }
        let list = list.flex_shrink_0();
        if place == Place::Beside {
            let border = cx.theme().border;
            let list = list.w(LIST).border_r_1().border_color(border);
            return body.child(h_flex().size_full().items_stretch().child(list).child(diff));
        }
        let padding = space::SIBLING.to_pixels(window.rem_size()) * 2.;
        let list = list
            .h(self.row * self.rows + padding)
            .max_h(relative(1. / 3.));
        // On the diff's side: it would take a pixel of the rows' height.
        let diff = diff.border_t_1().border_color(cx.theme().border);
        body.child(v_flex().size_full().child(list).child(diff))
    }
}
