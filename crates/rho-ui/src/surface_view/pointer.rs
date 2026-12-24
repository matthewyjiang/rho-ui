//! An action can slide under the pointer without the user aiming at it.
//! Check where Kit actually painted the button, not what caused it to move.

use std::{cell::Cell, rc::Rc};

use gpui_kit::component::{button::Button, notification::Notification, WindowExt as _};
use gpui_kit::{
    canvas, div, Bounds, DispatchPhase, GestureTuning, InteractiveElement as _, IntoElement,
    MouseButton, MouseMoveEvent, ParentElement as _, Pixels, Point, ScrollEvent, Styled as _,
};
use web_time::Instant;

use super::answers;

// A hand's tremor of a pixel or two can land just inside either edge.
#[expect(
    clippy::disallowed_methods,
    reason = "pointer motion is in window pixels"
)]
const TREMOR: Pixels = gpui_kit::px(2.);

#[derive(Default)]
pub(super) struct Position(Cell<Option<(Bounds<Pixels>, Instant)>>);

#[derive(Default)]
pub(super) struct PointerIntent {
    blocked: Cell<Option<Point<Pixels>>>,
    wheeled: Cell<bool>,
}

impl PointerIntent {
    fn wheel(&self) {
        self.blocked.set(None);
        self.wheeled.set(true);
    }

    // A wheel step sets the baseline for the whole frame, including dialogs
    // painted over the transcript. Kit has no control-wide listener for both.
    pub(super) fn watch(self: &Rc<Self>) -> impl IntoElement + use<> {
        let pointer = Rc::clone(self);
        canvas(
            |_, _, _| (),
            move |_, (), window, cx| {
                if pointer.wheeled.get() {
                    let drawn = Rc::clone(&pointer);
                    cx.defer(move |_| drawn.finish_layout());
                }
                let wheel = Rc::clone(&pointer);
                window.on_mouse_event(move |_: &ScrollEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture {
                        wheel.wheel();
                    }
                });
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture {
                        pointer.accepts(event.position);
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    fn finish_layout(&self) {
        self.wheeled.set(false);
    }

    fn accepts(&self, point: Point<Pixels>) -> bool {
        if let Some(at) = self.blocked.get() {
            let by = point - at;
            // Measure from the landing, so slow deliberate moves count too.
            if by.x.abs().max(by.y.abs()) > TREMOR {
                self.blocked.set(None);
            }
        }
        self.blocked.get().is_none()
    }

    fn painted(&self, position: &Position, bounds: Bounds<Pixels>, mouse: Point<Pixels>) {
        let last = position.0.get();
        if last.is_some_and(|(old, _)| old == bounds) {
            return;
        }
        position.0.set(Some((bounds, Instant::now())));
        if !self.wheeled.get()
            && bounds.dilate(TREMOR).contains(&mouse)
            && !last.is_some_and(|(old, _)| old.dilate(TREMOR).contains(&mouse))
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
            pressed.down.set(false);
            let message = if window.last_input_was_touch() {
                // GPUI delivers a tap as down/up together. Give the new target
                // one double-tap interval to settle before accepting a tap.
                if pressed.position.0.get().is_some_and(|(_, at)| {
                    at.elapsed() >= GestureTuning::default().multi_tap_interval
                }) {
                    pressed.down.set(true);
                    return;
                }
                "Nothing sent. The button moved. Check your choice and tap again."
            } else {
                if pointer.accepts(event.position) {
                    pressed.down.set(true);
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
                    pointer.painted(&painted.position, bounds, window.mouse_position());
                },
            )
            .absolute()
            .inset_0(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, size};

    /// Scrolling to a button aims at it, but not at its replacement next frame.
    #[test]
    fn wheel_aims_only_at_the_layout_it_brings_into_view() {
        let pointer = PointerIntent::default();
        let spot = Bounds::new(Point::default(), size(TREMOR * 10., TREMOR * 10.));
        let mouse = spot.center();
        pointer.wheel();
        pointer.painted(&Position::default(), spot, mouse);
        pointer.finish_layout();
        assert!(pointer.accepts(mouse));

        pointer.painted(&Position::default(), spot, mouse);
        pointer.finish_layout();
        assert!(!pointer.accepts(mouse));
        assert!(!pointer.accepts(mouse + point(TREMOR, TREMOR)));
        assert!(pointer.accepts(mouse + point(TREMOR * 2., Pixels::ZERO)));
    }
}
