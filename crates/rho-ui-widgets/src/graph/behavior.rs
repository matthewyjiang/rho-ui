//! What a graph does when a person acts on it, over one frame's geometry.

use std::{cell::Cell, hash::Hash, rc::Rc};

use gpui_kit::{point, rems, App, Bounds, Pixels, Point, Window};

use super::{
    layout::{Placement, Spot},
    state::Item,
    Selection,
};

pub(super) type OnSelect<Id> = dyn Fn(&Selection<Id>, &mut Window, &mut App);

/// Where one frame put things: the layout, and the canvas's bounds once it
/// is laid out, which the painter uses.
pub(super) struct Frame<Id> {
    pub(super) placement: Placement<Id>,
    pub(super) bounds: Cell<Option<Bounds<Pixels>>>,
}

impl<Id: Clone + Eq + Hash> Frame<Id> {
    /// Where a spot plus an offset in rems is in the window, with one rem
    /// of `rem`.
    fn at(&self, (spot, offset): (Spot, Point<f32>), rem: Pixels) -> Option<Point<Pixels>> {
        let bounds = self.bounds.get()?;
        let inset = self.placement.inset();
        let inset = point(inset.width.to_pixels(rem), inset.height.to_pixels(rem));
        let size = bounds.size - gpui_kit::size(inset.x * 2., inset.y * 2.);
        let offset = offset.map(|length| rems(length).to_pixels(rem));
        Some(bounds.origin + inset + point(size.width * spot.x, size.height * spot.y) + offset)
    }

    /// The centre of `item` in the window.
    pub(super) fn center(&self, item: &Item<Id>, rem: Pixels) -> Option<Point<Pixels>> {
        self.at(self.placement.locate(item)?, rem)
    }
}

/// What a graph's handlers do, shared by every element of one frame.
pub(super) struct Behavior<Id> {
    pub(super) frame: Frame<Id>,
    pub(super) on_select: Option<Rc<OnSelect<Id>>>,
}

impl<Id: Clone + Eq + Hash + 'static> Behavior<Id> {
    /// A click on `item`: asks the owner to select it.
    pub(super) fn activate(&self, item: &Item<Id>, window: &mut Window, cx: &mut App) {
        if let Some(on_select) = &self.on_select {
            on_select(&item.selection(), window, cx);
        }
    }
}
