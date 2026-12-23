//! Scrolling the transcript by a distance, as the keyboard and the
//! scrollbar do. Kit's scroller goes only to a place in an item, so
//! [`Scroll`] notes where the items on screen are drawn, and finds the place
//! that far away.

use std::{cell::Cell, cell::RefCell, collections::BTreeMap, ops::Range, rc::Rc};

use gpui_kit::base::OngoingScrollExt as _;
use gpui_kit::component::{
    message_scroller::{MessageScroller, MessageScrollerState},
    scroll::ScrollableElement as _,
    ActiveTheme as _, ElementExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, px, size, AnyElement, App, AvailableSpace, Bounds, Div, Entity, HitboxBehavior,
    IntoElement, ListOffset, OngoingScroll, ParentElement as _, Pixels, Point, ScrollEvent,
    SharedString, StyleRefinement, Styled, TouchPhase, Window,
};

use super::{
    ahead::{BuildItem, Heights},
    find::CLEAR,
    scrollbar::Bar,
    Transcript,
};
use crate::design;
use crate::parts::Edit;
use crate::scroll_keys::ScrollKey;

/// How far past the view Kit's scroller lays items out (its
/// `LIST_OVERDRAW`).
#[expect(clippy::disallowed_methods, reason = "Kit sets it in pixels")]
const LAID_OUT_PAST: Pixels = px(400.);

/// How far the wheel was turned, up if positive, since the list was at
/// `from`.
#[derive(Clone, Copy, Default)]
struct Wheel {
    turned: Pixels,
    from: ListOffset,
}

/// Where an item goes: how far below the view's top it starts, or above it
/// if that is negative.
#[derive(Clone, Copy)]
pub(super) struct Spot {
    pub(super) item: usize,
    pub(super) down: Pixels,
}

/// The transcript's scroller, and where it last drew its items.
#[derive(Clone)]
pub(super) struct Scroll {
    scroller: Entity<MessageScrollerState>,
    /// The items on screen.
    drawn: Rc<RefCell<BTreeMap<usize, Bounds<Pixels>>>>,
    /// Where the scroller shows them.
    view: Rc<Cell<Bounds<Pixels>>>,
    /// Where an item was put since the list was laid out. The list can't
    /// start above an item by a distance: until [`Self::place`] measures those
    /// before it, it is at the one before.
    pub(super) put: Rc<Cell<Option<Spot>>>,
    wheel: Rc<Cell<Wheel>>,
    /// The axis of the gesture that turns it, told as Kit tells it.
    axis: Rc<RefCell<OngoingScroll>>,
    /// How wide it was as last laid out, and whether that was another width
    /// than the time before.
    width: Rc<Cell<(Pixels, bool)>>,
    /// How tall the items are, for those above the view too.
    pub(super) heights: Rc<RefCell<Heights>>,
    /// What its scrollbar asked for.
    pub(super) bar: Rc<Cell<Bar>>,
    /// How far down it was scrolled as last drawn, for its scrollbar.
    pub(super) at: Rc<Cell<Pixels>>,
}

impl Scroll {
    pub(super) fn new(scroller: Entity<MessageScrollerState>) -> Self {
        Self {
            scroller,
            drawn: Rc::default(),
            view: Rc::default(),
            put: Rc::default(),
            wheel: Rc::default(),
            axis: Rc::default(),
            width: Rc::default(),
            heights: Rc::default(),
            bar: Rc::default(),
            at: Rc::default(),
        }
    }

    /// The items are about to be drawn anew.
    pub(super) fn redraws(&self) {
        self.drawn.borrow_mut().clear();
    }

    /// `row`, what item `item` draws, noting where.
    pub(super) fn note(&self, row: AnyElement, item: usize) -> Div {
        let this = self.clone();
        div()
            .relative()
            .w_full()
            .child(row)
            .on_prepaint(move |bounds, window, _| this.drew(item, bounds, window))
    }

    fn drew(&self, item: usize, bounds: Bounds<Pixels>, window: &Window) {
        let view = window.content_mask().bounds;
        self.view.set(view);
        self.heights.borrow_mut().note(item, bounds.size.height);
        if bounds.intersects(&view) {
            self.drawn.borrow_mut().insert(item, bounds);
        }
    }

    /// The list is about to be laid out `width` wide. At another width its
    /// texts wrap elsewhere: the first item that starts in view keeps its
    /// place, or in one taller than the view, about the same text stays.
    fn lays_out(&self, width: Pixels, cx: &mut App) {
        let (was, _) = self.width.get();
        let resized = was != width && was != Pixels::ZERO;
        self.width.set((width, resized));
        if resized && self.is_scrolled_up(cx) && !self.keep_first(cx) {
            self.scroller.update(cx, MessageScrollerState::remeasure);
        }
        self.heights.borrow_mut().set_width(width);
    }

