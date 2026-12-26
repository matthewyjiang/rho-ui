//! Ribbons and marks geometry in viewBox units. Matches Open Bot Avatar's effects.ts.

use crate::color::{fmt_num, js_round};
use crate::marks::{MarkContext, MarkPart, PoseMark, sanitize_mark_parts};
use crate::motion::noise;
use crate::path::{Bounds, Point};
use crate::types::Box2D;

const DESIGN: f64 = 228.541;
const BODY: f64 = 80.0;
const UNIT: f64 = BODY / DESIGN;
const RIM_MARGIN: f64 = 2.0;
const RING: f64 = 38.8 * (116.0 / 114.2705);
const RIM_STEPS: usize = 180;
const RIM_FANS: usize = 180;

const HOOP_TILT: f64 = 0.386;
const HOOP_ROLL: f64 = 0.157;
const HOOP_JITTER: f64 = 0.24;
const HOOP_TILT_JITTER: f64 = 0.08;
const LADDER: f64 = 38.0;
const ARC: [f64; 2] = [2.2, 3.4];
const FOLLOW: [f64; 2] = [0.74, 0.94];
const DRIFT: [f64; 2] = [0.5, 1.1];
const WIDEN: f64 = 2.5;
const START: f64 = 0.18;

const SIZE_FEW: [f64; 2] = [8.0, 10.5];
const SIZE_FOUR: [f64; 2] = [6.6, 8.6];
const SIZE_MANY: [f64; 2] = [5.6, 7.4];
const WORK_LANES: [f64; 2] = [3.0, 5.0];
const BRUSH: f64 = 1.7 * 1.98;
const FAR: f64 = 0.72;
const GROW_S: f64 = 0.34;
const STAGGER: [f64; 2] = [0.055, 0.105];
const SWEEP_RATE: [f64; 2] = [6.3, 15.0];
const SWEEP_LONGEST: f64 = 4.0;
pub const LANES: usize = 3;
pub const HOOPS: usize = 3;
const SAMPLES: usize = 24;
const STRETCH: usize = 6;
const SLIVER: f64 = 0.02;
const CAP: usize = 7;

const MARK_FROM: f64 = 0.45;

