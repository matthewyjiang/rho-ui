//! Restricted SVG path geometry: parser, normalizer, flattener, and winding/edge-band queries.
//! Matches Open Bot Avatar's path.ts.

use crate::color::fmt_num;
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum Segment {
    M {
        x: f64,
        y: f64,
    },
    L {
        x: f64,
        y: f64,
    },
    C {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        x: f64,
        y: f64,
    },
    Q {
        x1: f64,
        y1: f64,
        x: f64,
        y: f64,
    },
    A {
        rx: f64,
        ry: f64,
        rot: f64,
        large: u8,
        sweep: u8,
        x: f64,
        y: f64,
    },
    Z,
}

pub type Point = [f64; 2];

pub const PATH_MAX_CHARS: usize = 6000;
pub const PATH_MAX_SEGMENTS: usize = 400;
pub const PATH_MAX_SUBPATHS: usize = 16;
pub const PATH_COORD_MIN: f64 = -20.0;
pub const PATH_COORD_MAX: f64 = 120.0;

/// Largest gap, viewBox units, between a curve and the polygon that stands for it.
pub const FLATNESS: f64 = 0.02;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathError(pub String);

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PathError {}

#[derive(Debug, Clone)]
enum Token {
    Cmd(char),
    Num(f64),
}

fn is_cmd_byte(b: u8) -> bool {
    matches!(
        b,
        b'M' | b'm'
            | b'L'
            | b'l'
            | b'H'
            | b'h'
            | b'V'
            | b'v'
            | b'C'
            | b'c'
            | b'S'
            | b's'
            | b'Q'
            | b'q'
            | b'T'
            | b't'
            | b'A'
            | b'a'
            | b'Z'
            | b'z'
    )
}

fn tokenize(d: &str) -> Result<Vec<Token>, PathError> {
    for ch in d.chars() {
        let ok = ch.is_ascii_digit()
            || matches!(
                ch,
                'M' | 'm'
                    | 'L'
                    | 'l'
                    | 'H'
                    | 'h'
                    | 'V'
                    | 'v'
                    | 'C'
                    | 'c'
                    | 'S'
                    | 's'
                    | 'Q'
                    | 'q'
                    | 'T'
                    | 't'
                    | 'A'
                    | 'a'
                    | 'Z'
                    | 'z'
                    | '.'
                    | ','
                    | 'e'
                    | 'E'
                    | '+'
                    | '-'
            )
            || ch.is_whitespace();
        if !ok {
            return Err(PathError(format!(
                "unsupported character {:?} (allowed commands: M L H V C S Q T A Z)",
                ch.to_string()
            )));
        }
    }

    let bytes = d.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut tokens = Vec::new();
    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() || b == b',' {
            i += 1;
            continue;
        }
        if is_cmd_byte(b) {
            tokens.push(Token::Cmd(b as char));
            i += 1;
            continue;
        }
        // Match JS regex: [+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?
        let start = i;
        if i < len && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let digit_start = i;
        while i < len && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let has_int_digits = i > digit_start;
        let mut has_frac_digits = false;
        if i < len && bytes[i] == b'.' {
            i += 1;
            let frac_start = i;
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            has_frac_digits = i > frac_start;
        }
        if !has_int_digits && !has_frac_digits {
            let end = (start + 12).min(len);
            return Err(PathError(format!(
                "cannot parse path near {:?}",
                &d[start..end]
            )));
        }
        // Optional exponent
        if i < len && (bytes[i] == b'e' || bytes[i] == b'E') {
            let exp_pos = i;
            i += 1;
            if i < len && (bytes[i] == b'+' || bytes[i] == b'-') {
                i += 1;
            }
            let exp_digit_start = i;
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i == exp_digit_start {
                // Backtrack: not a valid exponent
                i = exp_pos;
            }
        }
        let num_str = &d[start..i];
        let val: f64 = num_str.parse().map_err(|_| {
            let end = (start + 12).min(len);
            PathError(format!("cannot parse path near {:?}", &d[start..end]))
        })?;
        tokens.push(Token::Num(val));
    }
    Ok(tokens)
}

