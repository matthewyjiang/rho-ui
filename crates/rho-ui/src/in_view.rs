//! Scrolling something the keyboard went to into view ([`scroll_to`]). In a
//! scroll area that draws all it holds, [`InView`] notes where each thing
//! is drawn.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    hash::Hash,
    rc::Rc,
};

use gpui_kit::component::ElementExt as _;
use gpui_kit::{point, Bounds, ParentElement, Pixels, ScrollHandle};

/// Room left around what scrolls into view, for Kit's focus ring, which it
/// draws 3 px outside a control (its private `FOCUS_RING_WIDTH`, to check
/// when Kit changes); the scroll area clips it.
#[expect(
    clippy::disallowed_methods,
    reason = "Kit draws the ring in pixels, whatever the UI scale"
)]
pub(crate) const RING_ROOM: Pixels = gpui_kit::px(4.);

/// A scroll area, and where in its content each `K` was last drawn.
pub(crate) struct InView<K> {
    /// The area's, for it to track.
    pub(crate) scroll: ScrollHandle,
    drawn: Rc<RefCell<HashMap<K, Bounds<Pixels>>>>,
    /// The width and rem size they were drawn for, for [`Self::fit`].
    fits: Cell<(Pixels, Pixels)>,
    /// Whether that just changed: what shows still has its old height.
    stale: Cell<bool>,
}

impl<K> Default for InView<K> {
    fn default() -> Self {
        Self {
            scroll: ScrollHandle::new(),
            drawn: Rc::default(),
            fits: Cell::default(),
            stale: Cell::default(),
        }
    }
}

/// Scrolls the area of `scroll` the least that shows what is drawn `at`
/// whole with room for its focus ring, or its top if it is taller than the
/// area. Says whether it scrolled.
pub(crate) fn scroll_to(scroll: &ScrollHandle, at: Bounds<Pixels>) -> bool {
    let mut offset = scroll.offset();
    let shown = scroll.bounds();
    let (first, last) = (shown.top() + RING_ROOM, shown.bottom() - RING_ROOM);
    if at.top() < first || at.size.height > last - first {
        offset.y += first - at.top();
    } else if at.bottom() > last {
        offset.y -= at.bottom() - last;
    } else {
        return false;
    }
    // GPUI keeps the offset within the content as it lays it out.
    scroll.set_offset(offset);
    true
}

impl<K: Eq + Hash + 'static> InView<K> {
    /// `element`, which holds `key`, noting where it is drawn.
    pub(crate) fn note<E: ParentElement>(&self, element: E, key: K) -> E {
        let drawn = Rc::clone(&self.drawn);
        let scroll = self.scroll.clone();
        element.on_prepaint(move |bounds, _, _| {
            let bounds = Bounds::new(bounds.origin - scroll.offset(), bounds.size);
            drawn.borrow_mut().insert(key, bounds);
        })
    }

    /// How tall `key` was drawn, if that was more than half the area's
    /// height outside it: it can take that room without being built.
    pub(crate) fn far(&self, key: &K) -> Option<Pixels> {
        if self.stale.get() {
            return None;
        }
        let at = self.drawn.borrow().get(key).copied()?;
        let area = self.scroll.bounds();
        let at_now = Bounds::new(at.origin + self.scroll.offset(), at.size);
        let near = area.dilate(area.size.height / 2.);
        (!near.intersects(&at_now)).then_some(at.size.height)
    }

    /// Notes that the area is `width` wide at this `rem` size. If it wasn't,
    /// text can wrap otherwise now: nothing is [`Self::far`] until all is
    /// drawn once more, which the view sees to when this says so.
    pub(crate) fn fit(&self, width: Pixels, rem: Pixels) -> bool {
        let changed = self.fits.replace((width, rem)) != (width, rem);
        self.stale.set(changed);
        if changed {
            // Also what is folded away now, which that won't draw.
            self.drawn.borrow_mut().clear();
        }
        changed
    }

    /// Scrolls the least that shows `key` whole with room for its focus
    /// ring, or its top if it is taller than the area. Says whether it
    /// scrolled.
    pub(crate) fn reveal(&self, key: &K) -> bool {
        let Some(at) = self.drawn.borrow().get(key).copied() else {
            return false;
        };
        let at = Bounds::new(at.origin + self.scroll.offset(), at.size);
        scroll_to(&self.scroll, at)
    }

    /// Scrolls `distance` down, or up if it is negative. Says whether it
    /// had anywhere to go.
    pub(crate) fn scroll_by(&self, distance: Pixels) -> bool {
        let mut offset = self.scroll.offset();
        let most = -self.scroll.max_offset().y;
        let to = (offset.y - distance).clamp(most, Pixels::ZERO);
        let moves = to != offset.y;
        offset.y = to;
        self.scroll.set_offset(offset);
        moves
    }

    pub(crate) fn scroll_to_top(&self) {
        self.scroll.set_offset(point(Pixels::ZERO, Pixels::ZERO));
    }
}
