//! Eye outline morphing: pill, happy arc, waiting slit, and blends between them.
//! Matches Open Bot Avatar's eyes.ts.

use crate::color::fmt_num;
use crate::motion::EyeLook;
use crate::path::Point;
use crate::validate::{HAPPY_ARC_BASE, HAPPY_ARC_HALF_WIDTH, HAPPY_ARC_PEAK, HAPPY_ARC_STROKE};

#[derive(Debug, Clone, Copy)]
pub struct EyeSpot {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub open: f64,
    pub shift: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlainLook {
    Pill,
    Arc,
}

const STEPS: usize = 40;
const SLIT_LENGTH: f64 = 1.9;
const SLIT_THICK: f64 = 0.5;
const SLIT_TIP: f64 = 0.2;

fn resample(pts: &[Point], count: usize) -> Vec<Point> {
    let n = pts.len();
    let mut at = Vec::with_capacity(n + 1);
    at.push(0.0);
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        at.push(at[i] + (b[0] - a[0]).hypot(b[1] - a[1]));
    }
    let total = at[n];
    let mut out = Vec::with_capacity(count);
    let mut i = 0;
    for k in 0..count {
        let s = (k as f64 / count as f64) * total;
        while i + 1 < n && at[i + 1] < s {
            i += 1;
        }
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let u = if at[i + 1] > at[i] {
            (s - at[i]) / (at[i + 1] - at[i])
        } else {
            0.0
        };
        out.push([a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u]);
    }
    out
}

fn sweep(cx: f64, cy: f64, r: f64, from: f64, to: f64, steps: usize) -> Vec<Point> {
    (0..=steps)
        .map(|i| {
            let a = from + ((to - from) * i as f64) / steps as f64;
            [cx + a.cos() * r, cy + a.sin() * r]
        })
        .collect()
}

fn pill(cx: f64, cy: f64, w: f64, h: f64) -> Vec<Point> {
    let r = w.min(h) / 2.0;
    let fx = w / 2.0 - r;
    let fy = h / 2.0 - r;
    let q = std::f64::consts::FRAC_PI_2;
    let mut pts = Vec::with_capacity(29);
    pts.push([cx, cy - h / 2.0]);
    pts.extend(sweep(cx + fx, cy - fy, r, -q, 0.0, 6));
    pts.extend(sweep(cx + fx, cy + fy, r, 0.0, q, 6));
    pts.extend(sweep(cx - fx, cy + fy, r, q, 2.0 * q, 6));
    pts.extend(sweep(cx - fx, cy - fy, r, 2.0 * q, 3.0 * q, 6));
    pts
}

fn arc(e: EyeSpot) -> Vec<Point> {
    let hw = e.w * HAPPY_ARC_HALF_WIDTH;
    let base = e.y + e.h * HAPPY_ARC_BASE;
    let peak = e.y - e.h * HAPPY_ARC_PEAK;
    let r = (e.w * HAPPY_ARC_STROKE) / 2.0;
    let at = |s: f64| -> (Point, Point) {
        let m = 1.0 - s;
        let x = e.x + hw * (2.0 * s - 1.0);
        let y = (m * m + s * s) * base + 2.0 * m * s * peak;
        let tx = 2.0 * hw;
        let ty = 2.0 * (2.0 * s - 1.0) * (base - peak);
        let len = tx.hypot(ty);
        ([x, y], [ty / len, -tx / len])
    };
    let edge = |from: f64, to: f64, side: f64| -> Vec<Point> {
        (0..=8)
            .map(|i| {
                let (p, n) = at(from + ((to - from) * i as f64) / 8.0);
                [p[0] + n[0] * r * side, p[1] + n[1] * r * side]
            })
            .collect()
    };
    let end = |s: f64| -> Vec<Point> {
        let (p, n) = at(s);
        let up = n[1].atan2(n[0]);
        if s == 1.0 {
            sweep(p[0], p[1], r, up, up + std::f64::consts::PI, 8)
        } else {
            sweep(
                p[0],
                p[1],
                r,
                up + std::f64::consts::PI,
                up + std::f64::consts::TAU,
                8,
            )
        }
    };
    let mut pts = edge(0.5, 1.0, 1.0);
    pts.extend(end(1.0));
    pts.extend(edge(1.0, 0.0, -1.0));
    pts.extend(end(0.0));
    pts.extend(edge(0.0, 0.5, 1.0));
    pts
}

fn slit(e: EyeSpot) -> Vec<Point> {
    let length = e.w * SLIT_LENGTH;
    let thick = e.w * SLIT_THICK * (e.open / e.h).clamp(0.3, 1.0);
    let cos = SLIT_TIP.cos();
    let sin = SLIT_TIP.sin();
    pill(0.0, 0.0, length, thick)
        .into_iter()
        .map(|[x, y]| [e.x + x * cos - y * sin, e.y + x * sin + y * cos])
        .collect()
}

pub fn plain_look(look: EyeLook) -> Option<PlainLook> {
    if look.arc >= 1.0 {
        return Some(PlainLook::Arc);
    }
    if look.arc <= 0.0 && look.slit <= 0.0 {
        Some(PlainLook::Pill)
    } else {
        None
    }
}

pub fn eye_outline(look: EyeLook, e: EyeSpot) -> Vec<Point> {
    let a = look.arc.clamp(0.0, 1.0);
    let s = look.slit.clamp(0.0, 1.0 - a);
    let shapes: [(f64, Vec<Point>); 3] = [
        (1.0 - a - s, pill(e.x, e.y + e.shift, e.w, e.open)),
        (a, arc(e)),
        (s, slit(e)),
    ];
    let mut out = vec![[0.0, 0.0]; STEPS];
    for (weight, shape) in shapes {
        if weight <= 0.0 {
            continue;
        }
        for (i, [x, y]) in resample(&shape, STEPS).into_iter().enumerate() {
            out[i][0] += x * weight;
            out[i][1] += y * weight;
        }
    }
    out
}

pub fn outline_path(pts: &[Point]) -> String {
    let n = pts.len();
    let mid = |i: usize| -> Point {
        let a = pts[i % n];
        let b = pts[(i + 1) % n];
        [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]
    };
    let start = mid(n - 1);
    let mut d = format!("M{} {}", fmt_num(start[0]), fmt_num(start[1]));
    for (i, p) in pts.iter().enumerate() {
        let m = mid(i);
        d.push('Q');
        d.push_str(&fmt_num(p[0]));
        d.push(' ');
        d.push_str(&fmt_num(p[1]));
        d.push(' ');
        d.push_str(&fmt_num(m[0]));
        d.push(' ');
        d.push_str(&fmt_num(m[1]));
    }
    d.push('Z');
    d
}

pub fn eye_path(look: EyeLook, e: EyeSpot) -> String {
    outline_path(&eye_outline(look, e))
}