fn arg_count(up: char) -> Option<usize> {
    match up {
        'M' | 'L' | 'T' => Some(2),
        'H' | 'V' => Some(1),
        'C' => Some(6),
        'S' | 'Q' => Some(4),
        'A' => Some(7),
        'Z' => Some(0),
        _ => None,
    }
}

/// Parse and convert to absolute M/L/C/Q/A/Z segments.
pub fn parse_path(d: &str, bounded: bool) -> Result<Vec<Segment>, PathError> {
    if d.trim().is_empty() {
        return Err(PathError("path is empty".into()));
    }
    if d.len() > PATH_MAX_CHARS {
        return Err(PathError(format!(
            "path longer than {PATH_MAX_CHARS} characters"
        )));
    }
    let tokens = tokenize(d)?;
    let mut out: Vec<Segment> = Vec::new();
    let mut i = 0;
    let (mut cx, mut cy, mut sx, mut sy) = (0.0, 0.0, 0.0, 0.0);
    let mut prev_c: Option<[f64; 2]> = None;
    let mut prev_q: Option<[f64; 2]> = None;
    let mut cmd: Option<char> = None;
    let mut subpaths = 0usize;
    let mut open = false;

    while i < tokens.len() {
        match tokens[i] {
            Token::Cmd(c) => {
                cmd = Some(c);
                i += 1;
                if c == 'Z' || c == 'z' {
                    if !open {
                        return Err(PathError("Z without an open subpath".into()));
                    }
                    out.push(Segment::Z);
                    cx = sx;
                    cy = sy;
                    prev_c = None;
                    prev_q = None;
                    open = false;
                    continue;
                }
            }
            Token::Num(_) => match cmd {
                None => return Err(PathError("path must start with M".into())),
                Some('Z') | Some('z') => return Err(PathError("numbers after Z".into())),
                Some(_) => {}
            },
        }
        let c = cmd.unwrap();
        let up = c.to_ascii_uppercase();
        let rel = c != up;
        if out.is_empty() && up != 'M' {
            return Err(PathError("path must start with M".into()));
        }
        let n = arg_count(up).ok_or_else(|| PathError(format!("unsupported command {c}")))?;
        let mut args = [0.0f64; 7];
        for k in 0..n {
            match tokens.get(i + k) {
                Some(Token::Num(v)) => {
                    if !v.is_finite() {
                        return Err(PathError("non-finite number".into()));
                    }
                    args[k] = *v;
                }
                _ => {
                    return Err(PathError(format!("command {c} expects {n} numbers")));
                }
            }
        }
        i += n;
        let ox = if rel { cx } else { 0.0 };
        let oy = if rel { cy } else { 0.0 };
        let mut next_c: Option<[f64; 2]> = None;
        let mut next_q: Option<[f64; 2]> = None;

        match up {
            'M' => {
                if open {
                    out.push(Segment::Z);
                }
                cx = args[0] + ox;
                cy = args[1] + oy;
                sx = cx;
                sy = cy;
                out.push(Segment::M { x: cx, y: cy });
                subpaths += 1;
                open = true;
                cmd = Some(if rel { 'l' } else { 'L' });
            }
            'L' => {
                cx = args[0] + ox;
                cy = args[1] + oy;
                out.push(Segment::L { x: cx, y: cy });
            }
            'H' => {
                cx = args[0] + ox;
                out.push(Segment::L { x: cx, y: cy });
            }
            'V' => {
                cy = args[0] + oy;
                out.push(Segment::L { x: cx, y: cy });
            }
            'C' => {
                let x1 = args[0] + ox;
                let y1 = args[1] + oy;
                let x2 = args[2] + ox;
                let y2 = args[3] + oy;
                let x = args[4] + ox;
                let y = args[5] + oy;
                out.push(Segment::C {
                    x1,
                    y1,
                    x2,
                    y2,
                    x,
                    y,
                });
                next_c = Some([x2, y2]);
                cx = x;
                cy = y;
            }
            'S' => {
                let (x1, y1) = match prev_c {
                    Some([px, py]) => (2.0 * cx - px, 2.0 * cy - py),
                    None => (cx, cy),
                };
                let x2 = args[0] + ox;
                let y2 = args[1] + oy;
                let x = args[2] + ox;
                let y = args[3] + oy;
                out.push(Segment::C {
                    x1,
                    y1,
                    x2,
                    y2,
                    x,
                    y,
                });
                next_c = Some([x2, y2]);
                cx = x;
                cy = y;
            }
            'Q' => {
                let x1 = args[0] + ox;
                let y1 = args[1] + oy;
                let x = args[2] + ox;
                let y = args[3] + oy;
                out.push(Segment::Q { x1, y1, x, y });
                next_q = Some([x1, y1]);
                cx = x;
                cy = y;
            }
            'T' => {
                let (x1, y1) = match prev_q {
                    Some([px, py]) => (2.0 * cx - px, 2.0 * cy - py),
                    None => (cx, cy),
                };
                let x = args[0] + ox;
                let y = args[1] + oy;
                out.push(Segment::Q { x1, y1, x, y });
                next_q = Some([x1, y1]);
                cx = x;
                cy = y;
            }
            'A' => {
                let rx = args[0];
                let ry = args[1];
                let rot = args[2];
                let la = args[3];
                let sw = args[4];
                if rx < 0.0 || ry < 0.0 {
                    return Err(PathError("arc radii must be non-negative".into()));
                }
                if (la != 0.0 && la != 1.0) || (sw != 0.0 && sw != 1.0) {
                    return Err(PathError(
                        "arc flags must be 0 or 1, written as separate numbers".into(),
                    ));
                }
                cx = args[5] + ox;
                cy = args[6] + oy;
                out.push(Segment::A {
                    rx,
                    ry,
                    rot,
                    large: la as u8,
                    sweep: sw as u8,
                    x: cx,
                    y: cy,
                });
            }
            _ => return Err(PathError(format!("unsupported command {c}"))),
        }
        prev_c = next_c;
        prev_q = next_q;
        if out.len() > PATH_MAX_SEGMENTS {
            return Err(PathError(format!("more than {PATH_MAX_SEGMENTS} segments")));
        }
    }
    if open {
        out.push(Segment::Z);
    }
    if subpaths > PATH_MAX_SUBPATHS {
        return Err(PathError(format!("more than {PATH_MAX_SUBPATHS} subpaths")));
    }
    if bounded {
        let check = |v: f64| -> Result<(), PathError> {
            if !(PATH_COORD_MIN..=PATH_COORD_MAX).contains(&v) {
                Err(PathError(format!(
                    "coordinate {v} far outside the 0..100 viewBox"
                )))
            } else {
                Ok(())
            }
        };
        for s in &out {
            match *s {
                Segment::M { x, y } | Segment::L { x, y } => {
                    check(x)?;
                    check(y)?;
                }
                Segment::C {
                    x1,
                    y1,
                    x2,
                    y2,
                    x,
                    y,
                } => {
                    check(x1)?;
                    check(y1)?;
                    check(x2)?;
                    check(y2)?;
                    check(x)?;
                    check(y)?;
                }
                Segment::Q { x1, y1, x, y } => {
                    check(x1)?;
                    check(y1)?;
                    check(x)?;
                    check(y)?;
                }
                Segment::A { rx, ry, x, y, .. } => {
                    check(rx)?;
                    check(ry)?;
                    check(x)?;
                    check(y)?;
                }
                Segment::Z => {}
            }
        }
    }
    Ok(out)
}