#[inline]
fn smooth(u: f64) -> f64 {
    let x = u.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[inline]
fn mix_range(range: [f64; 2], u: f64) -> f64 {
    range[0] + (range[1] - range[0]) * u
}

fn size_for(count: usize) -> [f64; 2] {
    if count <= 3 {
        SIZE_FEW
    } else if count == 4 {
        SIZE_FOUR
    } else {
        SIZE_MANY
    }
}

#[derive(Debug, Clone)]
pub struct RibbonPiece {
    pub d: String,
    pub points: Vec<[f64; 2]>,
    pub front: bool,
    pub box_: Box2D,
    pub ribbon: usize,
    pub along: [f64; 2],
    pub from: [f64; 2],
    pub to: [f64; 2],
}

#[derive(Debug, Clone)]
pub struct Rim {
    pub cx: f64,
    pub cy: f64,
    pub max: f64,
    // Fan-indexed edges about (orig_cx, orig_cy)
    orig_cx: f64,
    orig_cy: f64,
    e: Vec<f64>,
    start: Vec<usize>,
    items: Vec<usize>,
    count: usize,
}

impl Rim {
    pub fn at(&self, a: f64) -> f64 {
        let ux = a.cos();
        let uy = a.sin();
        let turns = uy.atan2(ux) / std::f64::consts::PI;
        let fan_f = ((turns - turns.floor()) * RIM_FANS as f64).floor();
        let known = fan_f.is_finite() && fan_f >= 0.0 && (fan_f as usize) < RIM_FANS;
        let (begin, end) = if known {
            let f = fan_f as usize;
            (self.start[f], self.start[f + 1])
        } else {
            (0, self.count)
        };
        let mut far = 0.0f64;
        for n in begin..end {
            let at = if known { self.items[n] } else { 4 * n };
            let x1 = self.e[at];
            let y1 = self.e[at + 1];
            let ex = self.e[at + 2];
            let ey = self.e[at + 3];
            let den = ux * ey - uy * ex;
            if den.abs() < 1e-12 {
                continue;
            }
            let t = ((x1 - self.orig_cx) * ey - (y1 - self.orig_cy) * ex) / den;
            let s = ((x1 - self.orig_cx) * uy - (y1 - self.orig_cy) * ux) / den;
            if (0.0..=1.0).contains(&s) {
                far = far.max(t.abs());
            }
        }
        far
    }
}

pub fn rim_of(outlines: &[Vec<Vec<Point>>], cx: f64, cy: f64) -> Rim {
    let mut count = 0usize;
    for outline in outlines {
        for poly in outline {
            count += poly.len();
        }
    }
    let mut e = vec![0.0; 4 * count];
    let mut first = vec![0usize; count];
    let mut more = vec![0usize; count];
    let mut start = vec![0usize; RIM_FANS + 1];
    let mut k = 0usize;
    for outline in outlines {
        for poly in outline {
            let len = poly.len();
            for i in 0..len {
                let p = poly[i];
                let q = poly[(i + 1) % len];
                e[4 * k] = p[0];
                e[4 * k + 1] = p[1];
                e[4 * k + 2] = q[0] - p[0];
                e[4 * k + 3] = q[1] - p[1];
                let px = p[0] - cx;
                let py = p[1] - cy;
                let qx = q[0] - cx;
                let qy = q[1] - cy;
                let from = py.atan2(px);
                let turn = (px * qy - py * qx).atan2(px * qx + py * qy);
                let near = px * px + py * py < 1e-6
                    || qx * qx + qy * qy < 1e-6
                    || turn.abs() > std::f64::consts::PI - 0.1;
                let lo = ((from.min(from + turn) / std::f64::consts::PI) * RIM_FANS as f64).floor()
                    as isize
                    - 1;
                let hi = ((from.max(from + turn) / std::f64::consts::PI) * RIM_FANS as f64).floor()
                    as isize
                    + 1;
                let rf = RIM_FANS as isize;
                first[k] = if near {
                    0
                } else {
                    (((lo % rf) + rf) % rf) as usize
                };
                more[k] = if near || !(hi - lo < rf) {
                    RIM_FANS - 1
                } else {
                    (hi - lo) as usize
                };
                for f in 0..=more[k] {
                    start[((first[k] + f) % RIM_FANS) + 1] += 1;
                }
                k += 1;
            }
        }
    }
    for f in 0..RIM_FANS {
        start[f + 1] += start[f];
    }
    let mut items = vec![0usize; start[RIM_FANS]];
    let mut next = start[0..RIM_FANS].to_vec();
    for k in 0..count {
        for f in 0..=more[k] {
            let bucket = (first[k] + f) % RIM_FANS;
            items[next[bucket]] = 4 * k;
            next[bucket] += 1;
        }
    }

    let mut rim = Rim {
        cx,
        cy,
        max: 0.0,
        orig_cx: cx,
        orig_cy: cy,
        e,
        start,
        items,
        count,
    };
    let mut best = 0.0f64;
    for k in 0..RIM_STEPS {
        best = best.max(rim.at((k as f64 * std::f64::consts::PI) / RIM_STEPS as f64));
    }
    rim.max = best * 1.02;
    rim
}

fn hoop_rolls(seed: u32) -> [f64; HOOPS] {
    [0, 1, 2].map(|i| {
        HOOP_ROLL
            + (i as f64 * std::f64::consts::PI) / HOOPS as f64
            + (noise(seed, 450 + i as i32) - 0.5) * HOOP_JITTER
    })
}

#[derive(Debug, Clone, Copy)]
pub struct RibbonReach {
    pub radius: f64,
    pub width: f64,
    pub band: f64,
}

pub fn ribbon_reach(rim_max: Option<f64>) -> RibbonReach {
    let width = SIZE_FEW[1] * BRUSH * UNIT;
    let ring = match rim_max {
        Some(m) => m + RIM_MARGIN,
        None => RING,
    };
    RibbonReach {
        radius: ring + (LADDER + WIDEN * SWEEP_LONGEST) * UNIT,
        width,
        band: width / 2.0,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn ribbon_pieces(
    b: Bounds,
    presence: f64,
    seed: u32,
    _time: f64,
    sweep: f64,
    cage: f64,
    rim: Option<&Rim>,
    need_path: bool,
) -> Vec<RibbonPiece> {
    let k = presence.clamp(0.0, 1.0);
    let more = if cage >= 0.5 { 1.0 } else { 0.0 };
    if k <= 0.01 {
        return Vec::new();
    }
    let (cx, cy) = match rim {
        Some(r) => (r.cx, r.cy),
        None => ((b.min_x + b.max_x) / 2.0, (b.min_y + b.max_y) / 2.0),
    };
    let rolls = hoop_rolls(seed);
    let cage_ring = if more > 0.0 {
        if let Some(r) = rim {
            rolls
                .iter()
                .map(|&ang| r.at(ang))
                .fold(f64::NEG_INFINITY, f64::max)
                + RIM_MARGIN
        } else {
            RING
        }
    } else {
        RING
    };
    let unit = UNIT;
    let dir = if sweep < 0.0 { -1.0 } else { 1.0 };
    let since = sweep.abs() / mix_range(SWEEP_RATE, more);
    let uniform_samples: Vec<f64> = (0..=SAMPLES).map(|j| j as f64 / SAMPLES as f64).collect();
    let mut pieces = Vec::new();
    let hoop_count = if more > 0.0 { HOOPS } else { 1 };

    for i in 0..hoop_count {
        let hoop_roll = rolls[i];
        let hoop_tilt = HOOP_TILT + (noise(seed, 460 + i as i32) - 0.5) * HOOP_TILT_JITTER;
        let ring = if more > 0.0 {
            cage_ring
        } else if let Some(r) = rim {
            r.at(hoop_roll) + RIM_MARGIN
        } else {
            RING
        };
        let lanes = if i != 0 || more > 0.0 {
            LANES
        } else {
            js_round(mix_range(WORK_LANES, noise(seed, 47))) as usize
        };

        for l in 0..lanes {
            let n = |m: i32| noise(seed, 500 + ((i * LANES + l) as i32) * 11 + m);
            let order = if more > 0.0 { l * HOOPS + i } else { l };
            let at = order as f64 * mix_range(STAGGER, n(7));
            let life = since - at;
            if life <= 0.0 {
                continue;
            }
            let before = if since > 0.0 {
                sweep.abs() * (at / since)
            } else {
                0.0
            };
            let roll = hoop_roll;
            let tilt = hoop_tilt;
            let flat = tilt.sin();
            let depth = tilt.cos();
            let cr = roll.cos();
            let sr = roll.sin();
            let r = ring
                + (l as f64 * LADDER * unit) / (lanes - 1) as f64
                + mix_range([0.0, WIDEN], n(2)) * unit * life;
            let travel =
                (sweep.abs() - before) * mix_range(FOLLOW, n(3)) + mix_range(DRIFT, n(4)) * life;
            let head = dir * (before + travel - START * n(5));
            let ret = 1.0 - (k * 1.25).clamp(0.0, 1.0);
            let length = mix_range(ARC, n(6)).min(travel) * (1.0 - ret * ret * (3.0 - 2.0 * ret));
            if length <= 0.02 {
                continue;
            }
            let size =
                mix_range(size_for(lanes), n(8)) * (1.0 - more) + mix_range(SIZE_MANY, n(8)) * more;
            let near_head = (head.cos() * depth).clamp(0.0, 1.0);
            let mut full = size
                * BRUSH
                * unit
                * (FAR + (1.0 - FAR) * near_head)
                * smooth(life / GROW_S)
                * (1.0 - 0.72 * ret * ret);
            let lam_at = |u: f64| head - dir * length * (1.0 - u);
            let along = |lam: f64| 1.0 - (head - lam) / (dir * length);
            let sliver = SLIVER / length;

            let mut ss = uniform_samples.clone();
            let mut sorted_needed = false;
            let lo = head.min(head - dir * length);
            let hi = head.max(head - dir * length);
            let mut side =
                ((lo - std::f64::consts::FRAC_PI_2) / std::f64::consts::PI).ceil() as i64;
            while std::f64::consts::FRAC_PI_2 + side as f64 * std::f64::consts::PI < hi {
                let u = along(std::f64::consts::FRAC_PI_2 + side as f64 * std::f64::consts::PI);
                for d in [-sliver, 0.0, sliver] {
                    if u + d > 0.0 && u + d < 1.0 {
                        ss.push(u + d);
                        sorted_needed = true;
                    }
                }
                side += 1;
            }
            if sorted_needed {
                ss.sort_by(|x, y| x.total_cmp(y));
            }
            let near: Vec<bool> = ss
                .iter()
                .map(|&u| (lam_at(u) + dir * 1e-6).cos() > 0.0)
                .collect();

            let mut mid: Vec<[f64; 2]> = Vec::with_capacity(ss.len());
            let mut halfs: Vec<f64> = Vec::with_capacity(ss.len());
            let mut norm: Vec<[f64; 2]> = Vec::with_capacity(ss.len());
            let mut bend: Vec<f64> = Vec::with_capacity(ss.len());
            for &u in &ss {
                let lam = lam_at(u);
                let sn = lam.sin();
                let c = lam.cos();
                let nx = sn * flat;
                let ny = -c;
                let nl = {
                    let h = nx.hypot(ny);
                    if h == 0.0 { 1.0 } else { h }
                };
                let ux = nx / nl;
                let uy = ny / nl;
                let y = ny * flat;
                mid.push([cx + r * (sn * cr - y * sr), cy + r * (sn * sr + y * cr)]);
                norm.push([ux * cr - uy * sr, ux * sr + uy * cr]);
                halfs.push(0.5 + 0.5 * u);
                bend.push((r * (c * c + flat * flat * sn * sn).powf(1.5)) / flat);
            }
            let last = ss.len() - 1;
            let mut on_screen = 0.0;
            for j in 1..=last {
                on_screen += (mid[j][0] - mid[j - 1][0]).hypot(mid[j][1] - mid[j - 1][1]);
            }
            full = full.min(0.34 * on_screen);
            for j in 0..=last {
                halfs[j] = (halfs[j] * (full / 2.0)).min(0.9 * bend[j]);
            }
            let side_pt = |j: usize, sign: f64| -> [f64; 2] {
                [
                    mid[j][0] + sign * norm[j][0] * halfs[j],
                    mid[j][1] + sign * norm[j][1] * halfs[j],
                ]
            };
            let cap = |j: usize, ahead: bool| -> Vec<[f64; 2]> {
                let o = if ahead { mid[j - 1] } else { mid[j + 1] };
                let mut tx = if ahead {
                    mid[j][0] - o[0]
                } else {
                    o[0] - mid[j][0]
                };
                let mut ty = if ahead {
                    mid[j][1] - o[1]
                } else {
                    o[1] - mid[j][1]
                };
                let tl = {
                    let h = tx.hypot(ty);
                    if h == 0.0 { 1.0 } else { h }
                };
                tx /= tl;
                ty /= tl;
                let [nx, ny] = norm[j];
                let h = halfs[j];
                let mut out = Vec::with_capacity(CAP - 1);
                for c in 1..CAP {
                    let t = (std::f64::consts::PI * c as f64) / CAP as f64;
                    let e = if ahead { t.cos() } else { -t.cos() };
                    let g = if ahead { t.sin() } else { -t.sin() };
                    out.push([
                        mid[j][0] + (nx * e + tx * g) * h,
                        mid[j][1] + (ny * e + ty * g) * h,
                    ]);
                }
                out
            };

            let mut from = 0usize;
            for j in 1..=last {
                let turns = j < last && near[j] != near[from];
                if j < last && !turns && j - from < STRETCH {
                    continue;
                }
                let to = j;
                let behind = !near[from];
                let end = if to < last && (!turns || behind) {
                    to + 1
                } else {
                    to
                };
                let start = if from > 0 && behind && near[from - 1] {
                    from - 1
                } else {
                    from
                };
                let mut pts = Vec::new();
                for q in start..=end {
                    pts.push(side_pt(q, 1.0));
                }
                if end == last {
                    pts.extend(cap(last, true));
                }
                for q in (start..=end).rev() {
                    pts.push(side_pt(q, -1.0));
                }
                if start == 0 {
                    pts.extend(cap(0, false));
                }
                let mut min_x = f64::INFINITY;
                let mut max_x = f64::NEG_INFINITY;
                let mut min_y = f64::INFINITY;
                let mut max_y = f64::NEG_INFINITY;
                for &[px, py] in &pts {
                    if px < min_x {
                        min_x = px;
                    }
                    if px > max_x {
                        max_x = px;
                    }
                    if py < min_y {
                        min_y = py;
                    }
                    if py > max_y {
                        max_y = py;
                    }
                }
                let d = if need_path {
                    let mut s = String::with_capacity(pts.len() * 12);
                    for (idx, p) in pts.iter().enumerate() {
                        s.push(if idx == 0 { 'M' } else { 'L' });
                        s.push_str(&fmt_num(p[0]));
                        s.push(' ');
                        s.push_str(&fmt_num(p[1]));
                    }
                    s.push('Z');
                    s
                } else {
                    String::new()
                };
                pieces.push(RibbonPiece {
                    d,
                    points: pts,
                    front: near[from],
                    box_: Box2D {
                        x: min_x,
                        y: min_y,
                        w: max_x - min_x,
                        h: max_y - min_y,
                    },
                    ribbon: i * LANES + l,
                    along: [ss[from], ss[to]],
                    from: mid[from],
                    to: mid[to],
                });
                from = j;
            }
        }
    }
    pieces
}

fn grown(weight: f64) -> f64 {
    smooth((weight.clamp(0.0, 1.0) - MARK_FROM) / (1.0 - MARK_FROM))
}

fn mark_unit(b: Bounds) -> f64 {
    (b.max_x - b.min_x).min(b.max_y - b.min_y).clamp(34.0, 78.0)
}

pub fn mark_parts(
    b: Bounds,
    marks: &[PoseMark],
    seed: u32,
    time: f64,
    still: bool,
) -> Vec<MarkPart> {
    let cx = (b.min_x + b.max_x) / 2.0;
    let cy = (b.min_y + b.max_y) / 2.0;
    let ctx = MarkContext {
        unit: mark_unit(b),
        time: if still {
            0.0
        } else {
            time + noise(seed, 9) * 10.0
        },
        still,
    };
    let mut out = Vec::new();
    for pm in marks {
        let g = grown(pm.weight);
        if !(g > 0.0) {
            continue;
        }
        for part in sanitize_mark_parts(pm.mark.parts(ctx)) {
            out.push(MarkPart {
                x: cx + part.x * g,
                y: cy + part.y * g,
                scale: part.scale * g,
                ..part
            });
        }
    }
    out
}

pub fn body_scale(marks: &[PoseMark]) -> f64 {
    let left = |weight: f64| 1.0 - smooth(weight.clamp(0.0, 1.0) / 0.55);
    let total: f64 = marks.iter().map(|m| m.weight).sum();
    let scale = left(total);
    if marks.iter().any(|m| grown(m.weight) > 0.0) {
        scale
    } else {
        scale.max(left(MARK_FROM))
    }
}
