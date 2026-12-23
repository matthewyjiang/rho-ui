//! An action can slide under the pointer without the user aiming at it.
//! Check where Kit actually painted the button, not what caused it to move.

use std::{cell::Cell, rc::Rc};

use gpui_kit::component::{button::Button, notification::Notification, WindowExt as _};
use gpui_kit::{
    canvas, div, Bounds, DispatchPhase, GestureTuning, InteractiveElement as _, IntoElement,
    MouseButton, MouseMoveEvent, ParentElement as _, Pixels, Point, ScrollEvent, Styled as _,
    Window,
};
use web_time::Instant;

use super::answers;

#[derive(Default)]
pub(super) struct Position(Cell<Option<(Bounds<Pixels>, Instant)>>);

#[derive(Default)]
pub(super) struct PointerIntent {
    blocked: Cell<Option<Point<Pixels>>>,
    scrolling: Cell<bool>,
}

impl PointerIntent {
    // The session watches even while a wheel scroll brings a surface into
    // view. Kit has no window-wide listener for moves outside a control.
    pub(super) fn watch(self: &Rc<Self>) -> impl IntoElement + use<> {
        let pointer = Rc::clone(self);
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                pointer.scrolling.set(false);
                let wheel = Rc::clone(&pointer);
                window.on_mouse_event(move |event: &ScrollEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture && bounds.contains(&event.position) {
                        wheel.scrolling.set(true);
                        wheel.blocked.set(None);
                    }
                });
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture {
                        pointer.moved(event.position);
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    fn moved(&self, point: Point<Pixels>) {
        if let Some(at) = self.blocked.get() {
            let by = point - at;
            // Ignore a hand's one- or two-pixel tremor in either direction.
            // Measure from the landing, so slow deliberate moves count too.
            if f32::from(by.x).abs().max(f32::from(by.y).abs()) > 2. {
                self.blocked.set(None);
            }
        }
    }

    fn painted(&self, position: &Position, bounds: Bounds<Pixels>, window: &Window) {
        let last = position.0.get();
        if last.is_some_and(|(old, _)| old == bounds) {
            return;
        }
        position.0.set(Some((bounds, Instant::now())));
        let mouse = window.mouse_position();
        if !self.scrolling.get()
            && bounds.contains(&mouse)
            && !last.is_some_and(|(old, _)| old.contains(&mouse))
        {
            self.blocked.set(Some(mouse));
        }
    }

    pub(super) fn guard(
        self: &Rc<Self>,
        kit: Button,
        control: &Rc<answers::Button>,
    ) -> impl IntoElement + use<> {
        let pointer = Rc::clone(self);
        let pressed = Rc::clone(control);
        let kit = kit.capture_any_mouse_down(move |event, window, cx| {
            if event.button != MouseButton::Left {
                return;
            }
            let message = if window.last_input_was_touch() {
                // GPUI delivers a tap as down/up together. Give the new target
                // one double-tap interval to settle before accepting a tap.
                if pressed.position.0.get().is_some_and(|(_, at)| {
                    at.elapsed() >= GestureTuning::default().multi_tap_interval
                }) {
                    return;
                }
                "Nothing sent. The button moved. Check your choice and tap again."
            } else {
                pointer.moved(event.position);
                if pointer.blocked.get().is_none() {
                    return;
                }
                "Nothing sent. The button moved. Move the pointer and click again."
            };
            cx.stop_propagation();
            window.push_notification(Notification::info(message), cx);
        });
        let pointer = Rc::clone(self);
        let painted = Rc::clone(control);
        div().relative().flex_shrink_0().child(kit).child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    pointer.painted(&painted.position, bounds, window);
                },
            )
            .absolute()
            .inset_0(),
        )
    }
}