/// Compact absolute serialization built only from parsed numbers.
pub fn serialize_path(segs: &[Segment]) -> String {
    let mut out = String::new();
    for s in segs {
        match *s {
            Segment::M { x, y } => {
                out.push('M');
                out.push_str(&fmt_num(x));
                out.push(' ');
                out.push_str(&fmt_num(y));
            }
            Segment::L { x, y } => {
                out.push('L');
                out.push_str(&fmt_num(x));
                out.push(' ');
                out.push_str(&fmt_num(y));
            }
            Segment::C {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => {
                out.push('C');
                out.push_str(&fmt_num(x1));
                out.push(' ');
                out.push_str(&fmt_num(y1));
                out.push(' ');
                out.push_str(&fmt_num(x2));
                out.push(' ');
                out.push_str(&fmt_num(y2));
                out.push(' ');
                out.push_str(&fmt_num(x));
                out.push(' ');
                out.push_str(&fmt_num(y));
            }
            Segment::Q { x1, y1, x, y } => {
                out.push('Q');
                out.push_str(&fmt_num(x1));
                out.push(' ');
                out.push_str(&fmt_num(y1));
                out.push(' ');
                out.push_str(&fmt_num(x));
                out.push(' ');
                out.push_str(&fmt_num(y));
            }
            Segment::A {
                rx,
                ry,
                rot,
                large,
                sweep,
                x,
                y,
            } => {
                out.push('A');
                out.push_str(&fmt_num(rx));
                out.push(' ');
                out.push_str(&fmt_num(ry));
                out.push(' ');
                out.push_str(&fmt_num(rot));
                out.push(' ');
                out.push(if large != 0 { '1' } else { '0' });
                out.push(' ');
                out.push(if sweep != 0 { '1' } else { '0' });
                out.push(' ');
                out.push_str(&fmt_num(x));
                out.push(' ');
                out.push_str(&fmt_num(y));
            }
            Segment::Z => out.push('Z'),
        }
    }
    out
}

/// An elliptical arc around its center: `at(t)` for `t` from `t1` to `t1 + dt`.
struct ArcCenter {
    cx: f64,
    cy: f64,
    rx: f64,
    ry: f64,
    cos: f64,
    sin: f64,
    t1: f64,
    dt: f64,
}

/// SVG endpoint to center form; `None` for an arc that is a straight line.
#[allow(clippy::too_many_arguments)]
fn arc_center(
    x0: f64,
    y0: f64,
    mut rx: f64,
    mut ry: f64,
    rot: f64,
    large: u8,
    sweep: u8,
    x: f64,
    y: f64,
) -> Option<ArcCenter> {
    if rx == 0.0 || ry == 0.0 || (x0 == x && y0 == y) {
        return None;
    }
    let phi = rot * std::f64::consts::PI / 180.0;
    let cos = phi.cos();
    let sin = phi.sin();
    let dx = (x0 - x) / 2.0;
    let dy = (y0 - y) / 2.0;
    let x1p = cos * dx + sin * dy;
    let y1p = -sin * dx + cos * dy;
    rx = rx.abs();
    ry = ry.abs();
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let k = lambda.sqrt();
        rx *= k;
        ry *= k;
    }
    let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let mut coef = (num / den).max(0.0).sqrt();
    if large == sweep {
        coef = -coef;
    }
    let cxp = (coef * rx * y1p) / ry;
    let cyp = (-coef * ry * x1p) / rx;
    let cx = cos * cxp - sin * cyp + (x0 + x) / 2.0;
    let cy = sin * cxp + cos * cyp + (y0 + y) / 2.0;
    let ang = |ux: f64, uy: f64, vx: f64, vy: f64| -> f64 {
        (ux * vy - uy * vx).atan2(ux * vx + uy * vy)
    };
    let t1 = ang(1.0, 0.0, (x1p - cxp) / rx, (y1p - cyp) / ry);
    let mut dt = ang(
        (x1p - cxp) / rx,
        (y1p - cyp) / ry,
        (-x1p - cxp) / rx,
        (-y1p - cyp) / ry,
    );
    if sweep == 0 && dt > 0.0 {
        dt -= 2.0 * std::f64::consts::PI;
    }
    if sweep != 0 && dt < 0.0 {
        dt += 2.0 * std::f64::consts::PI;
    }
    Some(ArcCenter {
        cx,
        cy,
        rx,
        ry,
        cos,
        sin,
        t1,
        dt,
    })
}