    /// Scrolls to where the item put somewhere goes, measuring those between
    /// it and the view's top, right before the list is laid out: the list
    /// itself goes no further than the end of the item it starts in.
    fn place(&self, build: &BuildItem, window: &mut Window, cx: &mut App) {
        let Some(Spot { mut item, mut down }) = self.put.get() else {
            return;
        };
        let mut height = |item: usize| {
            let known = self.heights.borrow().of(item);
            known.unwrap_or_else(|| self.lay_out(item, build, window, cx))
        };
        while down > Pixels::ZERO && item > 0 {
            item -= 1;
            down -= height(item);
        }
        let last = self.heights.borrow().len().saturating_sub(1);
        while down < Pixels::ZERO && item < last {
            let under = down + height(item);
            if under > Pixels::ZERO {
                break;
            }
            item += 1;
            down = under;
        }
        self.to(
            ListOffset {
                item_ix: item,
                offset_in_item: (-down).max(Pixels::ZERO),
            },
            cx,
        );
    }

    /// Lays out `item` as the list does, noting how tall that is.
    pub(super) fn lay_out(
        &self,
        item: usize,
        build: &BuildItem,
        window: &mut Window,
        cx: &mut App,
    ) -> Pixels {
        let (width, _) = self.width.get();
        let space = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
        let height = div()
            .w_full()
            // As the list pads its rows.
            .px_4()
            .child(build(item, window, cx))
            .into_any_element()
            .layout_as_root(space, window, cx)
            .height;
        self.heights.borrow_mut().note(item, height);
        height
    }

    /// Keeps the first item that starts in view where it is, whatever the
    /// one the view starts in grows by; whether there is one.
    fn keep_first(&self, cx: &mut App) -> bool {
        // An item on its way to its place goes there.
        if self.put.get().is_some_and(|put| put.down > Pixels::ZERO) {
            return true;
        }
        let top = self.top(cx);
        let first = top.item_ix + usize::from(top.offset_in_item > Pixels::ZERO);
        let down = self.down(first, cx);
        let starts = first < self.scroller.read(cx).item_count() && down < self.view().size.height;
        if starts {
            self.put(first, down, cx);
        }
        starts
    }

    /// A picture in one of `items` was read, which changes its height. If
    /// the view starts in that item, what is under it stays.
    pub(super) fn picture_read(&self, items: Range<usize>, cx: &mut App) {
        self.settle_wheel(cx);
        let top_grows = items.contains(&self.top(cx).item_ix);
        self.remeasure(items, cx);
        if top_grows && self.is_scrolled_up(cx) {
            self.keep_first(cx);
        }
    }

    /// Whether the list was as wide as it is now when last laid out.
    pub(super) fn keeps_width(&self) -> bool {
        !self.width.get().1
    }

    /// Whether some of item `item` was on screen as last drawn.
    pub(super) fn on_screen(&self, item: usize) -> bool {
        self.drawn.borrow().contains_key(&item)
    }

    /// The last item on screen.
    pub(super) fn last(&self) -> Option<usize> {
        self.drawn.borrow().keys().next_back().copied()
    }

    pub(super) fn to_item(&self, item: usize, cx: &mut App) {
        self.to(
            ListOffset {
                item_ix: item,
                offset_in_item: Pixels::ZERO,
            },
            cx,
        );
    }

    /// Scrolls to `place`; whether there is such an item.
    pub(super) fn to(&self, place: ListOffset, cx: &mut App) -> bool {
        self.put.set(None);
        let found = self
            .scroller
            .update(cx, |scroller, cx| scroller.scroll_to_offset(place, cx));
        self.rests(cx);
        found
    }

    /// The list's items changed as `edit` says.
    pub(super) fn spliced(&self, edit: &Edit) {
        self.heights.borrow_mut().splice(edit);
        self.put.set(self.put.get().and_then(|put| {
            let item = edit.moved(put.item)?;
            Some(Spot { item, ..put })
        }));
        let mut wheel = self.wheel.get();
        if let Some(item_ix) = edit.moved(wheel.from.item_ix) {
            wheel.from.item_ix = item_ix;
        }
        self.wheel.set(wheel);
        let mut drawn = self.drawn.borrow_mut();
        *drawn = std::mem::take(&mut *drawn)
            .into_iter()
            .filter_map(|(item, at)| Some((edit.moved(item)?, at)))
            .collect();
    }

