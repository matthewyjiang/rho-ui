//! Smooth, weighted scrolling for every scroll area in the window.
//!
//! GPUI applies each scroll event at once, and on Linux nothing adds
//! momentum: a wheel notch jumps a few lines, and a touchpad scroll stops
//! dead when the fingers lift (Wayland's `axis_stop` doesn't reach GPUI).
//! This layer sits at the window root. A wheel step becomes a short glide;
//! a touchpad scroll passes straight through, and when its events stop
//! arriving its last speed carries on and decays. Both are replayed as
//! ordinary scroll events, one per frame, so lists and text areas need no
//! changes.
//!
//! Windows needs the wheel's glide too: GPUI reports a notch there as lines,
//! at once. Its precision touchpads already carry on by themselves, through
//! Direct Manipulation, and pass through here as pixels.
//!
//! In a browser only the wheel's glide happens. The system and the browser
//! have added a touchpad's momentum already, so its events pass through and
//! nothing flings. Most browsers report a wheel in pixels as well, so there
//! the browser's own event tells the two apart ([`is_notch`]).
//!
//! [`SmoothScroll`](crate::settings::SmoothScroll) says whether any of this
//! happens.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use web_time::Instant;

use gpui_kit::{
    canvas, point, App, DispatchPhase, InputEvent, IntoElement, Modifiers, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, ScrollDelta, ScrollEvent, ScrollSource, Styled as _, TouchPhase,
    Window,
};

use crate::{keys::in_page, settings::Settings};

/// A cubic ease-out starts at three times its average speed. At 270 ms
/// it starts as fast as the old 90 ms exponential but ends where that one
/// still had 5% to go, keeping hover off with tiny wheel events.
const WHEEL_TIME: Duration = Duration::from_millis(270);

/// How fast a fling slows: speed decays with this time constant. iOS's
/// normal deceleration (0.998 per ms) is about 500 ms; this is a little
/// shorter, so a flick doesn't run on for long.
const FLING_DECAY: Duration = Duration::from_millis(400);

/// No touchpad event for this long means the fingers lifted. libinput
/// reports every 7 to 14 ms while fingers move, so a few missed reports.
const LIFT_GAP: Duration = Duration::from_millis(50);

/// The fling speed is the touchpad's average speed over this last stretch.
const VELOCITY_WINDOW: Duration = Duration::from_millis(80);

/// Flings slower than this, in px/s, don't start: a scroll that eased to a
/// stop shouldn't creep on.
const MIN_FLING: f64 = 150.;

/// A fling stops below this speed, in px/s: under a pixel per frame at 60 Hz.
const STOP_SPEED: f64 = 20.;

/// A frame longer than this is treated as this long, so a stall doesn't
/// throw the content a whole notch at once.
const MAX_FRAME: Duration = Duration::from_millis(50);

/// The motion state, kept apart from GPUI so it can be tested with made-up
/// clocks. Distances are in GPUI's scroll direction.
#[derive(Debug, Default)]
pub(crate) struct Glide {
    motion: Motion,
    last_tick: Option<Instant>,
}

#[derive(Debug, Default)]
enum Motion {
    #[default]
    Still,
    Wheel {
        remaining: Point<Pixels>,
        velocity: Point<Pixels>,
        left: Duration,
    },
    /// The last `VELOCITY_WINDOW` of touchpad deltas, already applied.
    Touchpad(Vec<(Instant, Point<Pixels>)>),
    /// Pixels per second after the fingers lift.
    Fling(Point<Pixels>),
}

impl Glide {
    pub(crate) fn wheel(&mut self, delta: Point<Pixels>) {
        let (pending, speed) = match self.motion {
            Motion::Wheel {
                remaining,
                velocity,
                ..
            } => (remaining, Some(velocity)),
            _ => (Point::default(), None),
        };
        let remaining = pending + delta;
        let initial = remaining * (3. / WHEEL_TIME.as_secs_f32());
        // Continue at the current speed, limited to what the new distance
        // allows without overshooting if the wheel turned back.
        let zero = Point::default();
        let velocity = speed
            .unwrap_or(initial)
            .clamp(&initial.min(&zero), &initial.max(&zero));
        self.motion = Motion::Wheel {
            remaining,
            velocity,
            left: WHEEL_TIME,
        };
    }

