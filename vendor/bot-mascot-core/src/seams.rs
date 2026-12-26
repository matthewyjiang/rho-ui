//! Silhouette seams: small accidental steps where parts meet.
//! Matches Open Bot Avatar's seams.ts.

use crate::color::js_round;
use crate::path::{Point, bounds};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeamSide {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seam {
    pub side: SeamSide,
    pub at: f64,
    pub size: f64,
}

pub const SEAM_MIN: f64 = 0.3;
pub const SEAM_MAX: f64 = 2.5;

const STEP: f64 = 0.1;
const SUDDEN: f64 = 2.5;
const CONTINUES: f64 = 0.6;
const END_SKIP: f64 = 1.0;

fn spans(polys: &[Vec<Point>], s: f64) -> Vec<[f64; 2]> {
    let mut xs: Vec<(f64, i32)> = Vec::new();
    for poly in polys {
        let len = poly.len();
        if len == 0 {
            continue;
        }
        let mut j = len - 1;
        for i in 0..len {
            let [ax, ay] = poly[j];
            let [bx, by] = poly[i];
            if (ay <= s && by > s) || (by <= s && ay > s) {
                xs.push((
                    ax + ((s - ay) * (bx - ax)) / (by - ay),
                    if by > ay { 1 } else { -1 },
                ));
            }
            j = i;
        }
    }
    xs.sort_by(|m, n| m.0.total_cmp(&n.0));
    let mut out = Vec::new();
    let mut w = 0i32;
    let mut start = 0.0;
    for (x, d) in xs {
        let was = w;
        w += d;
        if was == 0 && w != 0 {
            start = x;
        } else if was != 0 && w == 0 {
            out.push([start, x]);
        }
    }
    out
}

fn profile(polys: &[Vec<Point>], lo: f64, hi: f64, high_side: bool) -> (Vec<f64>, Vec<f64>) {
    let mut at = Vec::new();
    let mut e = Vec::new();
    let mut s = lo + STEP / 2.0;
    while s < hi {
        let sp = spans(polys, s);
        at.push(s);
        e.push(if sp.is_empty() {
            f64::NAN
        } else if high_side {
            sp[sp.len() - 1][1]
        } else {
            -sp[0][0]
        });
        s += STEP;
    }
    (at, e)
}

fn sign(x: f64) -> i32 {
    if x > 0.0 {
        1
    } else if x < 0.0 {
        -1
    } else {
        0
    }
}

fn steps_in(at: &[f64], e: &[f64]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut k = 0;
    while k < e.len() {
        if e[k].is_nan() {
            k += 1;
            continue;
        }
        let a = k;
        while k < e.len() && !e[k].is_nan() {
            k += 1;
        }
        let b = k - 1;
        let d = |i: usize| e[i + 1] - e[i];
        let mut i = a;
        while i < b {
            if d(i).abs() <= SUDDEN * STEP {
                i += 1;
                continue;
            }
            let sgn = sign(d(i));
            let mut lo = i;
            let mut hi = i;
            while lo > a && sign(d(lo - 1)) == sgn && d(lo - 1).abs() > CONTINUES * STEP {
                lo -= 1;
            }
            while hi + 1 < b && sign(d(hi + 1)) == sgn && d(hi + 1).abs() > CONTINUES * STEP {
                hi += 1;
            }
            let size = e[hi + 1] - e[lo];
            let touches_end =
                (lo - a) as f64 * STEP < END_SKIP || (b - hi - 1) as f64 * STEP < END_SKIP;
            if !touches_end && size.abs() >= SEAM_MIN && size.abs() < SEAM_MAX {
                out.push((at[i], js_round(size * 100.0) / 100.0));
            }
            i = hi + 1;
        }
    }
    out
}

pub fn silhouette_seams(polys: &[Vec<Point>]) -> Vec<Seam> {
    let b = bounds(polys);
    let cols: Vec<Vec<Point>> = polys
        .iter()
        .map(|p| p.iter().map(|&[x, y]| [y, x]).collect())
        .collect();
    let mut seams = Vec::new();
    let mut add = |side: SeamSide, (at, e): (Vec<f64>, Vec<f64>)| {
        for (a, size) in steps_in(&at, &e) {
            seams.push(Seam { side, at: a, size });
        }
    };
    add(SeamSide::Left, profile(polys, b.min_y, b.max_y, false));
    add(SeamSide::Right, profile(polys, b.min_y, b.max_y, true));
    add(SeamSide::Top, profile(&cols, b.min_x, b.max_x, false));
    add(SeamSide::Bottom, profile(&cols, b.min_x, b.max_x, true));
    seams
}