    /// Measures `items` again.
    pub(super) fn remeasure(&self, items: Range<usize>, cx: &mut App) {
        self.heights.borrow_mut().remeasure(items.clone());
        self.scroller
            .update(cx, |scroller, cx| scroller.remeasure_items(items, cx));
    }

    /// The item whose place says where the list is scrolled to.
    pub(super) fn anchor(&self, cx: &App) -> Spot {
        self.put.get().unwrap_or_else(|| {
            let top = self.listed(cx);
            Spot {
                item: top.item_ix,
                down: -top.offset_in_item,
            }
        })
    }

    /// How far below the view's top item `item` starts.
    pub(super) fn down(&self, item: usize, cx: &App) -> Pixels {
        let Spot { item: from, down } = self.anchor(cx);
        let heights = self.heights.borrow();
        down + heights.of_all(from..item) - heights.of_all(item..from)
    }

    /// The item at the view's top, and how far into it that is.
    pub(super) fn top(&self, cx: &App) -> ListOffset {
        self.heights.borrow().top(self.anchor(cx))
    }

    /// Where the scroller says the list is scrolled to.
    fn listed(&self, cx: &App) -> ListOffset {
        self.scroller.read(cx).logical_scroll_top()
    }

    pub(super) fn is_scrolled_up(&self, cx: &App) -> bool {
        self.scroller.read(cx).is_scrolled_up()
    }

    /// Where the scroller shows the items.
    pub(super) fn view(&self) -> Bounds<Pixels> {
        self.view.get()
    }

    pub(super) fn to_end(&self, cx: &mut App) {
        self.put.set(None);
        self.scroller
            .update(cx, MessageScrollerState::scroll_to_end);
        self.rests(cx);
    }

    /// Scrolls so that item `item` starts `down` below the view's top, or
    /// above it if that is negative.
    pub(super) fn put(&self, item: usize, down: Pixels, cx: &mut App) {
        if let Some(before) = item.checked_sub(1).filter(|_| down > Pixels::ZERO) {
            self.to_item(before, cx);
            self.put.set(Some(Spot { item, down }));
        } else {
            // Nothing is above the first item.
            let down = down.min(Pixels::ZERO);
            let spot = Spot { item, down };
            let top = self.heights.borrow().top(spot);
            self.to(top, cx);
            self.put.set(Some(spot));
        }
    }

    /// Scrolls `distance` down, or up if it is negative. The list keeps
    /// within its ends as it lays out.
    pub(super) fn by(&self, distance: Pixels, cx: &mut App) {
        let turned = self.take_turned(cx);
        self.go(distance - turned, cx);
    }

    fn go(&self, distance: Pixels, cx: &mut App) {
        let top = self.view.get().top() + distance;
        let put = self.put.get().map(|put| (put.item, put.down - distance));
        let from = put.or_else(|| {
            let drawn = self.drawn.borrow();
            let at = drawn.iter().rev().find(|(_, at)| at.top() <= top);
            at.or_else(|| drawn.iter().next())
                .map(|(&item, at)| (item, at.top() - top))
        });
        if let Some((item, down)) = from {
            self.put(item, down, cx);
        }
    }

    /// The wheel was turned by `delta` over the transcript.
    fn wheeled(&self, mut delta: Point<Pixels>, phase: TouchPhase) {
        self.axis.borrow_mut().lock_axis(&mut delta, phase);
        let ends = matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled);
        if ends || delta.y.abs() >= delta.x.abs() {
            let mut wheel = self.wheel.get();
            wheel.turned += delta.y;
            self.wheel.set(wheel);
        }
    }

    /// Scrolls as far as the wheel was turned since the list was laid out or
    /// scrolled here. Kit has scrolled it by then, to a height among the
    /// items, where those not laid out yet count as nothing: near the ones
    /// older history just added, or further than it lays out past the view,
    /// that goes past them all.
    pub(super) fn settle_wheel(&self, cx: &mut App) {
        let turned = self.take_turned(cx);
        let put = turned != Pixels::ZERO && self.put.get().is_some();
        if put || turned.abs() > LAID_OUT_PAST {
            self.go(-turned, cx);
        }
    }

    /// How far the wheel was turned since then, unless a step's details took
    /// it.
    fn take_turned(&self, cx: &App) -> Pixels {
        let Wheel { turned, from } = self.wheel.get();
        self.rests(cx);
        if self.listed(cx) == from {
            Pixels::ZERO
        } else {
            turned
        }
    }

    /// The list is where it was put: the wheel scrolls it from there.
    pub(super) fn rests(&self, cx: &App) {
        self.wheel.set(Wheel {
            turned: Pixels::ZERO,
            from: self.listed(cx),
        });
    }

    /// Scrolls as `key` says.
    pub(super) fn key(&self, key: ScrollKey, window: &Window, cx: &mut App) {
        self.by(key.distance(self.view.get().size.height, window), cx);
    }

    /// Scrolls to what is drawn at `at`, if it isn't in view, with
    /// [`CLEAR`] around it.
    pub(super) fn show(&self, at: Bounds<Pixels>, window: &Window, cx: &mut App) {
        let clear = CLEAR.to_pixels(window.rem_size());
        let view = self.view.get();
        // Kit fades the bottom out, but at the end.
        let faded = if self.scroller.read(cx).is_scrolled_up() {
            clear
        } else {
            Pixels::ZERO
        };
        if at.top() < view.top() {
            self.by(at.top() - view.top() - clear, cx);
        } else if at.bottom() > view.bottom() - faded {
            self.by(at.bottom() - view.bottom() + clear, cx);
        }
    }
}