    pub(crate) fn touchpad(&mut self, delta: Point<Pixels>, now: Instant) {
        if let Motion::Touchpad(samples) = &mut self.motion {
            samples.retain(|(at, _)| now.duration_since(*at) <= VELOCITY_WINDOW);
            samples.push((now, delta));
        } else {
            self.motion = Motion::Touchpad(vec![(now, delta)]);
        }
    }

    pub(crate) fn stop(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn is_moving(&self) -> bool {
        !matches!(self.motion, Motion::Still)
    }

    /// The distance to scroll this frame, if any.
    pub(crate) fn tick(&mut self, now: Instant) -> Option<Point<Pixels>> {
        if !self.is_moving() {
            return None;
        }
        let dt = self
            .last_tick
            .replace(now)
            .map_or(Duration::from_millis(4), |last| now.duration_since(last))
            .min(MAX_FRAME);
        if let Motion::Touchpad(samples) = &self.motion {
            let &(last, _) = samples.last()?;
            if now.duration_since(last) <= LIFT_GAP {
                return None;
            }
            let velocity = fling_velocity(samples);
            if velocity.magnitude() < MIN_FLING {
                self.stop();
                return None;
            }
            self.motion = Motion::Fling(velocity);
        }
        let step = match &mut self.motion {
            Motion::Wheel {
                remaining,
                velocity,
                left,
            } => {
                // The cubic from here to rest at the target, and its derivative.
                let seconds = left.as_secs_f32();
                let t = (dt.as_secs_f32() / seconds).min(1.);
                let rest = 1. - t;
                let part =
                    *remaining * (t * t * (3. - 2. * t)) + *velocity * (seconds * t * rest * rest);
                if dt >= *left || (*remaining - part).magnitude() < 0.5 {
                    let all = *remaining;
                    self.stop();
                    all
                } else {
                    *velocity =
                        *remaining * (6. * t * rest / seconds) + *velocity * (rest * (1. - 3. * t));
                    *remaining -= part;
                    *left -= dt;
                    part
                }
            }
            Motion::Fling(velocity) => {
                let tau = FLING_DECAY.as_secs_f32();
                let decay = (-dt.as_secs_f32() / tau).exp();
                let step = *velocity * (tau * (1. - decay));
                *velocity *= decay;
                if velocity.magnitude() < STOP_SPEED {
                    self.stop();
                }
                step
            }
            Motion::Still | Motion::Touchpad(_) => return None,
        };
        (step != Point::default()).then_some(step)
    }
}

/// Average speed over `samples`, in pixels per second. The first sample's
/// distance was covered before its own timestamp, so it only marks the start.
fn fling_velocity(samples: &[(Instant, Point<Pixels>)]) -> Point<Pixels> {
    let [(first, _), rest @ ..] = samples else {
        return Point::default();
    };
    let Some((last, _)) = rest.last() else {
        return Point::default();
    };
    let span = last.duration_since(*first).as_secs_f32();
    if span <= 0. {
        return Point::default();
    }
    let distance = rest
        .iter()
        .fold(Point::default(), |sum, (_, delta)| sum + *delta);
    distance * (1. / span)
}

/// Whether a browser's wheel event is a mouse wheel's, by its `deltaX` and
/// `deltaY`, and its `wheelDeltaX` and `wheelDeltaY`.
///
/// `wheelDelta` is 120 for each notch, whatever distance the system gives
/// one, and follows the distance for a touchpad: as many in Chromium on Linux
/// and Windows, three times as many on a Mac, and in Safari for a wheel too.
/// A wheel this misses jumps, as without a glide: Safari's, a high-resolution
/// one's part of a notch, and any while the browser's zoom, which scales
/// `wheelDelta`, isn't 100%. A touchpad's event of exactly a notch glides,
/// over the same distance.
#[cfg(any(target_family = "wasm", test))]
fn is_notch(delta: [f64; 2], wheel_delta: [f64; 2]) -> bool {
    // Chromium cuts `wheelDelta` to a whole number: 0 for a touchpad's step
    // under a pixel.
    let moved = wheel_delta.iter().any(|turned| *turned != 0.);
    let whole = wheel_delta.iter().all(|turned| turned % 120. == 0.);
    let follows = delta
        .iter()
        .zip(wheel_delta)
        // `wheelDelta` is whole, and a touchpad's distance may not be.
        .all(|(delta, turned)| (turned + 3. * delta).abs() < 1.);
    moved && whole && !follows
}

/// Whether the browser is handing over a notch of a mouse wheel right now.
/// GPUI's event doesn't say, but it comes while the browser's own is current.
#[cfg(target_family = "wasm")]
fn browser_has_notch() -> bool {
    use wasm_bindgen::JsCast as _;

    let event = web_sys::window().map(|window| window.event());
    let Some(event) = event.and_then(|event| event.dyn_into::<web_sys::WheelEvent>().ok()) else {
        return false;
    };
    // Every browser has these two, but no standard does, nor web-sys.
    let turned = |axis: &str| js_sys::Reflect::get(&event, &axis.into()).ok()?.as_f64();
    let (Some(x), Some(y)) = (turned("wheelDeltaX"), turned("wheelDeltaY")) else {
        return false;
    };
    is_notch([event.delta_x(), event.delta_y()], [x, y])
}

#[cfg(not(target_family = "wasm"))]
fn browser_has_notch() -> bool {
    false
}

/// The glide plus what the GPUI hooks share: whether a replayed event is in
/// flight, whether a frame is booked, and
/// whether to replay in lines.
#[derive(Default)]
pub(crate) struct Kinetic {
    glide: RefCell<Glide>,
    replaying: Cell<bool>,
    ticking: Cell<bool>,
    /// Firefox reports a wheel in lines. Scroll areas make pixels of those in
    /// their own ways, and a picture zooms by lines but pans by pixels
    /// ([`crate::lightbox`]): in a page a glide stays in lines, so it does
    /// what the notch would have.
    in_lines: Cell<bool>,
}

impl Kinetic {
    /// An invisible element that hooks the window's scroll events. Put it
    /// first in the root view, so its capture listener runs before any
    /// scroll area's.
    pub(crate) fn hook(this: &Rc<Self>) -> impl IntoElement {
        let this = Rc::clone(this);
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let scroll = Rc::clone(&this);
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    scroll.on_scroll(event, phase, window, cx);
                });
                // The stationary move changes input modality only. Don't forward
                // it to selection drags, the terminal or a remote browser.
                let motion = Rc::clone(&this);
                window.on_mouse_event(move |_: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && motion.replaying.get() {
                        cx.stop_propagation();
                    }
                });
                window.on_mouse_event(move |_: &MouseDownEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture {
                        this.glide.borrow_mut().stop();
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }

    fn on_scroll(
        self: &Rc<Self>,
        event: &ScrollEvent,
        phase: DispatchPhase,
        window: &mut Window,
        cx: &mut App,
    ) {
        if phase != DispatchPhase::Capture
            || self.replaying.get()
            || event.source == ScrollSource::Touch
        {
            return;
        }
        // GPUI keeps hover hidden after typing until it sees mouse input.
        // A wheel is mouse input too, even if its position hasn't changed.
        if window.last_input_was_keyboard() {
            let this = Rc::clone(self);
            window.defer(cx, move |window, cx| {
                if window.last_input_was_keyboard()
                    && window.captured_hitbox().is_none()
                    && !cx.has_active_drag()
                {
                    this.replay(
                        MouseMoveEvent {
                            position: window.mouse_position(),
                            modifiers: window.modifiers(),
                            pressed_button: None,
                        },
                        window,
                        cx,
                    );
                }
            });
        }
        let modified = event.modifiers.control
            || event.modifiers.alt
            || event.modifiers.platform
            || event.modifiers.function;
        if modified || !cx.global::<Settings>().smooth_scroll.glides(cx) {
            return;
        }
        let delta = event.delta.pixel_delta(window.line_height());
        let in_lines = matches!(event.delta, ScrollDelta::Lines(_));
        let page = in_page(cx);
        // Wheels report lines: a notch is 3, a high-resolution wheel's step
        // a fraction. Touchpads report pixels on Wayland. X11 reports them in
        // lines too, so there they glide instead of flinging.
        let wheel = in_lines || browser_has_notch();
        if page && !wheel {
            // A glide under way goes on beside it: cut short, its notch
            // wouldn't go the whole distance.
            return;
        }
        if wheel {
            self.in_lines.set(page && in_lines);
            self.glide.borrow_mut().wheel(delta);
            // The glide delivers it instead.
            cx.stop_propagation();
        } else {
            self.glide.borrow_mut().touchpad(delta, Instant::now());
        }
        self.book_frame(window);
    }

    fn replay(&self, event: impl InputEvent, window: &mut Window, cx: &mut App) {
        self.replaying.set(true);
        window.dispatch_event(event.to_platform_input(), cx);
        self.replaying.set(false);
    }

    fn book_frame(self: &Rc<Self>, window: &mut Window) {
        if self.ticking.replace(true) {
            return;
        }
        let this = Rc::clone(self);
        window.on_next_frame(move |window, cx| {
            this.ticking.set(false);
            let step = this.glide.borrow_mut().tick(Instant::now());
            if let Some(step) = step {
                let delta = if this.in_lines.get() {
                    let line = window.line_height();
                    ScrollDelta::Lines(point(step.x / line, step.y / line))
                } else {
                    ScrollDelta::Pixels(step)
                };
                this.replay(
                    ScrollEvent {
                        position: window.mouse_position(),
                        delta,
                        // Only scrolls without Ctrl, Alt, Cmd or Fn glide, so
                        // the rest of one goes without them too, whatever is
                        // held now: Ctrl pressed mid-glide doesn't make it a
                        // zoom. Shift is as held now, as before.
                        modifiers: Modifiers {
                            shift: window.modifiers().shift,
                            ..Modifiers::default()
                        },
                        touch_phase: TouchPhase::Moved,
                        source: ScrollSource::Pointer,
                    },
                    window,
                    cx,
                );
            }
            if this.glide.borrow().is_moving() {
                this.book_frame(window);
            }
        });
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "tests scroll by pixels, as a wheel does"
)]
mod tests {
    use super::*;
    use gpui_kit::px;

