//! An action can slide under the pointer without the user aiming at it.
//! Check where Kit actually painted the button, not what caused it to move.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use gpui_kit::component::{button::Button, notification::Notification, WindowExt as _};
use gpui_kit::{
    canvas, div, App, Bounds, ClickEvent, DispatchPhase, FocusHandle, GestureTuning,
    HitboxBehavior, InteractiveElement as _, IntoElement, MouseButton, MouseMoveEvent,
    ParentElement as _, Pixels, Point, ScrollEvent, Styled as _, Window,
};
use web_time::Instant;

// A hand's tremor of a pixel or two can land just inside either edge.
#[expect(
    clippy::disallowed_methods,
    reason = "pointer motion is in window pixels"
)]
const TREMOR: Pixels = gpui_kit::px(2.);

/// What the user presses: a button, a check box or one option of a picker.
pub(super) struct Press {
    pub(super) focus: FocusHandle,
    /// Where it was last painted, and since when.
    position: Cell<Option<(Bounds<Pixels>, Instant)>>,
    /// The mouse or a finger went down on it, and that counted.
    down: Cell<bool>,
}

impl Press {
    pub(super) fn new(focus: FocusHandle) -> Self {
        Self {
            focus,
            position: Cell::default(),
            down: Cell::default(),
        }
    }

    /// It isn't drawn any more. Drawn again, it comes from nowhere.
    pub(super) fn forget(&self) {
        self.position.set(None);
    }

    /// Whether `event` counts. A key's always does.
    pub(super) fn counts(&self, event: &ClickEvent) -> bool {
        !matches!(event, ClickEvent::Mouse(_)) || self.down.take()
    }
}

/// What a press does, for the notice that one didn't.
#[derive(Clone, Copy)]
pub(super) enum Does {
    Sends,
    Chooses,
}

impl Does {
    fn missed(self) -> &'static str {
        match self {
            Self::Sends => "Nothing sent. The button moved.",
            Self::Chooses => "Nothing changed. The choice moved.",
        }
    }
}

/// What tells that the wheel scrolled a dialog.
#[derive(Default)]
pub(super) struct DialogScroll {
    /// The wheel turned since the dialog was last drawn.
    wheeled: Cell<bool>,
    /// What of the window showed its content as last drawn, and where that was.
    drawn: Cell<Option<(Bounds<Pixels>, Bounds<Pixels>)>>,
}

#[derive(Default)]
pub(super) struct PointerIntent {
    blocked: Cell<Option<Point<Pixels>>>,
    /// There while the user scrolled and what that brought isn't drawn yet.
    scrolled: RefCell<Weak<()>>,
}

impl PointerIntent {
    /// The user scrolled the buttons: they aim at what the next frame brings
    /// under the pointer. Not for a turn of the wheel that moved nothing, as
    /// one at the end does while it still glides.
    pub(super) fn scrolled(&self, window: &Window) {
        self.blocked.set(None);
        let mark = Rc::new(());
        *self.scrolled.borrow_mut() = Rc::downgrade(&mark);
        // A session hidden before it is drawn doesn't end it. The first of
        // these runs just before the next frame is drawn.
        window.on_next_frame(move |window, _| window.on_next_frame(move |_, _| drop(mark)));
    }

    fn is_scrolling(&self) -> bool {
        self.scrolled.borrow().strong_count() > 0
    }

    /// Follows the pointer, and ends a scroll once it is drawn.
    pub(super) fn watch(self: &Rc<Self>) -> impl IntoElement + use<> {
        let pointer = Rc::clone(self);
        canvas(
            |_, _, _| (),
            move |_, (), window, cx| {
                pointer.end_scroll(cx);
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

    /// Follows a dialog's content, and goes before it. Kit doesn't tell when
    /// the wheel scrolls a dialog, but the frame after its turn then draws the
    /// content elsewhere, with its size and what shows it as they were. Tab
    /// scrolls it too, which is no aim at what comes under the pointer.
    pub(super) fn watch_dialog(
        self: &Rc<Self>,
        scroll: &Rc<DialogScroll>,
    ) -> impl IntoElement + use<> {
        let (pointer, scroll) = (Rc::clone(self), Rc::clone(scroll));
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, cx| {
                let clip = window.content_mask().bounds;
                let last = scroll.drawn.replace(Some((clip, bounds)));
                let moved = last.is_some_and(|(shown, last)| {
                    shown == clip && last.size == bounds.size && last != bounds
                });
                if scroll.wheeled.take() && moved {
                    pointer.scrolled(window);
                    pointer.end_scroll(cx);
                }
                let view = window.current_view();
                window.on_mouse_event(move |_: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && hitbox.should_handle_scroll(window) {
                        scroll.wheeled.set(true);
                        // The next frame draws it even if nothing scrolled, so
                        // that the turn counts for that frame only.
                        cx.notify(view);
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    /// Ends a scroll after the frame being drawn.
    fn end_scroll(self: &Rc<Self>, cx: &mut App) {
        if self.is_scrolling() {
            let pointer = Rc::clone(self);
            cx.defer(move |_| *pointer.scrolled.borrow_mut() = Weak::new());
        }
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

    fn painted(&self, press: &Press, bounds: Bounds<Pixels>, mouse: Point<Pixels>) {
        let last = press.position.get();
        if last.is_some_and(|(old, _)| old == bounds) {
            return;
        }
        press.position.set(Some((bounds, Instant::now())));
        if !self.is_scrolling()
            && bounds.dilate(TREMOR).contains(&mouse)
            && !last.is_some_and(|(old, _)| old.dilate(TREMOR).contains(&mouse))
        {
            self.blocked.set(Some(mouse));
        }
    }

    pub(super) fn guard(
        self: &Rc<Self>,
        kit: Button,
        press: &Rc<Press>,
        does: Does,
    ) -> impl IntoElement + use<> {
        let pointer = Rc::clone(self);
        let pressed = Rc::clone(press);
        let kit = kit.capture_any_mouse_down(move |event, window, cx| {
            if event.button != MouseButton::Left {
                return;
            }
            pressed.down.set(false);
            let again = if window.last_input_was_touch() {
                // GPUI delivers a tap as down/up together. Give the new target
                // one double-tap interval to settle before accepting a tap.
                if pressed.position.get().is_some_and(|(_, at)| {
                    at.elapsed() >= GestureTuning::default().multi_tap_interval
                }) {
                    pressed.down.set(true);
                    return;
                }
                "Check your choice and tap again."
            } else {
                if pointer.accepts(event.position) {
                    pressed.down.set(true);
                    return;
                }
                "Move the pointer and click again."
            };
            cx.stop_propagation();
            let message = format!("{} {again}", does.missed());
            window.push_notification(Notification::info(message), cx);
        });
        let pointer = Rc::clone(self);
        let painted = Rc::clone(press);
        div().relative().flex_shrink_0().child(kit).child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    pointer.painted(&painted, bounds, window.mouse_position());
                },
            )
            .absolute()
            .inset_0(),
        )
    }
}
