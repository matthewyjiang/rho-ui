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

/// How a wheel notch's distance is spread over frames: the remainder decays
/// with this time constant, so 95% lands within three of them (about
/// 270 ms). A starting point; tune it by feel.
const WHEEL_EASE: Duration = Duration::from_millis(90);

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
    /// Wheel distance not yet delivered.
    pending: Point<Pixels>,
    /// Fling speed, in pixels per second, once the fingers lift.
    velocity: Point<Pixels>,
    /// Touchpad deltas from the last [`VELOCITY_WINDOW`], to measure the
    /// fling speed.
    samples: Vec<(Instant, Point<Pixels>)>,
    last_tick: Option<Instant>,
}

impl Glide {
    /// A wheel notch: glide `delta` over the next frames.
    pub(crate) fn wheel(&mut self, delta: Point<Pixels>) {
        self.velocity = Point::default();
        self.samples.clear();
        self.pending += delta;
    }

    /// A touchpad delta, already applied by the caller. Stops any glide and
    /// remembers the speed for a fling.
    pub(crate) fn touchpad(&mut self, delta: Point<Pixels>, now: Instant) {
        self.pending = Point::default();
        self.velocity = Point::default();
        self.samples
            .retain(|(at, _)| now.duration_since(*at) <= VELOCITY_WINDOW);
        self.samples.push((now, delta));
    }

    /// Stops all motion, as when the user clicks.
    pub(crate) fn stop(&mut self) {
        *self = Self::default();
    }

    /// Whether frames are still needed.
    pub(crate) fn is_moving(&self) -> bool {
        self.pending != Point::default()
            || self.velocity != Point::default()
            || !self.samples.is_empty()
    }

    /// The distance to scroll this frame, if any.
    pub(crate) fn tick(&mut self, now: Instant) -> Option<Point<Pixels>> {
        let dt = self
            .last_tick
            .map_or(Duration::from_millis(4), |last| now.duration_since(last))
            .min(MAX_FRAME)
            .as_secs_f32();
        self.last_tick = Some(now);

        let mut step = Point::default();
        if self.pending != Point::default() {
            let share = 1. - (-dt / WHEEL_EASE.as_secs_f32()).exp();
            let mut part = self.pending * share;
            if (self.pending - part).magnitude() < 0.5 {
                part = self.pending;
            }
            self.pending -= part;
            step += part;
        }

        if let Some(&(last, _)) = self.samples.last() {
            if now.duration_since(last) > LIFT_GAP {
                self.velocity = fling_velocity(&self.samples);
                if self.velocity.magnitude() < MIN_FLING {
                    self.velocity = Point::default();
                }
                self.samples.clear();
            }
        }

        if self.velocity != Point::default() {
            // Exact integral of exponential decay over the frame.
            let tau = FLING_DECAY.as_secs_f32();
            let decay = (-dt / tau).exp();
            step += self.velocity * (tau * (1. - decay));
            self.velocity *= decay;
            if self.velocity.magnitude() < STOP_SPEED {
                self.velocity = Point::default();
            }
        }

        if !self.is_moving() {
            self.last_tick = None;
        }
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
        assert_eq!(glide.pending, Point::default());
        glide.stop();
        assert!(!glide.is_moving());
    }
}
