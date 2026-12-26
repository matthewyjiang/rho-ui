//! Iso-contours of a sampled scalar field (marching squares), assembled into closed loops,
//! simplified, and serialized as compact SVG paths. Matches Open Bot Avatar's contour.ts.

use crate::color::js_round;
use crate::path::Point;

pub struct Field<'a> {
    pub values: &'a [f64],
    pub nx: usize,
    pub ny: usize,
    pub x0: f64,
    pub y0: f64,
    pub step: f64,
}

pub const RUN: usize = 8;

pub fn runs_of(nx: usize) -> usize {
    (nx - 1).div_ceil(RUN)
}

pub struct RunRange {
    pub min: Vec<f64>,
    pub max: Vec<f64>,
}

pub fn run_range(values: &[f64], nx: usize, ny: usize) -> RunRange {
    let runs = runs_of(nx);
    let mut lo = vec![0.0; runs * ny];
    let mut hi = vec![0.0; runs * ny];
    for j in 0..ny {
        for r in 0..runs {
            let mut a = f64::INFINITY;
            let mut b = f64::NEG_INFINITY;
            let start = j * nx + r * RUN;
            let end = j * nx + (nx - 1).min((r + 1) * RUN);
            for &v in &values[start..=end] {
                if v < a {
                    a = v;
                }
                if v > b {
                    b = v;
                }
            }
            lo[j * runs + r] = a;
            hi[j * runs + r] = b;
        }
    }
    let len = runs * ny.saturating_sub(1);
    let mut min = vec![0.0; len];
    let mut max = vec![0.0; len];
    for k in 0..len {
        min[k] = lo[k].min(lo[k + runs]);
        max[k] = hi[k].max(hi[k + runs]);
    }
    RunRange { min, max }
}

fn trace(field: &Field<'_>, level: f64, flat: Option<&[u8]>) -> (Vec<f64>, Vec<usize>) {
    let Field {
        values,
        nx,
        ny,
        x0,
        y0,
        step,
    } = *field;
    let total_edges = 2 * nx * ny;
    let mut link_a = vec![-1i32; total_edges];
    let mut link_b = vec![-1i32; total_edges];
    let mut passed = vec![0u8; total_edges];
    let mut order: Vec<usize> = Vec::with_capacity(256);

    let mut join = |p: usize, q: usize| {
        if link_a[p] < 0 {
            order.push(p);
            link_a[p] = q as i32;
        } else {
            link_b[p] = q as i32;
        }
    };
    let mut link = |p: usize, q: usize| {
        join(p, q);
        join(q, p);
    };

    let runs = runs_of(nx);
    for j in 0..ny.saturating_sub(1) {
        let row = j * nx;
        for r in 0..runs {
            if let Some(f) = flat
                && f[j * runs + r] != 0
            {
                continue;
            }
            let mut i = r * RUN;
            let end = (nx - 1).min(i + RUN);
            let mut tl = values[row + i] - level >= 0.0;
            let mut bl = values[row + nx + i] - level >= 0.0;
            while i < end {
                let tr = values[row + i + 1] - level >= 0.0;
                let br = values[row + nx + i + 1] - level >= 0.0;
                if tl != tr || tr != br || br != bl {
                    let top = 2 * (row + i);
                    let bottom = 2 * (row + nx + i);
                    let left = top + 1;
                    let right = top + 3;
                    if tl == br && tr == bl {
                        let center = ((values[row + i] - level)
                            + (values[row + i + 1] - level)
                            + (values[row + nx + i + 1] - level)
                            + (values[row + nx + i] - level))
                            / 4.0
                            >= 0.0;
                        if tl == center {
                            link(top, right);
                            link(bottom, left);
                        } else {
                            link(left, top);
                            link(right, bottom);
                        }
                    } else if tl != tr {
                        let target = if tr != br {
                            right
                        } else if br != bl {
                            bottom
                        } else {
                            left
                        };
                        link(top, target);
                    } else if tr != br {
                        let target = if br != bl { bottom } else { left };
                        link(right, target);
                    } else {
                        link(bottom, left);
                    }
                }
                tl = tr;
                bl = br;
                i += 1;
            }
        }
    }

    let mut xy = Vec::with_capacity(2 * order.len());
    let mut ends = Vec::with_capacity(16);
    for &start_edge in &order {
        if passed[start_edge] != 0 {
            continue;
        }
        let mut prev: i32 = -1;
        let mut cur = start_edge;
        while passed[cur] == 0 {
            passed[cur] = 1;
            let idx = cur >> 1;
            let i = idx % nx;
            let j = (idx - i) / nx;
            let v = values[idx] - level;
            if (cur & 1) != 0 {
                let t = v / (v - (values[idx + nx] - level));
                xy.push(x0 + i as f64 * step);
                xy.push(y0 + (j as f64 + t) * step);
            } else {
                let t = v / (v - (values[idx + 1] - level));
                xy.push(x0 + (i as f64 + t) * step);
                xy.push(y0 + j as f64 * step);
            }
            let mut next = link_a[cur];
            if next == prev || (next >= 0 && passed[next as usize] != 0) {
                next = link_b[cur];
                if next < 0 || next == prev || passed[next as usize] != 0 {
                    break;
                }
            }
            prev = cur as i32;
            cur = next as usize;
        }
        ends.push(xy.len());
    }
    (xy, ends)
}

