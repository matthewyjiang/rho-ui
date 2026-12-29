//! How a chip goes from where it was offered to its place over the text, as
//! the message box grows for it.

use gpui_kit::base::motion::{transition, Transition};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    div, point, relative, size, Animation, AnimationExt as _, AnyElement, App, AvailableSpace,
    Bounds, ContentMask, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, ParentElement as _, Pixels, Rems, Style, Styled as _, Window,
};

/// Draws a chip on its way: the start of its name goes in a straight line from
/// where it was to its place, over all it passes. Laid out, the chip is in its
/// place from the first frame. Kit animates values, but has no element that
/// goes from one place to another over the rest.
pub(super) struct Fly {
    /// Taken as it is handed on to be drawn over the rest.
    chip: Option<AnyElement>,
    name_at: Rems,
    from: Bounds<Pixels>,
    /// How far it is, from `0.` to `1.`.
    way: f32,
}

impl Fly {
    /// `chip`, whose name starts `name_at` from its edge, from where that was.
    pub(super) fn new(chip: impl IntoElement, name_at: Rems, from: Bounds<Pixels>) -> Self {
        Self {
            chip: Some(chip.into_any_element()),
            name_at,
            from,
            way: 1.,
        }
    }

    /// Goes there from the frame it is first drawn, keyed by `id`.
    pub(super) fn moving(self, id: impl Into<ElementId>, cx: &App) -> impl IntoElement {
        let tokens = cx.theme().motion_tokens();
        let easing = tokens.easing_move.clone();
        self.with_animation(
            id,
            Animation::new(tokens.duration_normal).with_easing(move |t| easing.sample(t)),
            |fly, way| Self { way, ..fly },
        )
    }
}

impl Element for Fly {
    type RequestLayoutState = ();
    type PrepaintState = ();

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
        let chip = self
            .chip
            .as_mut()
            .expect("it is laid out before it is drawn");
        (chip.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if self.way >= 1. {
            if let Some(chip) = &mut self.chip {
                chip.prepaint(window, cx);
            }
            return;
        }
        let name = point(
            bounds.left() + self.name_at.to_pixels(window.rem_size()),
            bounds.center().y,
        );
        let left = 1. - self.way;
        let away = point(
            (self.from.left() - name.x) * left,
            (self.from.center().y - name.y) * left,
        );
        let at = window.element_offset() + away;
        if let Some(chip) = self.chip.take() {
            // Over the completion menu, and past the box that grows for it.
            window.defer_draw(chip, at, 2, None);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut Self::RequestLayoutState,
        (): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(chip) = &mut self.chip {
            chip.paint(window, cx);
        }
    }
}

/// As tall as its content, which it grows or shrinks to when that changes, and
/// as wide as its parent. Kit's own reveals either show or hide one height.
pub(crate) struct Grow {
    id: ElementId,
    content: AnyElement,
}

/// How tall the content was last laid out; `None` before the first time.
#[derive(Clone, Copy, Default)]
struct Height(Option<Pixels>);

impl Grow {
    pub(super) fn new(id: impl Into<ElementId>, content: Option<impl IntoElement>) -> Self {
        Self {
            id: id.into(),
            content: div().w_full().children(content).into_any_element(),
        }
    }
}

impl Element for Grow {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let id = id.expect("Grow has an id");
        let Height(known) = window.with_element_state(id, |state: Option<Height>, _| {
            let state = state.unwrap_or_default();
            (state, state)
        });
        let mut style = Style {
            flex_shrink: 0.,
            ..Style::default()
        };
        style.size.width = relative(1.).into();
        // First drawn, as when its session is opened, it is as tall as it is.
        let Some(known) = known else {
            let content = self.content.request_layout(window, cx);
            return (window.request_layout(style, [content], cx), ());
        };
        let tokens = cx.theme().motion_tokens().clone();
        let policy = Transition::new(tokens.duration_normal).easing(tokens.easing_move);
        let height: Pixels = transition("height", known, policy, window, cx);
        style.size.height = height.into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let room = size(
            AvailableSpace::Definite(bounds.size.width),
            AvailableSpace::MinContent,
        );
        let height = self.content.layout_as_root(room, window, cx).height;
        let id = id.expect("Grow has an id");
        let is_new = window.with_element_state(id, |state: Option<Height>, _| {
            let is_new = state.is_none_or(|Height(known)| known != Some(height));
            (is_new, Height(Some(height)))
        });
        if is_new {
            window.request_animation_frame();
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.content.prepaint_at(bounds.origin, window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut Self::RequestLayoutState,
        (): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.content.paint(window, cx);
        });
    }
}
