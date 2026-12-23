//! A canvas's part of drawing a graph: the world panned and zoomed in its
//! view, the zoom controls, and the input that pans and zooms.

use std::{hash::Hash, rc::Rc};

use gpui_kit::{
    assets::IconName,
    canvas,
    component::{
        button::{Button, ButtonVariants as _},
        Sizable as _,
    },
    div,
    prelude::*,
    rems, AnyElement, App, ClickEvent, DispatchPhase, Div, DragMoveEvent, ElementId, EntityId,
    HitboxBehavior, MouseButton, PinchEvent, ScrollEvent, SharedString, Stateful,
    TestSupportExt as _, Window,
};

use super::super::{
    canvas::{Step, WHEEL_PER_E},
    ActualSize, Canvas, Fit, View, ZoomIn, ZoomOut,
};
use super::{zoom::Zoomed, DragMark, Scene};

/// What a drag on a canvas's empty space carries: a pan of that graph.
#[derive(Debug, Clone, Copy)]
struct PanDrag {
    graph: EntityId,
}

/// `world`, `canvas.world` big, as `view` shows it: panned and zoomed.
pub(super) fn on_canvas(world: Div, canvas: Canvas, view: View) -> AnyElement {
    let at = view.shown(canvas.origin);
    div()
        .absolute()
        .left(rems(at.x))
        .top(rems(at.y))
        .child(Zoomed::new(
            view.zoom(),
            div()
                .w(canvas.world.width)
                .h(canvas.world.height)
                .child(world),
        ))
        .into_any_element()
}

impl<Id: Clone + Eq + Hash + Into<ElementId> + 'static> Scene<Id> {
    /// A canvas's zoom controls, in its bottom-right corner: zoom out, the
    /// zoom (a press goes to 100%), zoom in, and fit. They take their own
    /// presses, rather than the items under them.
    pub(super) fn controls(&self, zoom: f32, tools: Vec<AnyElement>) -> impl IntoElement {
        let theme = self.theme;
        let button = |id: &'static str, icon: IconName, label: &'static str| {
            Button::new(id)
                .ghost()
                .small()
                .icon(icon)
                .tooltip(label)
                .accessibility_label(label)
        };
        let step = |step: Step| {
            let behavior = Rc::clone(&self.behavior);
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| behavior.step(step, window, cx)
        };
        let fit = Rc::clone(&self.behavior);
        let percent = SharedString::from(format!("{:.0}%", zoom * 100.));
        div()
            .id("graph-controls")
            .test_support()
            // Presses are the controls' own; a wheel goes on to the canvas
            // and the page.
            .block_mouse_except_scroll()
            .absolute()
            .bottom_2()
            .right_2()
            .flex()
            .items_center()
            .gap_0p5()
            .p_0p5()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.lines.tether)
            .bg(theme.background)
            .child(
                button("graph-zoom-out", IconName::ZoomOut, "Zoom out").on_click(step(Step::Out)),
            )
            .child(
                Button::new("graph-zoom")
                    .ghost()
                    .small()
                    .label(percent.clone())
                    .tooltip("Actual size")
                    .accessibility_label(format!("{percent}, actual size"))
                    .on_click(step(Step::Actual)),
            )
            .child(button("graph-zoom-in", IconName::ZoomIn, "Zoom in").on_click(step(Step::In)))
            .child(button("graph-fit", IconName::Scan, "Fit").on_click(move |_, _, cx| fit.fit(cx)))
            .children(tools)
    }

    /// A canvas's own input on its element `root`: a drag on empty space
    /// pans; Ctrl+wheel (Cmd on macOS) and a pinch zoom at the pointer
    /// ([`crate::zooms`]); the zoom keys. A plain wheel goes on to whatever
    /// holds the graph.
    pub(super) fn canvas_input(&self, root: Stateful<Div>) -> Stateful<Div> {
        let graph = self.graph;
        let pressing = self.behavior.state.clone();
        let behavior = || Rc::clone(&self.behavior);
        let (panning, wheel, fit) = (behavior(), behavior(), behavior());
        let step = |step: Step| {
            let behavior = behavior();
            move |window: &mut Window, cx: &mut App| behavior.step(step, window, cx)
        };
        let (into, out, actual) = (step(Step::In), step(Step::Out), step(Step::Actual));
        root.on_mouse_down(MouseButton::Left, move |event, _, cx| {
            pressing.update(cx, |state, _| state.press(event.position));
        })
        .on_drag(PanDrag { graph }, |_: &PanDrag, _, _, cx| {
            cx.new(|_| DragMark)
        })
        .on_drag_move(move |event: &DragMoveEvent<PanDrag>, window, cx| {
            if event.drag(cx).graph == graph {
                panning.pan_to(event.event.position, window, cx);
            }
        })
        .on_scroll(move |event: &ScrollEvent, window, cx| {
            if crate::zooms(event.modifiers, cx) {
                let by = event.delta.pixel_delta(window.line_height()).y;
                let factor = (by / WHEEL_PER_E).exp();
                wheel.zoom_at(factor, event.position, window, cx);
                cx.stop_propagation();
            }
        })
        .on_action(move |_: &ZoomIn, window, cx| into(window, cx))
        .on_action(move |_: &ZoomOut, window, cx| out(window, cx))
        .on_action(move |_: &ActualSize, window, cx| actual(window, cx))
        .on_action(move |_: &Fit, _, cx| fit.fit(cx))
    }

    /// What takes a pinch on the canvas, over its items or not: a pinch
    /// goes where a wheel would, which [`InteractiveElement::on_pinch`]
    /// doesn't, as it wants the canvas itself under the pointer.
    pub(super) fn pinch_area(&self) -> impl IntoElement {
        let behavior = Rc::clone(&self.behavior);
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                window.on_mouse_event(move |event: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hitbox.should_handle_scroll(window) {
                        behavior.zoom_at(1. + event.delta, event.position, window, cx);
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }
}