fn points_of(xy: &[f64], start: usize, end: usize, keep: Option<&[u8]>) -> Vec<Point> {
    let mut loop_pts = Vec::new();
    let mut k = start;
    while k < end {
        if keep.is_none_or(|kp| kp[(k - start) >> 1] != 0) {
            loop_pts.push([xy[k], xy[k + 1]]);
        }
        k += 2;
    }
    loop_pts
}

pub fn contour_loops(field: &Field<'_>, level: f64, flat: Option<&[u8]>) -> Vec<Vec<Point>> {
    let (xy, ends) = trace(field, level, flat);
    let mut loops = Vec::new();
    let mut start = 0;
    for end in ends {
        if end - start >= 6 {
            loops.push(points_of(&xy, start, end, None));
        }
        start = end;
    }
    loops
}

pub fn contour_outlines(
    field: &Field<'_>,
    level: f64,
    tolerance: f64,
    flat: Option<&[u8]>,
) -> Vec<Vec<Point>> {
    let (xy, ends) = trace(field, level, flat);
    let mut loops = Vec::new();
    let mut start = 0;
    for end in ends {
        let points = (end - start) >> 1;
        if points >= 3 {
            if points <= 8 {
                loops.push(points_of(&xy, start, end, None));
            } else {
                let keep = simplify(&xy, start, points, tolerance);
                let kept: usize = keep.iter().map(|&v| v as usize).sum();
                if kept >= 3 {
                    loops.push(points_of(&xy, start, end, Some(&keep)));
                }
            }
        }
        start = end;
    }
    loops
}

const CLEAR: f64 = 1e-9;

