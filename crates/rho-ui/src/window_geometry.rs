//! Native window placement. GPUI takes logical pixels on both sides of a
//! restart, even when the display's scale factor changes.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    App, Bounds, Context, Pixels, PlatformDisplay, Size, Window, WindowBounds, WindowOptions,
};
use serde::{Deserialize, Serialize};

use crate::store::{Key, StateDb};

#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
pub(super) struct Geometry {
    display: Option<[u8; 16]>,
    /// Offset from the work area's top left, not the virtual desktop's.
    normal: Bounds<Pixels>,
    maximized: bool,
}

fn identity(display: &dyn PlatformDisplay) -> Option<[u8; 16]> {
    let id = display.uuid().ok()?;
    (!id.is_nil()).then_some(id.into_bytes())
}

fn work_area(display: &dyn PlatformDisplay) -> Bounds<Pixels> {
    let mut area = display.visible_bounds();
    // Win32's WINDOWPLACEMENT uses workspace coordinates, already
    // excluding any taskbar along the top or left.
    if cfg!(windows) {
        area.origin = display.bounds().origin;
    } else if cfg!(target_os = "linux") {
        // X11 exposes the entire root screen. Wayland exposes the output's
        // position but not a window position in those coordinates.
        area.origin = Default::default();
    }
    area
}

fn valid(bounds: Bounds<Pixels>) -> bool {
    let size = bounds.size;
    bounds.origin.x.as_f32().is_finite()
        && bounds.origin.y.as_f32().is_finite()
        && size.width.as_f32().is_finite()
        && size.height.as_f32().is_finite()
        && size.width > Pixels::default()
        && size.height > Pixels::default()
}

pub(super) fn restore(
    mut options: WindowOptions,
    db: &StateDb,
    cx: &App,
) -> (WindowOptions, Geometry) {
    let saved = db
        .get(Key::WindowGeometry)
        .and_then(|json| serde_json::from_str::<Geometry>(&json).ok())
        .filter(|saved| valid(saved.normal));
    let display = saved
        .and_then(|saved| saved.display)
        .and_then(|id| {
            cx.displays()
                .into_iter()
                .find(|d| identity(d.as_ref()) == Some(id))
        })
        .or_else(|| cx.primary_display())
        .or_else(|| cx.displays().into_iter().next());
    let mut geometry = Geometry {
        display: None,
        normal: options.window_bounds.unwrap_or_default().get_bounds(),
        maximized: false,
    };
    let Some(display) = display else {
        return (options, geometry);
    };
    let area = work_area(display.as_ref());
    if !valid(area) {
        return (options, geometry);
    }
    if let Some(saved) = saved {
        let bounds = saved.fit(area, options.window_min_size.unwrap_or_default());
        options.display_id = Some(display.id());
        options.window_bounds = Some(bounds);
        geometry.normal = bounds.get_bounds();
        geometry.maximized = saved.maximized;
    }
    geometry.normal.origin -= area.origin;
    geometry.display = identity(display.as_ref());
    (options, geometry)
}

