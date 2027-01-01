//! Scrolling the transcript by a distance, as the keyboard and the
//! scrollbar do. Kit's scroller goes only to a place in an item, so
//! [`Scroll`] notes how tall the items are, and finds the place that far
//! away.

use std::{
    cell::{Cell, Ref, RefCell},
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    rc::Rc,
};

use gpui_kit::base::OngoingScrollExt as _;
use gpui_kit::component::{
    message_scroller::{MessageScroller, MessageScrollerState},
    scroll::ScrollableElement as _,
    text::TextViewState,
    ActiveTheme as _, ElementExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, point, px, size, AnyElement, App, AvailableSpace, Bounds, ContentMask, Div,
    Entity, HitboxBehavior, IntoElement, ListOffset, OngoingScroll, ParentElement as _, Pixels,
    Point, Rems, ScrollEvent, SharedString, Size, StyleRefinement, Styled, TouchPhase, WeakEntity,
    Window,
};

use super::{ahead::BuildItem, find::CLEAR, heights::Heights, scrollbar::Bar, Transcript};
use crate::design::CONTENT_WIDTH;
use crate::fold::Folding;
use crate::motion::{Arrival, Departure};
use crate::parts::{Edit, Items};
use crate::scroll_keys::ScrollKey;
use crate::session_view::held_rows::Holder;
use crate::window_fit::Room;

/// How far past the view Kit's scroller lays items out (its
/// `LIST_OVERDRAW`).
#[expect(clippy::disallowed_methods, reason = "Kit sets it in pixels")]
const LAID_OUT_PAST: Pixels = px(400.);

/// How far the wheel was turned, up if positive, since the list rested at
/// `from`.
#[derive(Clone, Copy, Default)]
struct Wheel {
    from: ListOffset,
    turned: Pixels,
    /// The furthest that was, either way.
    furthest: Pixels,
    /// The last turn, and where the list was before it. What was scrolled is
    /// told only later: the list, or a step's details, which leave the list
    /// where it was.
    last: (Pixels, ListOffset),
}

impl Wheel {
    fn at(from: ListOffset) -> Self {
        Self {
            from,
            last: (Pixels::ZERO, from),
            ..Self::default()
        }
    }

    /// Counts the last turn if it scrolled the list, now at `listed`. One
    /// after another that did counts too: Kit may be at the end of what it
    /// measured.
    fn count_last(&mut self, listed: ListOffset) {
        let (turned, was) = self.last;
        if listed != was || self.turned != Pixels::ZERO {
            self.turned += turned;
            self.furthest = self.furthest.max(self.turned.abs());
        }
        self.last = (Pixels::ZERO, listed);
    }
}

/// What a turn of the wheel over the transcript does.
#[derive(Clone, Copy)]
pub(crate) enum WheelTurn {
    /// The scroller is about to take it.
    Begins,
    /// It scrolled the transcript, which the next frame draws. One at the
    /// end doesn't, nor what still glides there.
    Scrolled,
}

/// Where an item goes: how far below the view's top it starts, or above it
/// if that is negative.
#[derive(Clone, Copy)]
pub(super) struct Spot {
    pub(super) item: usize,
    pub(super) down: Pixels,
}

/// Until when the view stays where it is, as the reader opened or shut
/// something in it. The later wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Hold {
    /// All of it is there. At its end, the transcript then follows it again.
    Settled,
    /// The reader goes elsewhere.
    Left,
}

/// What the user reads, which stays as texts are parsed late.
#[derive(Clone, Copy)]
enum Reading {
    /// The item read as older history last landed, until the user goes
    /// elsewhere.
    Item(usize),
    /// Where the list is scrolled while some of its texts are still empty,
    /// until all are parsed or the user scrolls. With them empty the list may
    /// be too short to scroll there, and then follows its end.
    Place(ListOffset),
}

/// What decides where the list's texts wrap, and so how tall its items are.
#[derive(PartialEq)]
struct Wrap {
    width: Pixels,
    rem: Pixels,
    fonts: [SharedString; 2],
    room: Room,
}

impl From<ListOffset> for Spot {
    fn from(top: ListOffset) -> Self {
        Self {
            item: top.item_ix,
            down: -top.offset_in_item,
        }
    }
}

/// The list's padding of its rows, for one laid out outside it too: its text
/// must wrap the same.
pub(crate) fn pad_row<E: Styled>(row: E) -> E {
    row.px_4()
}

/// Only the rows already present move when a bubble has its own path.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Rows {
    Previous,
    Together,
}

struct Shift {
    at: Arrival,
    move_rows: Rows,
    carry: Rc<Cell<Option<Pixels>>>,
    rows: BTreeMap<usize, Bounds<Pixels>>,
}