fn simplify(xy: &[f64], start: usize, n: usize, tolerance: f64) -> Vec<u8> {
    let mut keep = vec![0u8; n];
    let x0 = xy[start];
    let y0 = xy[start + 1];
    let mut far = 0usize;
    let mut top = -1.0f64;
    let mut next = -1.0f64;
    for k in 1..n {
        let dx = xy[start + 2 * k] - x0;
        let dy = xy[start + 2 * k + 1] - y0;
        let d = dx * dx + dy * dy;
        if d > top {
            next = top;
            top = d;
            far = k;
        } else if d > next {
            next = d;
        }
    }
    if next >= top * (1.0 - CLEAR) {
        let mut best = -1.0f64;
        far = 0;
        for k in 1..n {
            let d = (xy[start + 2 * k] - x0).hypot(xy[start + 2 * k + 1] - y0);
            if d > best {
                best = d;
                far = k;
            }
        }
    }
    keep[0] = 1;
    keep[far] = 1;
    let mut chains: Vec<usize> = vec![0, far, far, n];
    while let (Some(e), Some(s)) = (chains.pop(), chains.pop()) {
        let ax = xy[start + 2 * s];
        let ay = xy[start + 2 * s + 1];
        let em = e % n;
        let dx = xy[start + 2 * em] - ax;
        let dy = xy[start + 2 * em + 1] - ay;
        let mut idx: i32 = -1;
        let mut lead = -1.0f64;
        let mut second = -1.0f64;
        for k in (s + 1)..e {
            let d = (dx * (ay - xy[start + 2 * k + 1]) - dy * (ax - xy[start + 2 * k])).abs();
            if d > lead {
                second = lead;
                lead = d;
                idx = k as i32;
            } else if d > second {
                second = d;
            }
        }
        let bar = tolerance * (dx * dx + dy * dy).sqrt();
        if lead <= bar * (1.0 - CLEAR) && bar > 0.0 {
            idx = -1;
        } else if !(lead > bar * (1.0 + CLEAR) && second < lead * (1.0 - CLEAR)) {
            let len = dx.hypot(dy);
            let mut max = tolerance;
            idx = -1;
            for k in (s + 1)..e {
                let px = xy[start + 2 * k];
                let py = xy[start + 2 * k + 1];
                let d = if len == 0.0 {
                    (px - ax).hypot(py - ay)
                } else {
                    (dx * (ay - py) - dy * (ax - px)).abs() / len
                };
                if d > max {
                    max = d;
                    idx = k as i32;
                }
            }
        }
        if idx >= 0 {
            let iu = idx as usize;
            keep[iu] = 1;
            chains.push(s);
            chains.push(iu);
            chains.push(iu);
            chains.push(e);
        }
    }
    keep
}

pub fn simplify_loop(loop_pts: &[Point], tolerance: f64) -> Vec<Point> {
    if loop_pts.len() <= 8 {
        return loop_pts.to_vec();
    }
    let mut xy = vec![0.0; 2 * loop_pts.len()];
    for (k, &[x, y]) in loop_pts.iter().enumerate() {
        xy[2 * k] = x;
        xy[2 * k + 1] = y;
    }
    let keep = simplify(&xy, 0, loop_pts.len(), tolerance);
    loop_pts
        .iter()
        .enumerate()
        .filter_map(|(k, &p)| if keep[k] != 0 { Some(p) } else { None })
        .collect()
}

pub fn simplified_loop(xy: &[f64], n: usize, tolerance: f64) -> Vec<Point> {
    if n <= 8 {
        points_of(xy, 0, 2 * n, None)
    } else {
        let keep = simplify(xy, 0, n, tolerance);
        points_of(xy, 0, 2 * n, Some(&keep))
    }
}

const UNIT: f64 = 100.0;
const CORNER: f64 = 0.6;
const SAG: f64 = 0.1;

/// Append a hundredths-grid value as its shortest decimal text; returns whether it has a '.'.
fn write_grid_num(d: &mut String, k: f64) -> bool {
    use std::fmt::Write;
    let ki = k as i64;
    let a = ki.unsigned_abs();
    let whole = a / 100;
    let frac = a % 100;
    if ki < 0 {
        d.push('-');
    }
    if whole != 0 || frac == 0 {
        let _ = write!(d, "{whole}");
    }
    if frac == 0 {
        return false;
    }
    d.push('.');
    if frac % 10 == 0 {
        d.push(char::from(b'0' + (frac / 10) as u8));
    } else {
        d.push(char::from(b'0' + (frac / 10) as u8));
        d.push(char::from(b'0' + (frac % 10) as u8));
    }
    true
}

