//! Scrolling something the keyboard went to into view, inside a scroll area
//! that draws all it holds: [`InView`] notes where each thing is drawn.

use std::{cell::RefCell, collections::HashMap, hash::Hash, rc::Rc};

use gpui_kit::component::ElementExt as _;
use gpui_kit::{point, Bounds, ParentElement, Pixels, ScrollHandle};

/// Room left around what scrolls into view, for Kit's focus ring, which it
/// draws 3 px outside a control (its private `FOCUS_RING_WIDTH`, to check
/// when Kit changes); the scroll area clips it.
#[expect(
    clippy::disallowed_methods,
    reason = "Kit draws the ring in pixels, whatever the UI scale"
)]
const RING_ROOM: Pixels = gpui_kit::px(4.);

/// A scroll area, and where in its content each `K` was last drawn.
pub(crate) struct InView<K> {
    /// The area's, for it to track.
    pub(crate) scroll: ScrollHandle,
    drawn: Rc<RefCell<HashMap<K, Bounds<Pixels>>>>,
}

impl<K> Default for InView<K> {
    fn default() -> Self {
        Self {
            scroll: ScrollHandle::new(),
            drawn: Rc::default(),
        }
    }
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

    /// Scrolls the least that shows `key` whole with room for its focus
    /// ring, or its top if it is taller than the area. Says whether it
    /// scrolled.
    pub(crate) fn reveal(&self, key: &K) -> bool {
        let Some(at) = self.drawn.borrow().get(key).copied() else {
            return false;
        };
        let mut offset = self.scroll.offset();
        let (top, bottom) = (at.top() + offset.y, at.bottom() + offset.y);
        let shown = self.scroll.bounds();
        let (first, last) = (shown.top() + RING_ROOM, shown.bottom() - RING_ROOM);
        if top < first || at.size.height > last - first {
            offset.y += first - top;
        } else if bottom > last {
            offset.y -= bottom - last;
        } else {
            return false;
        }
        // GPUI keeps the offset within the content as it lays it out.
        self.scroll.set_offset(offset);
        true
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