#[allow(clippy::too_many_arguments)]
fn sample_arc(
    x0: f64,
    y0: f64,
    rx: f64,
    ry: f64,
    rot: f64,
    large: u8,
    sweep: u8,
    x: f64,
    y: f64,
    out: &mut Vec<Point>,
) {
    let Some(ArcCenter {
        cx,
        cy,
        rx,
        ry,
        cos,
        sin,
        t1,
        dt,
    }) = arc_center(x0, y0, rx, ry, rot, large, sweep, x, y)
    else {
        out.push([x, y]);
        return;
    };
    let step = 2.0 * (1.0 - FLATNESS / rx.max(ry)).max(-1.0).acos();
    let steps = ((dt.abs() / step).ceil() as usize).clamp(4, 256);
    for k in 1..=steps {
        let t = t1 + (dt * k as f64) / steps as f64;
        let ex = rx * t.cos();
        let ey = ry * t.sin();
        out.push([cos * ex - sin * ey + cx, sin * ex + cos * ey + cy]);
    }
}

/// An arc as cubics of a quarter turn at most, each `[control, control, end]`: within 0.03 % of the
/// radius. An arc that is a straight line gives just `[end]`.
pub(crate) fn arc_to_cubics(
    from: Point,
    rx: f64,
    ry: f64,
    rot: f64,
    large: u8,
    sweep: u8,
    to: Point,
) -> Vec<Vec<Point>> {
    let Some(a) = arc_center(from[0], from[1], rx, ry, rot, large, sweep, to[0], to[1]) else {
        return vec![vec![to]];
    };
    let n = ((a.dt.abs() / std::f64::consts::FRAC_PI_2 - 1e-9).ceil() as usize).max(1);
    let step = a.dt / n as f64;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    // A point `along` the tangent from the arc at `t`, in units of the radii.
    let at = |t: f64, along: f64| -> Point {
        let ex = a.rx * (t.cos() - along * t.sin());
        let ey = a.ry * (t.sin() + along * t.cos());
        [
            a.cos * ex - a.sin * ey + a.cx,
            a.sin * ex + a.cos * ey + a.cy,
        ]
    };
    (0..n)
        .map(|i| {
            let t = a.t1 + step * i as f64;
            let end = if i + 1 == n { to } else { at(t + step, 0.0) };
            vec![at(t, k), at(t + step, -k), end]
        })
        .collect()
}

