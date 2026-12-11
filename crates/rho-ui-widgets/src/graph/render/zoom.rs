//! An element that lays out, prepaints and paints its child at the
//! window's rem size times a zoom, so everything the child sizes in rems
//! (cards, text, icons, lines and offsets) scales with it, and hit tests
//! follow. A length in pixels doesn't scale: size what a canvas draws in rems.
//! The zoom applies from layout on: `Window::rem_size` read while an
//! element renders is the window's own.

use std::panic;

use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Window,
};

/// `child`, drawn at `zoom` times the window's rem size.
pub(super) struct Zoomed {
    zoom: f32,
    child: AnyElement,
}

impl Zoomed {
    pub(super) fn new(zoom: f32, child: impl IntoElement) -> Self {
        Self {
            zoom,
            child: child.into_any_element(),
        }
    }
}

impl Element for Zoomed {
    /// The rem size the child is drawn at.
    type RequestLayoutState = Pixels;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Pixels) {
        let rem = window.rem_size() * self.zoom;
        let layout =
            window.with_rem_size(Some(rem), |window| self.child.request_layout(window, cx));
        (layout, rem)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        rem: &mut Pixels,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_rem_size(Some(*rem), |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        rem: &mut Pixels,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_rem_size(Some(*rem), |window| self.child.paint(window, cx));
    }
}