    /// A downward scroll of `y` pixels.
    fn down(y: f32) -> Point<Pixels> {
        point(px(0.), px(y))
    }

    /// Runs `glide` at 240 Hz until it stops, returning each frame's step.
    fn run(glide: &mut Glide, start: Instant) -> Vec<f32> {
        (1..2000)
            .map(|n| start + Duration::from_micros(4167 * n))
            .map_while(|now| {
                let step = glide.tick(now);
                (glide.is_moving() || step.is_some())
                    .then(|| step.map_or(0., |step| f32::from(step.y)))
            })
            .collect()
    }

    #[test]
    fn a_wheel_notch_glides_its_whole_distance_easing_out() {
        let mut glide = Glide::default();
        glide.wheel(down(60.));
        let steps = run(&mut glide, Instant::now());
        let total: f32 = steps.iter().sum();
        assert!(
            (total - 60.).abs() < 0.01,
            "delivers exactly the notch: {total}"
        );
        assert!(steps.len() > 10, "spread over frames: {}", steps.len());
        assert!(steps[0] > steps[steps.len() / 2], "fastest first");
        assert!(!glide.is_moving());
    }

    /// The next notch extends the glide without a speed jump. After the
    /// last one, no trailing wheel events keep hover off over a still row.
    #[test]
    fn successive_notches_glide_to_a_stop() {
        let mut glide = Glide::default();
        let start = Instant::now();
        let mut distance = 0.;
        let mut previous = 0.;
        // One millisecond either side of a notch exposes a speed discontinuity.
        for ms in 0..=100 + 270 {
            if matches!(ms, 0 | 50 | 100) {
                glide.wheel(down(120.));
            }
            let step = glide
                .tick(start + Duration::from_millis(ms))
                .map_or(0., |step| f32::from(step.y));
            if matches!(ms, 50 | 100) {
                assert!((step - previous).abs() < 0.1, "{previous} to {step} px/ms");
            }
            distance += step;
            previous = step;
        }
        assert!(!glide.is_moving());
        assert!((distance - 360.).abs() < 0.01, "{distance} px");
    }