/// Flatten into closed polygons, one per subpath.
pub fn flatten_path(segs: &[Segment]) -> Vec<Vec<Point>> {
    let mut polys: Vec<Vec<Point>> = Vec::new();
    let mut cur: Vec<Point> = Vec::new();
    let (mut px, mut py) = (0.0, 0.0);
    for s in segs {
        match *s {
            Segment::M { x, y } => {
                if !cur.is_empty() {
                    polys.push(cur);
                }
                cur = vec![[x, y]];
                px = x;
                py = y;
            }
            Segment::L { x, y } => {
                cur.push([x, y]);
                px = x;
                py = y;
            }
            Segment::C {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => {
                let m = (px - 2.0 * x1 + x2)
                    .hypot(py - 2.0 * y1 + y2)
                    .max((x1 - 2.0 * x2 + x).hypot(y1 - 2.0 * y2 + y));
                let n = ((0.75 * m / FLATNESS).sqrt().ceil() as usize).clamp(2, 128);
                for k in 1..=n {
                    let t = k as f64 / n as f64;
                    let u = 1.0 - t;
                    cur.push([
                        u * u * u * px
                            + 3.0 * u * u * t * x1
                            + 3.0 * u * t * t * x2
                            + t * t * t * x,
                        u * u * u * py
                            + 3.0 * u * u * t * y1
                            + 3.0 * u * t * t * y2
                            + t * t * t * y,
                    ]);
                }
                px = x;
                py = y;
            }
            Segment::Q { x1, y1, x, y } => {
                let m = (px - 2.0 * x1 + x).hypot(py - 2.0 * y1 + y);
                let n = ((0.25 * m / FLATNESS).sqrt().ceil() as usize).clamp(2, 128);
                for k in 1..=n {
                    let t = k as f64 / n as f64;
                    let u = 1.0 - t;
                    cur.push([
                        u * u * px + 2.0 * u * t * x1 + t * t * x,
                        u * u * py + 2.0 * u * t * y1 + t * t * y,
                    ]);
                }
                px = x;
                py = y;
            }
            Segment::A {
                rx,
                ry,
                rot,
                large,
                sweep,
                x,
                y,
            } => {
                sample_arc(px, py, rx, ry, rot, large, sweep, x, y, &mut cur);
                px = x;
                py = y;
            }
            Segment::Z => {
                if !cur.is_empty() {
                    px = cur[0][0];
                    py = cur[0][1];
                    polys.push(cur);
                }
                cur = Vec::new();
            }
        }
    }
    if !cur.is_empty() {
        polys.push(cur);
    }
    polys.retain(|p| p.len() >= 3);
    polys
}

/// Nonzero winding number of a point against all subpaths (SVG default fill rule).
pub fn winding(polys: &[Vec<Point>], x: f64, y: f64) -> i32 {
    let mut w = 0i32;
    for poly in polys {
        let len = poly.len();
        if len == 0 {
            continue;
        }
        let mut j = len - 1;
        for i in 0..len {
            let [xi, yi] = poly[i];
            let [xj, yj] = poly[j];
            if yj <= y {
                if yi > y && (xi - xj) * (y - yj) - (x - xj) * (yi - yj) > 0.0 {
                    w += 1;
                }
            } else if yi <= y && (xi - xj) * (y - yj) - (x - xj) * (yi - yj) < 0.0 {
                w -= 1;
            }
            j = i;
        }
    }
    w
}

pub fn is_inside(polys: &[Vec<Point>], x: f64, y: f64) -> bool {
    winding(polys, x, y) != 0
}

pub fn inside_row(polys: &[Vec<Point>], y: f64, xs: &[f64], out: &mut [u8]) {
    let mut hits: Vec<(f64, i32)> = Vec::new();
    for poly in polys {
        let len = poly.len();
        if len == 0 {
            continue;
        }
        let mut j = len - 1;
        for i in 0..len {
            let [xj, yj] = poly[j];
            let [xi, yi] = poly[i];
            if yj <= y && yi > y {
                hits.push((xj + ((y - yj) * (xi - xj)) / (yi - yj), 1));
            } else if yi <= y && yj > y {
                hits.push((xj + ((y - yj) * (xi - xj)) / (yi - yj), -1));
            }
            j = i;
        }
    }
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut w = 0i32;
    let mut h = 0usize;
    for (k, &x) in xs.iter().enumerate() {
        while h < hits.len() && hits[h].0 < x {
            w += hits[h].1;
            h += 1;
        }
        out[k] = if w != 0 { 1 } else { 0 };
    }
}

/// Horizontal-band edge index for fast repeated winding and row queries.
#[derive(Debug, Clone)]
pub struct EdgeBands {
    e: Vec<f64>,
    start: Vec<usize>,
    items: Vec<usize>,
    y0: f64,
    inv: f64,
    n: usize,
}

impl EdgeBands {
    pub fn new(polys: &[Vec<Point>]) -> Self {
        let count: usize = polys.iter().map(|p| p.len()).sum();
        let mut e = vec![0.0; 4 * count];
        let mut k = 0;
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        let mut climb = 0.0;
        for poly in polys {
            let len = poly.len();
            if len == 0 {
                continue;
            }
            let mut j = len - 1;
            for i in 0..len {
                let yj = poly[j][1];
                let yi = poly[i][1];
                e[k] = poly[j][0];
                e[k + 1] = yj;
                e[k + 2] = poly[i][0];
                e[k + 3] = yi;
                k += 4;
                if yj < lo {
                    lo = yj;
                }
                if yj > hi {
                    hi = yj;
                }
                climb += (yi - yj).abs();
                j = i;
            }
        }
        let tall = if climb > 0.0 {
            ((3.0 * count as f64 * (hi - lo)) / climb).floor() as usize
        } else {
            usize::MAX
        };
        let n = 1usize.max(512usize.min(count.div_ceil(4)).min(tall));
        let y0 = if count > 0 { lo } else { 0.0 };
        let inv = if hi > lo { n as f64 / (hi - lo) } else { 0.0 };
        let band_of = |y: f64| -> usize {
            let q = ((y - y0) * inv).floor();
            if q >= n as f64 {
                n - 1
            } else if q > 0.0 {
                q as usize
            } else {
                0
            }
        };
        let mut start = vec![0usize; n + 1];
        let mut idx = 0;
        while idx < e.len() {
            let a = band_of(e[idx + 1].min(e[idx + 3]));
            let b = band_of(e[idx + 1].max(e[idx + 3]));
            for q in a..=b {
                start[q + 1] += 1;
            }
            idx += 4;
        }
        for q in 0..n {
            start[q + 1] += start[q];
        }
        let mut items = vec![0usize; start[n]];
        let mut next = start[0..n].to_vec();
        idx = 0;
        while idx < e.len() {
            let a = band_of(e[idx + 1].min(e[idx + 3]));
            let b = band_of(e[idx + 1].max(e[idx + 3]));
            for q in a..=b {
                items[next[q]] = idx;
                next[q] += 1;
            }
            idx += 4;
        }
        Self {
            e,
            start,
            items,
            y0,
            inv,
            n,
        }
    }

    #[inline]
    fn band(&self, y: f64) -> usize {
        let q = ((y - self.y0) * self.inv).floor();
        if q >= self.n as f64 {
            self.n - 1
        } else if q > 0.0 {
            q as usize
        } else {
            0
        }
    }

    pub fn winding(&self, x: f64, y: f64) -> i32 {
        let b = self.band(y);
        let mut w = 0i32;
        for q in self.start[b]..self.start[b + 1] {
            let k = self.items[q];
            let xj = self.e[k];
            let yj = self.e[k + 1];
            let xi = self.e[k + 2];
            let yi = self.e[k + 3];
            if yj <= y {
                if yi > y && (xi - xj) * (y - yj) - (x - xj) * (yi - yj) > 0.0 {
                    w += 1;
                }
            } else if yi <= y && (xi - xj) * (y - yj) - (x - xj) * (yi - yj) < 0.0 {
                w -= 1;
            }
        }
        w
    }

    fn crossings(&self, y: f64, hit_x: &mut Vec<f64>, hit_dir: &mut Vec<i8>) {
        hit_x.clear();
        hit_dir.clear();
        let b = self.band(y);
        for q in self.start[b]..self.start[b + 1] {
            let k = self.items[q];
            let xj = self.e[k];
            let yj = self.e[k + 1];
            let xi = self.e[k + 2];
            let yi = self.e[k + 3];
            let dir: i8 = if yj <= y && yi > y {
                1
            } else if yi <= y && yj > y {
                -1
            } else {
                continue;
            };
            let x = xj + ((y - yj) * (xi - xj)) / (yi - yj);
            // Insertion sort
            let mut m = hit_x.len();
            hit_x.push(x);
            hit_dir.push(dir);
            while m > 0 && hit_x[m - 1] > x {
                hit_x[m] = hit_x[m - 1];
                hit_dir[m] = hit_dir[m - 1];
                m -= 1;
            }
            hit_x[m] = x;
            hit_dir[m] = dir;
        }
    }

    pub fn inside_row(&self, y: f64, xs: &[f64], out: &mut [u8]) {
        let mut hx = Vec::with_capacity(16);
        let mut hd = Vec::with_capacity(16);
        self.crossings(y, &mut hx, &mut hd);
        let mut w = 0i32;
        let mut h = 0usize;
        for (k, &x) in xs.iter().enumerate() {
            while h < hx.len() && hx[h] < x {
                w += hd[h] as i32;
                h += 1;
            }
            out[k] = if w != 0 { 1 } else { 0 };
        }
    }

    pub fn inside_row_at(&self, x: f64, y: f64) -> bool {
        let mut hx = Vec::with_capacity(16);
        let mut hd = Vec::with_capacity(16);
        self.crossings(y, &mut hx, &mut hd);
        let mut w = 0i32;
        for h in 0..hx.len() {
            if hx[h] >= x {
                break;
            }
            w += hd[h] as i32;
        }
        w != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
}

pub fn bounds(polys: &[Vec<Point>]) -> Bounds {
    let mut b = Bounds {
        min_x: f64::INFINITY,
        min_y: f64::INFINITY,
        max_x: f64::NEG_INFINITY,
        max_y: f64::NEG_INFINITY,
    };
    for p in polys {
        for &[x, y] in p {
            if x < b.min_x {
                b.min_x = x;
            }
            if y < b.min_y {
                b.min_y = y;
            }
            if x > b.max_x {
                b.max_x = x;
            }
            if y > b.max_y {
                b.max_y = y;
            }
        }
    }
    b
}

/// Filled area estimated on a 1-unit sample grid (nonzero rule).
pub fn filled_area(polys: &[Vec<Point>], b: Bounds) -> usize {
    let mut n = 0usize;
    let mut xs = Vec::new();
    let mut x = b.min_x.floor() + 0.5;
    while x < b.max_x {
        xs.push(x);
        x += 1.0;
    }
    let mut row = vec![0u8; xs.len()];
    let index = EdgeBands::new(polys);
    let mut y = b.min_y.floor() + 0.5;
    while y < b.max_y {
        index.inside_row(y, &xs, &mut row);
        for &v in &row {
            n += v as usize;
        }
        y += 1.0;
    }
    n
}

/// Scale a normalized path by `k` about `from`, which moves to `to`.
pub fn place_path(segs: &[Segment], from: Point, k: f64, to: Point) -> Vec<Segment> {
    let mx = |x: f64| to[0] + (x - from[0]) * k;
    let my = |y: f64| to[1] + (y - from[1]) * k;
    segs.iter()
        .map(|seg| match *seg {
            Segment::Z => Segment::Z,
            Segment::M { x, y } => Segment::M { x: mx(x), y: my(y) },
            Segment::L { x, y } => Segment::L { x: mx(x), y: my(y) },
            Segment::Q { x1, y1, x, y } => Segment::Q {
                x1: mx(x1),
                y1: my(y1),
                x: mx(x),
                y: my(y),
            },
            Segment::C {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => Segment::C {
                x1: mx(x1),
                y1: my(y1),
                x2: mx(x2),
                y2: my(y2),
                x: mx(x),
                y: my(y),
            },
            Segment::A {
                rx,
                ry,
                rot,
                large,
                sweep,
                x,
                y,
            } => Segment::A {
                rx: rx * k,
                ry: ry * k,
                rot,
                large,
                sweep,
                x: mx(x),
                y: my(y),
            },
        })
        .collect()
}

/// Split normalized segments into one segment list per subpath.
pub fn split_subpaths(segs: &[Segment]) -> Vec<Vec<Segment>> {
    let mut out: Vec<Vec<Segment>> = Vec::new();
    for s in segs {
        if matches!(s, Segment::M { .. }) {
            out.push(Vec::new());
        }
        if let Some(last) = out.last_mut() {
            last.push(s.clone());
        }
    }
    out
}
