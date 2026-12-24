//! An action can slide under the pointer without the user aiming at it.
//! Check where Kit actually painted the button, not what caused it to move.

use std::{cell::Cell, rc::Rc};

use gpui_kit::component::{
    button::Button, message_scroller::MessageScrollerState, notification::Notification,
    WindowExt as _,
};
use gpui_kit::{
    canvas, div, Bounds, DispatchPhase, Entity, GestureTuning, InteractiveElement as _,
    IntoElement, MouseButton, MouseMoveEvent, ParentElement as _, Pixels, Point, ScrollEvent,
    Styled as _, Window,
};
use web_time::Instant;

use super::answers;

// A hand's tremor of a pixel or two can land just inside either edge.
#[expect(
    clippy::disallowed_methods,
    reason = "pointer motion is in window pixels"
)]
const TREMOR: Pixels = gpui_kit::px(2.);

#[derive(Clone)]
pub(super) struct Position {
    created: usize,
    last: Cell<Option<(Bounds<Pixels>, Instant)>>,
}

#[derive(Default)]
pub(super) struct PointerIntent {
    blocked: Cell<Option<Point<Pixels>>>,
    frame: Cell<usize>,
    scrolled: Cell<Pixels>,
}

impl PointerIntent {
    pub(super) fn position(&self) -> Position {
        Position {
            created: self.frame.get(),
            last: Cell::default(),
        }
    }

    // The session watches even while a wheel scroll brings a surface into
    // view. Kit has no window-wide listener for moves outside a control.
    pub(super) fn watch(
        self: &Rc<Self>,
        scroller: &Entity<MessageScrollerState>,
    ) -> impl IntoElement + use<> {
        let pointer = Rc::clone(self);
        let scroller = scroller.clone();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                pointer.scrolled.set(Pixels::ZERO);
                pointer.frame.set(pointer.frame.get().wrapping_add(1));
                let wheel = Rc::clone(&pointer);
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if !phase.capture() {
                        return;
                    }
                    let before = scroller.read(cx).logical_scroll_top();
                    let delta = event.delta.pixel_delta(window.line_height()).y;
                    let scroller = scroller.clone();
                    let wheel = Rc::clone(&wheel);
                    cx.defer(move |cx| {
                        let after = scroller.read(cx).logical_scroll_top();
                        // Offsets within one row include clamping at either end.
                        // Across rows the offsets don't share an origin: use the
                        // wheel's travel, but never authorize additional reflow.
                        let moved = if before.item_ix == after.item_ix {
                            before.offset_in_item - after.offset_in_item
                        } else {
                            delta
                        };
                        wheel.scrolled.set(wheel.scrolled.get() + moved);
                    });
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
            // Measure from the landing, so slow deliberate moves count too.
            if by.x.abs().max(by.y.abs()) > TREMOR {
                self.blocked.set(None);
            }
        }
    }

    fn painted(&self, position: &Position, bounds: Bounds<Pixels>, window: &Window) {
        let last = position.last.get();
        if last.is_some_and(|(old, _)| old == bounds) {
            return;
        }
        position.last.set(Some((bounds, Instant::now())));
        let mouse = window.mouse_position();
        if !bounds.dilate(TREMOR).contains(&mouse) {
            return;
        }
        let scroll = self.scrolled.get();
        // A pre-existing row may be drawn for the first time by the scroll.
        if scroll != Pixels::ZERO
            && position.created != self.frame.get()
            && last.is_none_or(|(old, _)| {
                old.size == bounds.size
                    && old.left() == bounds.left()
                    && (bounds.top() - old.top() - scroll).abs() <= TREMOR
            })
        {
            self.blocked.set(None);
        } else if !last.is_some_and(|(old, _)| old.dilate(TREMOR).contains(&mouse)) {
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
                if pressed.position.last.get().is_some_and(|(_, at)| {
                    at.elapsed() >= GestureTuning::default().multi_tap_interval
                }) {
                    pressed.down.set(true);
                    return;
                }
                "Nothing sent. The button moved. Check your choice and tap again."
            } else {
                pointer.moved(event.position);
                if pointer.blocked.get().is_none() {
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
                    pointer.painted(&painted.position, bounds, window);
                },
            )
            .absolute()
            .inset_0(),
        )
    }
}