impl Geometry {
    fn fit(self, area: Bounds<Pixels>, minimum: Size<Pixels>) -> WindowBounds {
        let size = self.normal.size.min(&area.size).max(&minimum);
        let last = area.bottom_right() - size.into();
        let origin =
            (area.origin + self.normal.origin).clamp(&area.origin, &last.max(&area.origin));
        let bounds = Bounds::new(origin, size);
        if self.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        }
    }

    fn updated(
        mut self,
        area: Bounds<Pixels>,
        frame: Bounds<Pixels>,
        bounds: WindowBounds,
    ) -> Option<Self> {
        // A move can report the minimized window far off screen on Windows.
        if !valid(area) || !valid(frame) || !area.intersects(&frame) {
            return None;
        }
        if matches!(bounds, WindowBounds::Fullscreen(_)) {
            return None;
        }
        self.maximized = matches!(bounds, WindowBounds::Maximized(_));
        let mut normal = bounds.get_bounds();
        // macOS and X11 give us the zoomed frame, not restore bounds.
        if self.maximized && normal == frame {
            return Some(self);
        }
        if !valid(normal) || !area.intersects(&normal) {
            return self.maximized.then_some(self);
        }
        normal.origin -= area.origin;
        self.normal = normal;
        Some(self)
    }

    pub(super) fn observe<T: 'static>(self, db: StateDb, window: &mut Window, cx: &Context<'_, T>) {
        let last = Rc::new(Cell::new(self));
        let save = move |_: &mut T, window: &mut Window, cx: &mut Context<'_, T>| {
            if window.is_fullscreen() || window.is_simple_fullscreen() {
                return;
            }
            let Some(display) = window.display(cx) else {
                return;
            };
            let bounds = match window.window_bounds() {
                // On macOS zoom is a separate property.
                WindowBounds::Windowed(frame) if window.is_maximized() => {
                    WindowBounds::Maximized(frame)
                }
                bounds => bounds,
            };
            let area = work_area(display.as_ref());
            let Some(mut next) = last.get().updated(area, window.bounds(), bounds) else {
                return;
            };
            next.display = identity(display.as_ref());
            if next == last.get() {
                return;
            }
            if let Ok(json) = serde_json::to_string(&next) {
                db.set(Key::WindowGeometry, &json);
                last.set(next);
            }
        };
        cx.observe_window_bounds(window, save.clone()).detach();
        cx.observe_window_display(window, save).detach();
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "display fixtures in logical pixels"
)]
mod tests {
    use super::*;
    use gpui_kit::{point, px, size};

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[test]
    fn moving_the_display_preserves_offsets_until_the_work_area_runs_out() {
        let area = rect(-1920., 24., 1920., 1056.);
        let frame = rect(-1520., 174., 900., 640.);
        let initial = Geometry {
            display: None,
            normal: area,
            maximized: false,
        };
        let saved = initial
            .updated(area, frame, WindowBounds::Windowed(frame))
            .unwrap();
        let minimum = size(px(720.), px(480.));
        for (screen, expected) in [
            (
                rect(1280., -100., 1600., 900.),
                rect(1680., 50., 900., 640.),
            ),
            (rect(0., 0., 1024., 600.), rect(124., 0., 900., 600.)),
            (rect(0., 20., 640., 400.), rect(0., 20., 720., 480.)),
        ] {
            assert_eq!(saved.fit(screen, minimum), WindowBounds::Windowed(expected));
        }
    }

    /// A zoomed frame isn't the size to return to on unmaximize.
    #[test]
    fn maximization_keeps_normal_bounds_through_transient_events() {
        let area = rect(0., 0., 1920., 1080.);
        let normal = rect(35., 45., 920., 680.);
        let saved = Geometry {
            display: None,
            normal,
            maximized: false,
        };
        let zoomed = saved
            .updated(area, area, WindowBounds::Maximized(area))
            .unwrap();
        assert_eq!(
            zoomed.fit(area, Size::default()),
            WindowBounds::Maximized(normal)
        );
        let moved = rect(120., 90., 950., 610.);
        let native = zoomed
            .updated(area, area, WindowBounds::Maximized(moved))
            .unwrap();
        assert_eq!(
            native.fit(area, Size::default()),
            WindowBounds::Maximized(moved)
        );
        assert!(native
            .updated(area, area, WindowBounds::Fullscreen(area))
            .is_none());
        for frame in [rect(-32000., -32000., 920., 680.), rect(0., 0., 0., 0.)] {
            assert!(native
                .updated(area, frame, WindowBounds::Windowed(moved))
                .is_none());
        }
        let restored = native
            .updated(area, moved, WindowBounds::Windowed(moved))
            .unwrap();
        assert_eq!(
            restored.fit(area, Size::default()),
            WindowBounds::Windowed(moved)
        );
    }
}
