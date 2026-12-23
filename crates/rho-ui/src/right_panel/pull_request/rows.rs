//! The rows of a long list of pull requests. Each is as tall as the first,
//! so only those in view are laid out: a lead can have hundreds, and all of
//! them take longer than a frame (34 ms for 286, in a release build).
//!
//! It isn't Kit's `v_virtual_list`, which scrolls by itself: these rows are
//! one part of a page that scrolls.

use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
};

use gpui_kit::{
    point, relative, size, AnyElement, App, AvailableSpace, Bounds, Element, ElementId,
    FocusHandle, GlobalElementId, InspectorElementId, LayoutId, Pixels, ScrollHandle, Style,
    Window,
};

use super::PrKey;

/// What tells where the keyboard is among the rows, kept between frames,
/// as a row out of view isn't drawn to keep it.
#[derive(Default)]
pub(super) struct RowKeys {
    handles: RefCell<HashMap<PrKey, FocusHandle>>,
    focused: Option<FocusHandle>,
    /// Whether the keyboard came to a row since the last frame, which then
    /// scrolls into view.
    has_moved: bool,
}

impl RowKeys {
    /// Notes which row has the keyboard, once a frame.
    pub(super) fn follow(&mut self, window: &Window) {
        let handles = self.handles.get_mut();
        let focused = handles.values().find(|handle| handle.is_focused(window));
        let focused = focused.cloned();
        self.has_moved = focused.is_some() && focused != self.focused;
        self.focused = focused;
    }

    /// The handle of `pr`'s row.
    pub(super) fn of(&self, pr: PrKey, cx: &App) -> FocusHandle {
        let mut handles = self.handles.borrow_mut();
        let handle = handles.entry(pr).or_insert_with(|| cx.focus_handle());
        handle.clone()
    }

    /// `rows`, each with its handle, on the page that `scroll` scrolls.
    pub(super) fn rows(&self, rows: Vec<(FocusHandle, AnyElement)>, scroll: &ScrollHandle) -> Rows {
        Rows {
            rows,
            scroll: scroll.clone(),
            reveals: self.has_moved,
        }
    }
}

pub(super) struct Rows {
    rows: Vec<(FocusHandle, AnyElement)>,
    scroll: ScrollHandle,
    /// Whether the row with the keyboard scrolls into view.
    reveals: bool,
}

impl Rows {
    /// The rows to draw in `bounds`, each `height` tall: those in view, and
    /// those Tab goes to next from any of them, from the row with the
    /// keyboard, and from what is above and below the list.
    fn drawn(&self, bounds: Bounds<Pixels>, height: Pixels, window: &Window) -> BTreeSet<usize> {
        let Some(last) = self.rows.len().checked_sub(1) else {
            return BTreeSet::new();
        };
        let mut drawn = BTreeSet::from([0, last]);
        let view = window.content_mask().bounds;
        if view.top() < bounds.bottom() && view.bottom() > bounds.top() {
            let row_at = |y: Pixels| ((y - bounds.top()) / height).max(0.) as usize;
            drawn.extend(row_at(view.top()).saturating_sub(1)..=row_at(view.bottom()) + 1);
        }
        if let Some(focused) = self.focused(window) {
            drawn.extend(focused.saturating_sub(1)..=focused + 1);
        }
        drawn.split_off(&(last + 1));
        drawn
    }

    fn focused(&self, window: &Window) -> Option<usize> {
        self.rows
            .iter()
            .position(|(handle, _)| handle.is_focused(window))
    }
}

impl Element for Rows {
    /// A row's height.
    type RequestLayoutState = Pixels;
    type PrepaintState = BTreeSet<usize>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let space = size(AvailableSpace::MinContent, AvailableSpace::MinContent);
        let first = self.rows.first_mut();
        let height = first.map_or(Pixels::ZERO, |(_, row)| {
            row.layout_as_root(space, window, cx).height
        });
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = (height * self.rows.len()).into();
        style.flex_shrink = 0.;
        (window.request_layout(style, None, cx), height)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        height: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let height = *height;
        let drawn = self.drawn(bounds, height, window);
        let space = size(
            AvailableSpace::Definite(bounds.size.width),
            AvailableSpace::Definite(height),
        );
        for &ix in &drawn {
            let (_, row) = &mut self.rows[ix];
            row.layout_as_root(space, window, cx);
            let origin = bounds.origin + point(Pixels::ZERO, height * ix);
            row.prepaint_at(origin, window, cx);
        }
        if let Some(focused) = self.focused(window).filter(|_| self.reveals) {
            let top = bounds.top() + height * focused;
            let row = Bounds::new(point(bounds.left(), top), size(bounds.size.width, height));
            if crate::in_view::scroll_to(&self.scroll, row) {
                window.request_animation_frame();
            }
        }
        drawn
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        drawn: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for &ix in &*drawn {
            self.rows[ix].1.paint(window, cx);
        }
    }
}
