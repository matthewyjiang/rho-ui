//! The stop countdown requests frames separately from the cached session.

use std::{cell::Cell, rc::Rc, time::Duration};

use gpui_kit::component::{live_region::LiveRegion, ActiveTheme as _};
use gpui_kit::{
    canvas, div, fill, point, size, Bounds, Context, IntoElement, ParentElement as _, PathBuilder,
    Pixels, Render, Styled as _, Window,
};
use web_time::Instant;

/// Kit's large button corner at the default scale, in rems like the button.
pub(super) const RADIUS: gpui_kit::Rems = gpui_kit::Rems(0.75);
pub(crate) const AGAIN: &str = "Press Escape again to stop";
pub(crate) type Anchor = Rc<Cell<Bounds<Pixels>>>;

pub(crate) enum Shortcut {
    Once,
    Twice,
    Armed(Anchor),
}

pub(crate) struct Ring {
    anchor: Anchor,
    until: Instant,
    interval: Duration,
}

impl Ring {
    pub(crate) fn new(anchor: Anchor, until: Instant, interval: Duration) -> Self {
        Self {
            anchor,
            until,
            interval,
        }
    }
}

impl Render for Ring {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let left = self
            .until
            .saturating_duration_since(cx.background_executor().now());
        let (fraction, shrink) = if cx.reduce_motion() {
            (1., 1.)
        } else {
            if !left.is_zero() {
                window.request_animation_frame();
            }
            let motion = cx.theme().motion_tokens();
            let age = self.interval.saturating_sub(left);
            let step = age.div_duration_f32(motion.duration_normal).min(1.);
            (
                left.div_duration_f32(self.interval),
                motion.easing_enter.sample(step).clamp(0., 1.),
            )
        };
        let anchor = Rc::clone(&self.anchor);
        div()
            .absolute()
            .size_full()
            .child(
                LiveRegion::new("stop-confirmation", AGAIN)
                    .assertive()
                    .absolute()
                    .size_0()
                    .overflow_hidden(),
            )
            // Kit has no countdown that follows a rounded rectangle.
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, (), window, cx| {
                        let bounds = anchor.get();
                        if bounds.size.width > Pixels::ZERO {
                            paint(bounds, fraction, shrink, window, cx);
                        }
                    },
                )
                .size_full(),
            )
    }
}

fn paint(
    bounds: Bounds<Pixels>,
    fraction: f32,
    shrink: f32,
    window: &mut Window,
    cx: &gpui_kit::App,
) {
    let color = cx.theme().danger_foreground;
    // In the 32-unit drawing the stop mark shrinks from 12 to 9.
    let unit = bounds.size.width / 32.;
    let side = unit * (12. - 3. * shrink);
    let radius = RADIUS.to_pixels(window.rem_size());
    let square = Bounds::centered_at(bounds.center(), size(side, side));
    let inner = (radius - (bounds.size.width - side) / 2.).max(Pixels::ZERO);
    window.paint_quad(fill(square, color).corner_radii(inner));
    if fraction <= 0. {
        return;
    }

    // The center of the stroke is one stroke in from the button edge.
    let stroke = unit * 2.5;
    let edge = bounds.inset(stroke);
    let r = (radius - stroke).max(Pixels::ZERO);
    let length = (edge.size.width - r * 2.) * 4. + r * std::f32::consts::TAU;
    let mut path = PathBuilder::stroke(stroke).dash_array(&[length * fraction, length]);
    let (l, t, b, right) = (edge.left(), edge.top(), edge.bottom(), edge.right());
    path.move_to(point(l + r, t));
    for (end, corner) in [
        (point(right - r, t), point(right, t + r)),
        (point(right, b - r), point(right - r, b)),
        (point(l + r, b), point(l, b - r)),
        (point(l, t + r), point(l + r, t)),
    ] {
        path.line_to(end);
        path.arc_to(point(r, r), Pixels::ZERO, false, true, corner);
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}