/// The transcript's scroller, and where it last drew its items.
#[derive(Clone)]
pub(super) struct Scroll {
    scroller: Entity<MessageScrollerState>,
    shift: Rc<RefCell<Option<Shift>>>,
    /// Arrivals through this batch filled the viewport and were shown at rest.
    settled: Rc<Cell<Option<Arrival>>>,
    /// The items on screen.
    drawn: Rc<RefCell<BTreeMap<usize, Bounds<Pixels>>>>,
    /// Where the scroller shows them.
    view: Rc<Cell<Bounds<Pixels>>>,
    /// Where an item was put since the list was laid out. The list can't
    /// start above an item by a distance: until [`Self::place`] measures those
    /// before it, it is at the one before.
    put: Rc<Cell<Option<Spot>>>,
    /// What stays where it is as texts are parsed.
    reading: Rc<Cell<Option<Reading>>>,
    /// Whether the user scrolled since the list was laid out.
    scrolled: Rc<Cell<bool>>,
    /// Until when the view stays where it is, if it does.
    held: Rc<Cell<Option<Hold>>>,
    /// Whether items came, went or may be another height since the list was
    /// last laid out, as while one folds or waits for its output.
    pub(super) changed: Rc<Cell<bool>>,
    /// How tall the list was last laid out.
    height: Rc<Cell<Pixels>>,
    /// The texts being parsed in the background, empty until then.
    empty: Rc<RefCell<Vec<WeakEntity<TextViewState>>>>,
    wheel: Rc<Cell<Wheel>>,
    /// The axis of the gesture that turns it, told as Kit tells it.
    axis: Rc<RefCell<OngoingScroll>>,
    /// What its texts wrapped by as last laid out.
    wrap: Rc<RefCell<Option<Wrap>>>,
    /// Whether this frame lays out more than others do: all of it, at another
    /// width, or a page of older history.
    busy: Rc<Cell<bool>>,
    /// How tall the items are, for those above the view too.
    pub(super) heights: Rc<RefCell<Heights>>,
    /// What its scrollbar asked for.
    pub(super) bar: Rc<Cell<Bar>>,
    /// Whether it was scrolled up as it was about to be drawn.
    up: Rc<Cell<bool>>,
    /// How far down it was scrolled as last drawn, for its scrollbar.
    pub(super) at: Rc<Cell<Pixels>>,
    /// The item to be drawn out of view, for what is in it to note where.
    find: Rc<Cell<Option<usize>>>,
}

impl Scroll {
    pub(super) fn new(scroller: Entity<MessageScrollerState>) -> Self {
        Self {
            scroller,
            shift: Rc::default(),
            settled: Rc::default(),
            drawn: Rc::default(),
            view: Rc::default(),
            put: Rc::default(),
            reading: Rc::default(),
            scrolled: Rc::default(),
            held: Rc::default(),
            changed: Rc::default(),
            height: Rc::default(),
            empty: Rc::default(),
            wheel: Rc::default(),
            axis: Rc::default(),
            wrap: Rc::default(),
            busy: Rc::default(),
            heights: Rc::default(),
            bar: Rc::default(),
            up: Rc::default(),
            at: Rc::default(),
            find: Rc::default(),
        }
    }

    /// The list is mutably borrowed while its items render. Read the
    /// position recorded just before layout, not the list itself.
    pub(super) fn animates(&self, at: Arrival) -> bool {
        !self.up.get() && self.settled.get().is_none_or(|through| at > through)
    }

    pub(super) fn shift(&self, sent: Departure, cx: &App) {
        let rows = if sent.origin.is_some() {
            Rows::Previous
        } else {
            Rows::Together
        };
        self.shift_rows(sent.at, rows, cx);
    }

    pub(super) fn shift_rows(&self, at: Arrival, move_rows: Rows, cx: &App) {
        let mut shift = self.shift.borrow_mut();
        if !self.follows(cx)
            || self.settled.get().is_some_and(|through| at <= through)
            || at.sample(cx).is_none()
            || shift.as_ref().is_some_and(|last| last.at == at)
        {
            return;
        }
        // A second change starts at the positions still on screen.
        let mut rows = self.drawn().clone();
        if let Some(last) = shift.as_ref() {
            if let Some(progress) = last.at.sample(cx) {
                for (item, row) in &mut rows {
                    if let Some(from) = last.rows.get(item) {
                        row.origin.y = progress.position(from.top(), row.top());
                    } else if last.move_rows == Rows::Together {
                        row.origin.y += last.carry.get().unwrap_or_default();
                    }
                }
            }
        }
        *shift = Some(Shift {
            at,
            rows,
            move_rows,
            carry: Rc::default(),
        });
    }

    pub(super) fn stop_shift(&self) {
        self.shift.borrow_mut().take();
    }

    /// The items are about to be drawn anew.
    pub(super) fn redraws(&self, cx: &App) {
        if !self.follows(cx)
            || self
                .shift
                .borrow()
                .as_ref()
                .is_some_and(|shift| shift.at.sample(cx).is_none())
        {
            self.stop_shift();
        }
        self.up.set(self.is_scrolled_up(cx));
    }