/// `last` is `None` after a command letter, else whether the previous number had a '.'.
fn emit_pair(d: &mut String, cmd: &mut char, last: &mut Option<bool>, c: char, x: f64, y: f64) {
    if c != *cmd {
        d.push(c);
        *cmd = c;
        *last = None;
    }
    for val in [x, y] {
        let ki = val as i64;
        let a = ki.unsigned_abs();
        let starts_dot = ki >= 0 && a / 100 == 0 && a % 100 != 0;
        if let Some(last_dot) = *last
            && ki >= 0
            && !(starts_dot && last_dot)
        {
            d.push(' ');
        }
        *last = Some(write_grid_num(d, val));
    }
}

pub fn loops_to_path(loops: &[Vec<Point>]) -> String {
    let tan_corner = CORNER.tan();
    let mut d = String::new();
    let mut cmd = '\0';
    let mut last: Option<bool> = None;

    for lp in loops {
        let n = lp.len();
        if n == 0 {
            continue;
        }
        let mut v = vec![0.0; 2 * n];
        let mut corner = vec![0u8; n];
        for k in 0..n {
            let p = lp[k];
            let a = lp[(k + n - 1) % n];
            let b = lp[(k + 1) % n];
            v[2 * k] = 2.0 * js_round(p[0] * UNIT / 2.0);
            v[2 * k + 1] = 2.0 * js_round(p[1] * UNIT / 2.0);
            let cross = (p[0] - a[0]) * (b[1] - p[1]) - (p[1] - a[1]) * (b[0] - p[0]);
            let dot = (p[0] - a[0]) * (b[0] - p[0]) + (p[1] - a[1]) * (b[1] - p[1]);
            let turn = cross.abs();
            let steep = dot * tan_corner;
            let is_sharp = if dot > 0.0 {
                turn > steep * (1.0 + CLEAR)
                    || (turn >= steep * (1.0 - CLEAR) && cross.atan2(dot).abs() > CORNER)
            } else {
                cross.atan2(dot).abs() > CORNER
            };
            if is_sharp {
                corner[k] = 1;
                continue;
            }
            let chord = (4.0 * SAG).powi(2) * ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2));
            corner[k] = if turn * turn > chord * (1.0 + CLEAR)
                || (turn * turn >= chord * (1.0 - CLEAR)
                    && turn > 4.0 * SAG * (b[0] - a[0]).hypot(b[1] - a[1]))
            {
                1
            } else {
                0
            };
        }
        let mut cx = (v[0] + v[2 * (1 % n)]) / 2.0;
        let mut cy = (v[1] + v[2 * (1 % n) + 1]) / 2.0;
        emit_pair(&mut d, &mut cmd, &mut last, 'M', cx, cy);
        let mut smooth = false;
        for k in 1..=n {
            let at = 2 * (k % n);
            let after = 2 * ((k + 1) % n);
            let px = v[at];
            let py = v[at + 1];
            let mx = (px + v[after]) / 2.0;
            let my = (py + v[after + 1]) / 2.0;
            if corner[k % n] != 0 {
                emit_pair(&mut d, &mut cmd, &mut last, 'l', px - cx, py - cy);
                cx = px;
                cy = py;
                if k < n && corner[(k + 1) % n] == 0 {
                    emit_pair(&mut d, &mut cmd, &mut last, 'l', mx - cx, my - cy);
                    cx = mx;
                    cy = my;
                }
                smooth = false;
            } else {
                if smooth {
                    emit_pair(&mut d, &mut cmd, &mut last, 't', mx - cx, my - cy);
                } else {
                    emit_pair(&mut d, &mut cmd, &mut last, 'q', px - cx, py - cy);
                    emit_pair(&mut d, &mut cmd, &mut last, 'q', mx - cx, my - cy);
                }
                cx = mx;
                cy = my;
                smooth = true;
            }
        }
        d.push('Z');
        cmd = 'Z';
        last = None;
    }
    d
}
