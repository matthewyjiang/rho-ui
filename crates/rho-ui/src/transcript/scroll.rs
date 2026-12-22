//! Scrolling the transcript by a distance, as the keyboard does. Kit's
//! scroller goes only to a place in an item, so [`Scroll`] notes where the
//! items on screen are drawn, and finds the place that far away.

use std::{
    cell::{Cell, Ref, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

use gpui_kit::component::{message_scroller::MessageScrollerState, ElementExt as _};
use gpui_kit::{
    div, point, size, AnyElement, App, Bounds, Div, Entity, ListOffset, ParentElement as _, Pixels,
    Styled as _, Window,
};

use super::{find::CLEAR, Transcript};
use crate::scroll_keys::ScrollKey;

/// The transcript's scroller, and where it last drew its items.
#[derive(Clone)]
pub(super) struct Scroll {
    scroller: Entity<MessageScrollerState>,
    /// The items on screen.
    drawn: Rc<RefCell<BTreeMap<usize, Bounds<Pixels>>>>,
    /// Where the scroller shows them.
    view: Rc<Cell<Bounds<Pixels>>>,
    /// An item, and how much of its end and what is under it to show above
    /// what was at the top: how tall it is shows only as it is drawn.
    above: Rc<Cell<Option<(usize, Pixels)>>>,
}

impl Scroll {
    pub(super) fn new(scroller: Entity<MessageScrollerState>) -> Self {
        Self {
            scroller,
            drawn: Rc::default(),
            view: Rc::default(),
            above: Rc::default(),
        }
    }

    /// The items are about to be drawn anew.
    pub(super) fn redraws(&self) {
        self.drawn.borrow_mut().clear();
    }

    /// Older history gave the items other places.
    pub(super) fn items_moved(&self) {
        self.redraws();
        self.above.set(None);
    }

    /// `row`, what item `item` draws, noting where.
    pub(super) fn note(&self, row: AnyElement, item: usize) -> Div {
        let this = self.clone();
        div()
            .relative()
            .w_full()
            .child(row)
            .on_prepaint(move |bounds, window, cx| this.drew(item, bounds, window, cx))
    }

    fn drew(&self, item: usize, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let view = window.content_mask().bounds;
        self.view.set(view);
        if bounds.intersects(&view) {
            self.drawn.borrow_mut().insert(item, bounds);
        }
        let Some((_, above)) = self.above.get().filter(|(from, _)| *from == item) else {
            return;
        };
        self.above.set(None);
        window.request_autoscroll(Bounds::new(
            point(view.left(), bounds.bottom() - above),
            size(view.size.width, view.size.height),
        ));
        // The list scrolls without telling the scroller.
        let scroller = self.scroller.clone();
        window.defer(cx, move |_, cx| scroller.update(cx, |_, cx| cx.notify()));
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
        self.scroller
            .update(cx, |scroller, cx| scroller.scroll_to_item(item, cx));
    }

    /// Where the scroller shows its items, and where it drew those on screen.
    pub(super) fn drawn(&self) -> (Bounds<Pixels>, Ref<'_, BTreeMap<usize, Bounds<Pixels>>>) {
        (self.view.get(), self.drawn.borrow())
    }

    /// The place at the view's top, and whether the view follows the end.
    pub(super) fn top(&self, cx: &App) -> (ListOffset, bool) {
        let scroller = self.scroller.read(cx);
        (scroller.logical_scroll_top(), scroller.is_following_tail())
    }

    /// Scrolls item `item`'s top to `below` under the view's top, or above
    /// it if that is negative.
    pub(super) fn place(&self, item: usize, below: Pixels, cx: &mut App) {
        let place = match item.checked_sub(1) {
            Some(before) if below > Pixels::ZERO => {
                self.above.set(Some((before, below)));
                ListOffset {
                    item_ix: before,
                    offset_in_item: Pixels::ZERO,
                }
            }
            _ => ListOffset {
                item_ix: item,
                offset_in_item: (-below).max(Pixels::ZERO),
            },
        };
        self.scroller
            .update(cx, |scroller, cx| scroller.scroll_to_offset(place, cx));
    }

    /// Scrolls `distance` down, or up if it is negative. The list keeps
    /// within its ends as it lays out.
    pub(super) fn by(&self, distance: Pixels, cx: &mut App) {
        let top = self.view.get().top() + distance;
        let place = {
            let drawn = self.drawn.borrow();
            let at = drawn.iter().rev().find(|(_, at)| at.top() <= top);
            match (at, drawn.iter().next()) {
                (Some((&item_ix, at)), _) => ListOffset {
                    item_ix,
                    offset_in_item: top - at.top(),
                },
                (None, Some((&first, at))) => {
                    let item_ix = first.saturating_sub(1);
                    if first > 0 {
                        self.above.set(Some((item_ix, at.top() - top)));
                    }
                    ListOffset {
                        item_ix,
                        offset_in_item: Pixels::ZERO,
                    }
                }
                (None, None) => return,
            }
        };
        self.scroller
            .update(cx, |scroller, cx| scroller.scroll_to_offset(place, cx));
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

    /// The scroller's item `item`, drawn as `row`, noting where.
    pub(crate) fn note_item(&self, row: AnyElement, item: usize) -> Div {
        self.scroll.note(row, item)
    }

    /// The transcript is about to be drawn anew.
    pub(crate) fn redraws(&self) {
        self.scroll.redraws();
        self.keys.redraws();
    }
}