    fn moving_rows(&self, build: BuildItem) -> BuildItem {
        if self.shift.borrow().is_none() {
            return build;
        }
        let shift = Rc::clone(&self.shift);
        Rc::new(move |item, window, cx| {
            let row = build(item, window, cx);
            let shift = shift.borrow();
            let Some(shift) = shift.as_ref() else {
                return row;
            };
            let top = shift.rows.get(&item).map(Bounds::top);
            if top.is_none() && (shift.move_rows == Rows::Previous || shift.rows.is_empty()) {
                return row;
            }
            let Some(progress) = shift.at.sample(cx) else {
                return row;
            };
            let moving = progress.row(row, top, Rc::clone(&shift.carry));
            // Leave space before showing a new heading above a moving card.
            if top.is_none() && shift.rows.range(item..).next().is_some() {
                div()
                    .w_full()
                    .overflow_hidden()
                    .opacity(progress.placeholder())
                    .child(moving)
                    .into_any_element()
            } else {
                moving
            }
        })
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

    /// The list is about to be laid out `size` large. At another width, in
    /// other fonts or in another room, its texts wrap elsewhere: the first
    /// item that starts in view keeps its place, or in one taller than the
    /// view, about the same text stays.
    fn lays_out(&self, size: Size<Pixels>, window: &Window, cx: &mut App) {
        let theme = cx.theme();
        let wrap = Wrap {
            width: size.width,
            rem: window.rem_size(),
            fonts: [&theme.font_family, &theme.mono_font_family].map(SharedString::clone),
            room: Room::of(window),
        };
        let rewraps = self.wrap.borrow().as_ref() != Some(&wrap);
        let resized = self.height.replace(size.height) != size.height;
        if self.changed.take() || resized || rewraps {
            self.keep_held(cx);
        }
        let moving = self.shift.borrow().as_ref().map(|s| s.move_rows);
        if let (Some(rows), Some(at)) = (moving.filter(|_| rewraps || resized), Arrival::now(cx)) {
            self.shift_rows(at, rows, cx);
        }
        if let Some(shift) = &*self.shift.borrow() {
            shift.carry.set(None);
            window.request_animation_frame();
        }
        self.drawn.borrow_mut().clear();
        if !rewraps || self.wrap.replace(Some(wrap)).is_none() {
            return;
        }
        self.busy.set(true);
        let all = 0..self.heights.borrow().len();
        if self.is_read(cx) && self.keep_first(cx) {
            self.remeasure(all, cx);
        } else {
            self.heights.borrow_mut().remeasure(all);
            // This keeps how far through its item the view starts.
            self.scroller.update(cx, MessageScrollerState::remeasure);
        }
    }

    /// When none of the previous rows will still be visible, moving the
    /// batch from below would leave the entire viewport blank. Measure
    /// from the end, stopping as soon as one screen is accounted for.
    fn check_batch(&self, build: &BuildItem, window: &mut Window, cx: &mut App) {
        let Some((at, first)) = self.shift.borrow().as_ref().map(|shift| {
            (
                shift.at,
                shift.rows.last_key_value().map_or(0, |(&last, _)| last + 1),
            )
        }) else {
            return;
        };
        let end = self.heights.borrow().len();
        let mut room = self.height.get();
        for item in (first..end).rev() {
            let known = self.heights.borrow().of(item);
            room -= known.unwrap_or_else(|| self.lay_out(item, build, window, cx));
            if room <= Pixels::ZERO {
                self.settled.set(Some(at));
                self.stop_shift();
                return;
            }
        }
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
        self.list_at(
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
        let width = self.wrap.borrow().as_ref().map(|wrap| wrap.width);
        let width = AvailableSpace::Definite(width.unwrap_or_default());
        let space = size(width, AvailableSpace::MinContent);
        let height = div()
            .w_full()
            .map(pad_row)
            .child(build(item, window, cx))
            .into_any_element()
            .layout_as_root(space, window, cx)
            .height;
        self.heights.borrow_mut().note(item, height);
        height
    }

    /// Draws `item` out of view in the next frame, if the list doesn't draw
    /// it, so that what is in it notes where it is.
    pub(super) fn find(&self, item: usize) {
        self.find.set(Some(item));
    }

    /// Draws the item asked for with [`Self::find`], after the list.
    pub(super) fn draw_found(&self, build: &BuildItem, window: &mut Window, cx: &mut App) {
        let Some(item) = self.find.take().filter(|&item| !self.on_screen(item)) else {
            return;
        };
        let width = self.wrap.borrow().as_ref().map(|wrap| wrap.width);
        let width = AvailableSpace::Definite(width.unwrap_or_default());
        let mut drawn = div()
            .w_full()
            .map(pad_row)
            .child(build(item, window, cx))
            .into_any_element();
        let height = drawn
            .layout_as_root(size(width, AvailableSpace::MinContent), window, cx)
            .height;
        let view = self.view();
        let above = point(view.left(), view.top() - height - LAID_OUT_PAST);
        let nothing = Some(ContentMask {
            bounds: Bounds::default(),
        });
        window.with_content_mask(nothing, |window| drawn.prepaint_at(above, window, cx));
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
        if top_grows && self.is_read(cx) {
            self.keep_first(cx);
        }
    }

    /// `text`, an item's, is empty until it is parsed in the background:
    /// [`Self::filled`] then.
    pub(super) fn parses(&self, text: &Entity<TextViewState>) {
        self.empty.borrow_mut().push(text.downgrade());
    }

    fn has_empty(&self, cx: &App) -> bool {
        let mut empty = self.empty.borrow_mut();
        empty.retain(|text| {
            text.upgrade()
                .is_some_and(|text| text.read(cx).is_parsing())
        });
        !empty.is_empty()
    }

    /// With texts still empty, notes where the list is scrolled to for when
    /// they are parsed. The place noted before stays while the list can't go
    /// there: it follows its end, or stops at the end of the item, too short
    /// yet.
    fn hold_place(&self, cx: &App) {
        if matches!(self.reading.get(), Some(Reading::Item(_))) {
            return;
        }
        if !self.has_empty(cx) {
            self.reading.set(None);
        } else if !self.scroller.read(cx).is_following_tail() {
            let listed = self.listed(cx);
            let stops_short = matches!(
                self.reading.get(),
                Some(Reading::Place(place)) if place.item_ix == listed.item_ix
                    && self.heights.borrow().of(place.item_ix)
                        .is_some_and(|height| place.offset_in_item > height)
            );
            if !stops_short {
                self.reading.set(Some(Reading::Place(listed)));
            }
        }
    }

    /// The items from some on are about to be built anew: their texts are
    /// parsed late from here on, not those of a page of older history.
    pub(super) fn rebuilds(&self) {
        if matches!(self.reading.get(), Some(Reading::Item(_))) {
            self.reading.set(None);
        }
    }

    /// The list scrolls from the place that was held.
    fn leaves_place(&self) {
        self.scrolled.set(true);
        if matches!(self.reading.get(), Some(Reading::Place(_))) {
            self.reading.set(None);
        }
    }

    /// `item` was empty until its text was parsed: what is read stays.
    pub(super) fn filled(&self, item: usize, cx: &mut App) {
        self.settle_wheel(cx);
        // An item on its way to its place goes there.
        let reading = self.reading.get().filter(|_| self.put.get().is_none());
        match reading {
            None => self.remeasure(item..item + 1, cx),
            Some(Reading::Place(place)) => {
                self.remeasure(item..item + 1, cx);
                self.list_at(place, cx);
            }
            Some(Reading::Item(kept)) => {
                let down = self.down(kept, cx);
                let in_view = down >= Pixels::ZERO && down < self.view().size.height;
                let pushed = item < kept && in_view && self.is_read(cx);
                self.remeasure(item..item + 1, cx);
                if pushed {
                    self.put(kept, down, cx);
                }
            }
        }
    }

    /// Puts `item`, which is read as a page of older history lands, `down`
    /// below the view's top.
    pub(super) fn keep(&self, item: usize, down: Pixels, cx: &mut App) {
        match self.reading.get() {
            // Into a text still empty, which `down` is past the end of.
            Some(Reading::Place(place)) if place.item_ix == item => {
                self.list_at(place, cx);
                return;
            }
            _ => self.put(item, down, cx),
        }
        self.reading.set(Some(Reading::Item(item)));
    }

    /// A page of older history is about to go before the items.
    pub(super) fn page_lands(&self, cx: &mut App) {
        self.settle_wheel(cx);
        self.busy.set(true);
    }

    /// The list was laid out.
    pub(super) fn laid_out(&self, cx: &mut App) {
        self.scrolled.set(false);
        // The list scrolls to a match found by itself.
        self.hold_place(cx);
        self.at.set(self.scrolled(cx));
        self.rests(cx);
        // The list may find only as it is laid out that it is at its end, and
        // tells no one.
        if self.is_scrolled_up(cx) != self.up.get() {
            let scroller = self.scroller.clone();
            cx.defer(move |cx| scroller.update(cx, |_, cx| cx.notify()));
        }
    }

    /// Whether this frame lays out more than others do. Asked once a frame.
    pub(super) fn is_busy(&self) -> bool {
        self.busy.take()
    }

    /// Whether some of item `item` was on screen as last drawn.
    pub(super) fn on_screen(&self, item: usize) -> bool {
        self.drawn.borrow().contains_key(&item)
    }

    /// The items on screen as last drawn, and where.
    pub(super) fn drawn(&self) -> Ref<'_, BTreeMap<usize, Bounds<Pixels>>> {
        self.drawn.borrow()
    }

    /// How far below the view's top item `item` was last drawn, if it was on
    /// screen.
    pub(super) fn drawn_at(&self, item: usize) -> Option<Pixels> {
        let at = self.drawn.borrow().get(&item)?.top();
        Some(at - self.view.get().top())
    }

    /// Whether the list scrolls by itself to stay at its end.
    pub(super) fn follows(&self, cx: &App) -> bool {
        self.scroller.read(cx).is_following_tail()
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

    /// Scrolls to `place`, for the user to read what is there; whether there
    /// is such an item.
    pub(super) fn to(&self, place: ListOffset, cx: &mut App) -> bool {
        self.held.set(None);
        self.reading.set(None);
        self.scrolled.set(false);
        self.list_at(place, cx)
    }

    fn list_at(&self, place: ListOffset, cx: &mut App) -> bool {
        self.put.set(None);
        let found = self
            .scroller
            .update(cx, |scroller, cx| scroller.scroll_to_offset(place, cx));
        self.rests(cx);
        found
    }

    /// The list's items changed as `edit` says.
    pub(super) fn spliced(&self, edit: &Edit) {
        self.changed.set(true);
        self.heights.borrow_mut().splice(edit);
        self.reading.set(self.reading.get().and_then(|reading| {
            match reading {
                Reading::Item(item) => edit.moved(item).map(Reading::Item),
                Reading::Place(at) => edit
                    .moved(at.item_ix)
                    .map(|item_ix| Reading::Place(ListOffset { item_ix, ..at })),
            }
        }));
        self.put.set(self.put.get().and_then(|put| {
            let item = edit.moved(put.item)?;
            Some(Spot { item, ..put })
        }));
        // The list goes to the start of the edit from an item that went.
        let moved = |at: ListOffset| {
            edit.moved(at.item_ix).map_or(
                ListOffset {
                    item_ix: edit.old.start,
                    offset_in_item: Pixels::ZERO,
                },
                |item_ix| ListOffset { item_ix, ..at },
            )
        };
        let Wheel { from, last, .. } = self.wheel.get();
        self.wheel.set(Wheel {
            from: moved(from),
            last: (last.0, moved(last.1)),
            ..self.wheel.get()
        });
        let remap = |rows: &mut BTreeMap<usize, Bounds<Pixels>>| {
            *rows = std::mem::take(rows)
                .into_iter()
                .filter_map(|(item, at)| Some((edit.moved(item)?, at)))
                .collect();
        };
        remap(&mut self.drawn.borrow_mut());
        if let Some(shift) = self.shift.borrow_mut().as_mut() {
            remap(&mut shift.rows);
        }
    }

    /// The reader opens or shuts something: its line stays where it is,
    /// whatever grows below it, for as long as `until` says.
    fn hold(&self, until: Hold, cx: &mut App) {
        self.settle_wheel(cx);
        let held = self.held.get();
        if self.follows(cx) {
            self.to(self.top(cx), cx);
        }
        self.held.set(held.max(Some(until)));
    }

    /// [`Self::hold`], for a step or a card of the transcript's own.
    pub(super) fn hold_until_settled(&self, cx: &mut App) {
        self.hold(Hold::Settled, cx);
    }

    /// The list was laid out with all there is to show. If nothing in it
    /// folds or is still empty, what the reader opened is all there.
    pub(super) fn settles(&self, cx: &App) {
        if self.held.get() == Some(Hold::Settled) && !self.changed.get() && !self.has_empty(cx) {
            self.held.set(None);
        }
    }

    /// `fold`, in one of the items, whose height changes while it moves.
    pub(super) fn folds(&self, fold: Folding) -> Folding {
        fold.tells(Rc::clone(&self.changed))
    }

    /// Items grew, shrank, came or went, or the view is another size, right
    /// before the list is laid out. One held where it is follows its end again
    /// by itself once that is in view, as it is while a long text just opened
    /// is still empty. It would then move the section's title. Any earlier,
    /// the list is drawn as scrolled up for a frame.
    fn keep_held(&self, cx: &mut App) {
        if self.held.get().is_some() && self.follows(cx) {
            // An item on its way to its place still goes there.
            let at = self.listed(cx);
            self.scroller
                .update(cx, |scroller, cx| scroller.scroll_to_offset(at, cx));
        }
    }

    /// Measures `items` again.
    pub(super) fn remeasure(&self, items: Range<usize>, cx: &mut App) {
        self.changed.set(true);
        self.heights.borrow_mut().remeasure(items.clone());
        self.scroller
            .update(cx, |scroller, cx| scroller.remeasure_items(items, cx));
    }

    /// The item whose place says where the list is scrolled to.
    pub(super) fn anchor(&self, cx: &App) -> Spot {
        self.put.get().unwrap_or_else(|| self.listed(cx).into())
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

    /// [`Self::listed`], unless the list is at its end, which the scroller
    /// tells in two ways.
    fn listed_above_end(&self, cx: &App) -> Option<ListOffset> {
        self.is_scrolled_up(cx).then(|| self.listed(cx))
    }

    pub(super) fn is_scrolled_up(&self, cx: &App) -> bool {
        self.scroller.read(cx).is_scrolled_up()
    }

    /// Whether the list is scrolled up, or may be once it is laid out: held at
    /// its end as items changed. While it isn't on screen, it isn't laid out.
    pub(super) fn is_leaving_end(&self, cx: &App) -> bool {
        self.is_scrolled_up(cx) || self.held.get().is_some() && self.changed.get()
    }

    /// Whether the reader reads what is in view: scrolled up, or in a section
    /// they opened, also with the transcript's end in view.
    pub(super) fn is_read(&self, cx: &App) -> bool {
        self.held.get().is_some() || self.is_scrolled_up(cx)
    }

    /// Where the scroller shows the items.
    pub(super) fn view(&self) -> Bounds<Pixels> {
        self.view.get()
    }

    pub(super) fn to_end(&self, cx: &mut App) {
        self.held.set(None);
        self.reading.set(None);
        self.put.set(None);
        self.scroller
            .update(cx, MessageScrollerState::scroll_to_end);
        self.rests(cx);
    }

    /// Scrolls so that item `item` starts `down` below the view's top, or
    /// above it if that is negative.
    pub(super) fn put(&self, item: usize, down: Pixels, cx: &mut App) {
        self.leaves_place();
        if let Some(before) = item.checked_sub(1).filter(|_| down > Pixels::ZERO) {
            let before = ListOffset {
                item_ix: before,
                offset_in_item: Pixels::ZERO,
            };
            self.list_at(before, cx);
            self.put.set(Some(Spot { item, down }));
        } else {
            // Nothing is above the first item.
            let down = down.min(Pixels::ZERO);
            let spot = Spot { item, down };
            let top = self.heights.borrow().top(spot);
            self.list_at(top, cx);
            self.put.set(Some(spot));
        }
    }

    /// Scrolls `distance` down, or up if it is negative. The list keeps
    /// within its ends as it lays out.
    pub(super) fn by(&self, distance: Pixels, cx: &mut App) {
        // Nothing was laid out yet to scroll from.
        if self.view().size.height == Pixels::ZERO {
            return;
        }
        self.held.set(None);
        let rest = self.rest();
        let turned = self.take_turned(cx).turned;
        self.put(rest.item, rest.down - distance + turned, cx);
    }

    /// Where the list was before the wheel was turned.
    fn rest(&self) -> Spot {
        let put = self.put.get();
        put.unwrap_or_else(|| self.wheel.get().from.into())
    }

    /// The wheel was turned by `delta` over the transcript.
    fn wheeled(&self, mut delta: Point<Pixels>, phase: TouchPhase, cx: &App) {
        self.axis.borrow_mut().lock_axis(&mut delta, phase);
        let ends = matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled);
        if ends || delta.y.abs() >= delta.x.abs() {
            if delta.y != Pixels::ZERO {
                self.held.set(None);
                self.leaves_place();
            }
            let mut wheel = self.wheel.get();
            wheel.count_last(self.listed(cx));
            wheel.last.0 = delta.y;
            self.wheel.set(wheel);
        }
    }

    /// Scrolls as far as the wheel was turned since the list was laid out or
    /// scrolled here. Kit has scrolled it by then, to a height among the
    /// items, where those not laid out yet count as nothing: near the ones
    /// older history just added, or further than it lays out past the view,
    /// that goes past them all.
    pub(super) fn settle_wheel(&self, cx: &mut App) {
        let (rest, put) = (self.rest(), self.put.get().is_some());
        let Wheel {
            turned, furthest, ..
        } = self.take_turned(cx);
        if furthest > LAID_OUT_PAST || put && furthest > Pixels::ZERO {
            self.put(rest.item, rest.down + turned, cx);
        }
    }

    /// How the wheel was turned since then: the list rests where it is.
    fn take_turned(&self, cx: &App) -> Wheel {
        let mut wheel = self.wheel.get();
        wheel.count_last(self.listed(cx));
        self.rests(cx);
        wheel
    }

    /// The list is where it was put: the wheel scrolls it from there.
    pub(super) fn rests(&self, cx: &App) {
        self.wheel.set(Wheel::at(self.listed(cx)));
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

    /// Whether [`Self::show`] leaves the list where it is for what is drawn at
    /// `at`, wherever that is. For as the list is drawn, when it can't be
    /// asked.
    pub(super) fn is_clear(&self, at: Bounds<Pixels>, window: &Window) -> bool {
        let clear = CLEAR.to_pixels(window.rem_size());
        let view = self.view.get();
        at.top() >= view.top() && at.bottom() <= view.bottom() - clear
    }
}

/// The room kept at the transcript's end for the live line
/// ([`crate::live`]), whether a turn runs or not, so nothing moves as one
/// starts or ends.
pub(super) const FOOT: Rems = Rems(2.25);

/// Where that room is.
#[derive(Clone)]
pub(crate) struct Foot {
    pinned: bool,
    scroll: Scroll,
    items: Rc<RefCell<Items>>,
}

impl Foot {
    /// Where it was last drawn, if its item was on screen.
    pub(crate) fn at(&self, window: &Window) -> Option<Bounds<Pixels>> {
        if self.pinned {
            let view = self.scroll.view();
            let rem = window.rem_size();
            let wide = (view.size.width - rem * 2.).min(CONTENT_WIDTH.to_pixels(rem));
            let left = view.left() + (view.size.width - wide) / 2.;
            return Some(Bounds::new(
                point(left, view.bottom()),
                size(wide, FOOT.to_pixels(rem)),
            ));
        }
        let (last, waits) = {
            let items = self.items.borrow();
            (items.len().checked_sub(1)?, items.has_waiting())
        };
        let row = *self.scroll.drawn().get(&last)?;
        let rem = window.rem_size();
        let wide = row.size.width.min(CONTENT_WIDTH.to_pixels(rem));
        let high = FOOT.to_pixels(rem);
        let left = row.left() + (row.size.width - wide) / 2.;
        // Messages not read yet come after what the agent does now.
        let top = if waits {
            row.top()
        } else {
            row.bottom() - high
        };
        Some(Bounds::new(point(left, top), size(wide, high)))
    }

    pub(crate) fn mask(&self, window: &Window) -> Bounds<Pixels> {
        let mut view = self.view();
        if self.pinned {
            view.size.height += FOOT.to_pixels(window.rem_size());
        }
        view
    }

    /// The content's column, as tall as the view.
    pub(crate) fn column(&self, window: &Window) -> Bounds<Pixels> {
        let (view, rem) = (self.view(), window.rem_size());
        let gutters = Rems(2.).to_pixels(rem);
        let wide = (view.size.width - gutters).min(CONTENT_WIDTH.to_pixels(rem));
        let left = view.left() + (view.size.width - wide) / 2.;
        Bounds::new(
            point(left, view.top()),
            size(wide.max(Pixels::ZERO), view.size.height),
        )
    }

    /// Where the transcript shows.
    pub(crate) fn view(&self) -> Bounds<Pixels> {
        self.scroll.view()
    }
}

impl Transcript {
    pub(crate) fn foot(&self) -> Foot {
        Foot {
            pinned: self.chat.is_some(),
            scroll: self.scroll.clone(),
            items: Rc::clone(&self.items),
        }
    }

    /// An updated card moves under the latest tool call. It is still the
    /// same visible row, even though it now has a different list index.
    pub(super) fn carry_card(&self, item: usize, surface: &str, entries: &[rho_ui_core::Entry]) {
        let mut shift = self.scroll.shift.borrow_mut();
        let Some(shift) = shift.as_mut() else { return };
        if !shift.rows.contains_key(&item) {
            let items = self.items.borrow();
            let old = shift.rows.iter().rev().find_map(|(&i, bounds)| {
                let shown = self.surface_row(items.locate(i)?.row, entries)?;
                (shown.surface() == surface && bounds.size.height > Pixels::ZERO).then_some(*bounds)
            });
            if let Some(old) = old {
                shift.rows.insert(item, old);
            }
        }
    }

    /// Kit drops an item as soon as its final position leaves the list.
    /// Keep drawing it until the last of it has moved past the upper edge.
    pub(crate) fn leaving_above(&self, first: usize) -> BTreeSet<usize> {
        let shift = self.scroll.shift.borrow();
        let Some(shift) = shift.as_ref() else {
            return BTreeSet::new();
        };
        shift.rows.range(..first).map(|(&item, _)| item).collect()
    }

    /// Whether the view can lose `height` at its bottom, or gain any there,
    /// and nothing in it moves: all that is loaded fits in the rest. `None`
    /// if that takes laying out what is new first, which the next frame does.
    pub(crate) fn has_room(&self, height: Pixels, cx: &App) -> Option<bool> {
        let heights = self.scroll.heights.borrow();
        if self.scroll.is_scrolled_up(cx)
            || heights.total() + height > self.scroll.view().size.height
        {
            return Some(false);
        }
        heights.all_known().then_some(true)
    }

    /// Goes to the end and follows it, as the button that jumps there and a
    /// message the person sends do.
    pub(crate) fn jump_to_end(&self, cx: &mut App) {
        self.let_scroll();
        self.scroll.to_end(cx);
    }

    /// A surface's section is about to open or shut: its title stays under
    /// the pointer, whatever grows below it, until the reader scrolls.
    pub(crate) fn hold_still(&self, cx: &mut App) {
        self.let_scroll();
        self.scroll.hold(Hold::Left, cx);
    }

    /// The reader is on to something else, such as an answer they give: no
    /// jump goes on, and nothing they opened is held.
    pub(crate) fn moves_on(&self) {
        self.call_off_jump();
        self.videos.stay();
        self.let_go();
    }

    /// The reader is done with what they opened: at its end, the transcript
    /// follows it again.
    pub(super) fn let_go(&self) {
        self.scroll.held.set(None);
    }

    /// Scrolls as `key` says.
    pub(crate) fn scroll(&self, key: ScrollKey, window: &Window, cx: &mut App) {
        self.let_scroll();
        self.scroll.key(key, window, cx);
    }

    /// Scrolls to the top of what is loaded.
    pub(crate) fn scroll_to_top(&self, cx: &mut App) {
        self.let_scroll();
        self.scroll.to_item(0, cx);
    }

    /// The transcript's list, about to be drawn anew, called `id`. `build`
    /// builds its items, and `holder` keeps those a selection ends in.
    /// `on_wheel` is told of the wheel's turns over it, and `near_top` while
    /// the user is near the top of what is loaded.
    ///
    /// What lays it out comes in order: [`Self::under`] before the scroller,
    /// and [`Self::ahead`] after it.
    pub(crate) fn render_list(
        &self,
        id: SharedString,
        build: impl Fn(usize, &mut Window, &mut App) -> AnyElement + 'static,
        holder: Holder,
        on_wheel: impl Fn(WheelTurn, &mut Window, &mut App) + 'static,
        near_top: impl Fn(&mut Window, &mut App) + Clone + 'static,
        cx: &mut App,
    ) -> impl IntoElement {
        self.scroll.settle_wheel(cx);
        self.scroll.follow_bar(cx);
        self.scroll.redraws(cx);
        self.keys.redraws();

        let items = Rc::clone(&self.items);
        // In a bot chat the same space belongs to the viewport, not a message.
        let pinned = self.chat.is_some();
        // The space at the list's ends is in its first and last items, so
        // that their heights add up to where the list puts them.
        let build: BuildItem = Rc::new(move |item, window, cx| {
            let (last, waits) = {
                let items = items.borrow();
                (item + 1 == items.len(), items.has_waiting())
            };
            div()
                .w_full()
                .when(item == 0, Styled::pt_2)
                .when(last && !pinned, |this| {
                    if waits {
                        this.pt(FOOT).pb_4()
                    } else {
                        this.pb(FOOT)
                    }
                })
                .child(build(item, window, cx))
                .into_any_element()
        });
        let under = self.under(Rc::clone(&build), on_wheel);
        let ahead = self.ahead(Rc::clone(&build), near_top.clone());
        let scroll = self.scroll.clone();
        let items = Rc::clone(&self.items);
        let build = self.scroll.moving_rows(build);
        let (noting, held) = (holder.clone(), Rc::clone(&build));
        let scroller = MessageScroller::new(id, self.scroller.clone(), move |item, window, cx| {
            if item < items.borrow().lead() {
                near_top(window, cx);
            }
            let row = scroll.note(build(item, window, cx), item);
            noting.note(row, item).into_any_element()
        })
        // Its own bar jumps as rows are laid out ([`super::scrollbar`]).
        .scrollbar(false)
        .with_list_style(pad_row(StyleRefinement::default()).py_0())
        // Kit pads every row but the last by 32px. The transcript
        // spaces its own rows, so a folded row can take no space.
        .with_row_style(StyleRefinement::default().pb_0())
        .with_bottom_fade(cx.theme().background)
        // [`crate::live::Live`] draws it, over the view.
        .jump_button(false)
        .size_full();
        let list = div()
            .relative()
            .size_full()
            .child(under)
            .child(holder.hold(held, scroller))
            .child(ahead)
            .vertical_scrollbar(&self.scroll);
        if pinned {
            div().size_full().pb(FOOT).child(list).into_any_element()
        } else {
            list.into_any_element()
        }
    }

    /// What goes under the scroller, and before it: it keeps what is read in
    /// place as the scroller is about to be laid out, and hears the wheel,
    /// which Kit keeps from everything around the scroller, for `on_wheel`.
    fn under(
        &self,
        build: BuildItem,
        on_wheel: impl Fn(WheelTurn, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let scroll = self.scroll.clone();
        let wheeled = self.scroll.clone();
        let on_wheel = Rc::new(on_wheel);
        canvas(
            move |bounds, window, cx| {
                // At another width the list is put where it was.
                let scrolled = scroll.scrolled.get();
                let changed = scroll.changed.get();
                scroll.lays_out(bounds.size, window, cx);
                if changed {
                    scroll.check_batch(&build, window, cx);
                }
                scroll.place(&build, window, cx);
                // The user may scroll to the end, to follow it.
                if !scrolled {
                    scroll.hold_place(cx);
                }
                window.insert_hitbox(bounds, HitboxBehavior::Normal)
            },
            move |_, hitbox, window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase.capture() && hitbox.should_handle_scroll(window) {
                        // As the list scrolls it: a wheel may turn by the page.
                        let (line, page) = (window.line_height(), hitbox.bounds.size);
                        let delta = event.delta.pixel_delta_for_viewport(line, page);
                        wheeled.wheeled(delta, event.touch_phase, cx);
                        on_wheel(WheelTurn::Begins, window, cx);
                        let before = wheeled.listed_above_end(cx);
                        let (scroll, on_wheel) = (wheeled.clone(), Rc::clone(&on_wheel));
                        window.defer(cx, move |window, cx| {
                            if scroll.listed_above_end(cx) != before {
                                on_wheel(WheelTurn::Scrolled, window, cx);
                            }
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }
}