    #[test]
    fn a_fast_touchpad_swipe_flings_on_and_a_slow_one_stops() {
        let start = Instant::now();
        let mut glide = Glide::default();
        // 20 px every 8 ms: 2500 px/s.
        for n in 0..10 {
            glide.touchpad(down(20.), start + Duration::from_millis(8 * n));
        }
        let lifted = start + Duration::from_millis(72);
        let fling: f32 = run(&mut glide, lifted).iter().sum();
        // 2500 px/s decaying with a 0.4 s time constant travels about 1000 px.
        assert!((800. ..1100.).contains(&fling), "fling distance: {fling}");

        let mut slow = Glide::default();
        for n in 0..10 {
            slow.touchpad(down(0.5), start + Duration::from_millis(8 * n));
        }
        let crept: f32 = run(&mut slow, lifted).iter().sum();
        assert!(
            crept.abs() < f32::EPSILON,
            "62 px/s is under the fling threshold"
        );
    }

    /// A touchpad taken for a wheel lags behind the fingers, and a wheel taken
    /// for a touchpad jumps.
    #[test]
    fn a_wheel_is_told_from_a_touchpad_in_a_browser() {
        for (from, delta, wheel_delta, notch) in [
            ("a wheel, Linux", [0., 120.], [0., -120.], true),
            ("two notches in one event", [0., -240.], [0., 240.], true),
            ("a wheel tilted, Linux", [120., 0.], [-120., 0.], true),
            ("a touchpad, Linux", [0., 57.563], [0., -57.], false),
            ("a slow touchpad, Linux", [0., 0.8], [0., 0.], false),
            ("a fine wheel, Linux", [0., 15.], [0., -15.], false),
            ("a wheel, Windows", [0., 100.], [0., -120.], true),
            ("a touchpad, Windows", [0., 100.], [0., -100.], false),
            ("a slow wheel, Mac", [0., 4.], [0., -120.], true),
            ("a fast wheel, Mac", [0., 149.], [0., -360.], true),
            ("a trackpad, Mac", [0., 7.], [0., -21.], false),
            (
                "a trackpad, Mac, a notch's worth",
                [0., 40.],
                [0., -120.],
                false,
            ),
            ("a trackpad, Safari", [0., 40.2], [0., -120.], false),
            ("a trackpad's last event", [0., 0.], [0., 0.], false),
        ] {
            assert_eq!(is_notch(delta, wheel_delta), notch, "{from}");
        }
    }

    #[test]
    fn touching_again_or_clicking_stops_a_glide() {
        let start = Instant::now();
        let mut glide = Glide::default();
        glide.wheel(down(60.));
        glide.tick(start);
        glide.touchpad(down(1.), start);
        assert!(glide.tick(start + Duration::from_millis(16)).is_none());
        glide.stop();
        assert!(!glide.is_moving());
    }
}