impl Transcript {
    /// Scrolls as `key` says.
    pub(crate) fn scroll(&self, key: ScrollKey, window: &Window, cx: &mut App) {
        self.let_scroll();
        self.scroll.key(key, window, cx);
    }

    /// Scrolls to the top of what is loaded.
    pub(crate) fn scroll_to_top(&self, cx: &mut App) {
        self.scroll.to_item(0, cx);
    }

    /// The transcript's list, about to be drawn anew, called `id`. `build`
    /// builds its items, `on_wheel` is called as the wheel turns over it, and
    /// `near_top` while the user is near the top of what is loaded.
    ///
    /// What lays it out comes in order: [`Self::under`] before the scroller,
    /// and [`Self::ahead`] after it.
    pub(crate) fn render_list(
        &self,
        id: SharedString,
        build: impl Fn(usize, &mut Window, &mut App) -> AnyElement + 'static,
        on_wheel: impl Fn(&mut Window, &mut App) + 'static,
        near_top: impl Fn(&mut Window, &mut App) + Clone + 'static,
        cx: &mut App,
    ) -> impl IntoElement {
        self.scroll.settle_wheel(cx);
        self.scroll.follow_bar(cx);
        self.scroll.redraws();
        self.keys.redraws();

        let items = Rc::clone(&self.items);
        // The space at the list's ends is in its first and last items, so
        // that their heights add up to where the list puts them.
        let build: BuildItem = Rc::new(move |item, window, cx| {
            let last = item + 1 == items.borrow().len();
            div()
                .w_full()
                .when(item == 0, Styled::pt_2)
                .when(last, Styled::pb_2)
                .child(build(item, window, cx))
                .into_any_element()
        });
        let under = self.under(Rc::clone(&build), on_wheel);
        let ahead = self.ahead(Rc::clone(&build), near_top.clone());
        let scroll = self.scroll.clone();
        let items = Rc::clone(&self.items);
        let scroller = MessageScroller::new(id, self.scroller.clone(), move |item, window, cx| {
            if item < items.borrow().lead() {
                near_top(window, cx);
            }
            scroll
                .note(build(item, window, cx), item)
                .into_any_element()
        })
        // Its own bar jumps as rows are laid out ([`super::scrollbar`]).
        .scrollbar(false)
        .with_list_style(StyleRefinement::default().px_4().py_0())
        // Kit pads every row but the last by 32px. The transcript
        // spaces its own rows, so a folded row can take no space.
        .with_row_style(StyleRefinement::default().pb_0())
        .with_bottom_fade(cx.theme().background)
        .with_jump_button_style(design::floating_button(cx))
        .size_full();
        div()
            .relative()
            .size_full()
            .child(under)
            .child(scroller)
            .child(ahead)
            .vertical_scrollbar(&self.scroll)
    }

    /// What goes under the scroller, and before it: it keeps what is read in
    /// place as the scroller is about to be laid out, and hears the wheel,
    /// which Kit keeps from everything around the scroller. `on_wheel` is
    /// called then too.
    fn under(
        &self,
        build: BuildItem,
        on_wheel: impl Fn(&mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let scroll = self.scroll.clone();
        let wheeled = self.scroll.clone();
        canvas(
            move |bounds, window, cx| {
                scroll.lays_out(bounds.size.width, cx);
                scroll.place(&build, window, cx);
                window.insert_hitbox(bounds, HitboxBehavior::Normal)
            },
            move |_, hitbox, window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase.capture() && hitbox.should_handle_scroll(window) {
                        let delta = event.delta.pixel_delta(window.line_height());
                        wheeled.wheeled(delta, event.touch_phase);
                        on_wheel(window, cx);
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }
}
