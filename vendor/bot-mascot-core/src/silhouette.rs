//! The static silhouette of an avatar: the outline of its body as one shape, and its resting eyes.
//!
//! A body is often several overlapping subpaths. Their union is found on the flattened outlines:
//! every edge is cut where it meets another, and a cut edge stays when the nonzero rule fills
//! exactly one side of it. Each edge remembers the curve it came from, so what stays is put back
//! together from pieces of the original curves instead of being traced.

use crate::path::{FLATNESS, Point, Segment, arc_to_cubics, parse_path, serialize_path};
use crate::types::{AvatarDefinition, Box2D, ValidationResult};
use crate::validate::{EYE_H, EYE_W, eye_centers, validate_avatar};
use std::cmp::Ordering;

/// An avatar's outline and eyes in the `0 0 100 100` viewBox, y down.
#[derive(Debug, Clone, PartialEq)]
pub struct Silhouette {
    /// Closed subpaths of absolute M, L, Q, C and Z. They do not overlap, so nonzero and even-odd
    /// fill them alike.
    pub outline: Vec<Segment>,
    /// The left and right eye as the definition sizes them: open, neutral and unanimated.
    pub eyes: [Box2D; 2],
}

impl Silhouette {
    /// Fails with the validation errors of an invalid definition.
    pub fn new(def: &AvatarDefinition) -> Result<Self, String> {
        let def = match validate_avatar(def) {
            ValidationResult::Ok(def) => def,
            ValidationResult::Err(errors) => {
                return Err(format!("Invalid avatar definition: {}", errors.join("; ")));
            }
        };
        let body = parse_path(&def.body.path, true).map_err(|e| e.0)?;
        let (w, h) = (EYE_W * def.eyes.scale, EYE_H * def.eyes.scale);
        Ok(Self {
            outline: union_outline(&body),
            eyes: eye_centers(def.eyes).map(|[x, y]| Box2D {
                x: x - w / 2.0,
                y: y - h / 2.0,
                w,
                h,
            }),
        })
    }

    /// The outline as SVG path data.
    pub fn outline_path(&self) -> String {
        serialize_path(&self.outline)
    }

    /// `{"outline": "M…Z", "eyes": [{"x", "y", "width", "height"}, …]}`, as the bindings pass it on.
    pub fn to_json(&self) -> String {
        let eyes = self
            .eyes
            .map(|e| serde_json::json!({ "x": e.x, "y": e.y, "width": e.w, "height": e.h }));
        serde_json::json!({ "outline": self.outline_path(), "eyes": eyes }).to_string()
    }
}

/// Points this close are the same point, viewBox units.
const SAME: f64 = 1e-5;
/// Vertices are kept on this grid, so that equal points compare equal.
const GRID: f64 = 1e6;
/// Finer than the engine's flattening: cuts stay below the outline's two printed decimals.
const TOLERANCE: f64 = FLATNESS / 4.0;

/// A line, quadratic or cubic as its control points.
#[derive(Debug, Clone, PartialEq)]
struct Curve(Vec<Point>);

impl Curve {
    fn at(&self, t: f64) -> Point {
        self.blossom(&vec![t; self.0.len() - 1])
    }

    /// The polar form: de Casteljau with its own parameter at every step.
    fn blossom(&self, ts: &[f64]) -> Point {
        let mut p = self.0.clone();
        for t in ts {
            for i in 0..p.len() - 1 {
                p[i] = [0, 1].map(|k| p[i][k] + (p[i + 1][k] - p[i][k]) * t);
            }
            p.pop();
        }
        p[0]
    }

    /// The stretch from `t0` to `t1`, backwards when `t0 > t1`.
    fn between(&self, t0: f64, t1: f64) -> Curve {
        let degree = self.0.len() - 1;
        Curve(
            (0..=degree)
                .map(|i| {
                    let ts: Vec<f64> = (0..degree)
                        .map(|k| if k < degree - i { t0 } else { t1 })
                        .collect();
                    self.blossom(&ts)
                })
                .collect(),
        )
    }

    /// How many chords keep within [`TOLERANCE`] of it.
    fn chords(&self) -> usize {
        let degree = self.0.len() - 1;
        let bend = self
            .0
            .windows(3)
            .map(|p| (p[0][0] - 2.0 * p[1][0] + p[2][0]).hypot(p[0][1] - 2.0 * p[1][1] + p[2][1]))
            .fold(0.0, f64::max);
        let k = (degree * (degree - 1)) as f64 / 8.0;
        ((k * bend / TOLERANCE).sqrt().ceil() as usize).clamp(1, 256)
    }

    fn segment(&self) -> Segment {
        match self.0[1..] {
            [[x, y]] => Segment::L { x, y },
            [[x1, y1], [x, y]] => Segment::Q { x1, y1, x, y },
            [[x1, y1], [x2, y2], [x, y]] => Segment::C {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            },
            _ => unreachable!("curves have two to four points"),
        }
    }
}

/// Every subpath as closed curves, without arcs and without curves of no length.
fn closed_curves(segs: &[Segment]) -> Vec<Vec<Curve>> {
    let mut out: Vec<Vec<Curve>> = Vec::new();
    let (mut start, mut at) = ([0.0; 2], [0.0; 2]);
    for s in segs {
        let next: Vec<Vec<Point>> = match *s {
            Segment::M { x, y } => {
                start = [x, y];
                at = start;
                out.push(Vec::new());
                continue;
            }
            Segment::L { x, y } => vec![vec![[x, y]]],
            Segment::Q { x1, y1, x, y } => vec![vec![[x1, y1], [x, y]]],
            Segment::C {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => vec![vec![[x1, y1], [x2, y2], [x, y]]],
            Segment::A {
                rx,
                ry,
                rot,
                large,
                sweep,
                x,
                y,
            } => arc_to_cubics(at, rx, ry, rot, large, sweep, [x, y]),
            Segment::Z => vec![vec![start]],
        };
        for rest in next {
            let points = [vec![at], rest].concat();
            at = points[points.len() - 1];
            if points.iter().any(|p| *p != points[0]) {
                out.last_mut()
                    .expect("paths start with M")
                    .push(Curve(points));
            }
        }
    }
    out.retain(|curves| !curves.is_empty());
    out
}

fn segments(loops: &[Vec<Curve>]) -> Vec<Segment> {
    let mut out = Vec::new();
    for curves in loops {
        let [x, y] = curves[0].0[0];
        out.push(Segment::M { x, y });
        // Z draws the last side when it is straight.
        let last_is_line = curves.len() > 1 && curves[curves.len() - 1].0.len() == 2;
        let drawn = curves.len() - usize::from(last_is_line);
        out.extend(curves[..drawn].iter().map(Curve::segment));
        out.push(Segment::Z);
    }
    out
}

/// A straight piece of curve `source` between the parameters `t0` and `t1`.
#[derive(Debug, Clone, Copy)]
struct Edge {
    a: Point,
    b: Point,
    source: usize,
    t0: f64,
    t1: f64,
}

fn turned(e: &Edge) -> Edge {
    Edge {
        a: e.b,
        b: e.a,
        t0: e.t1,
        t1: e.t0,
        ..*e
    }
}

fn snap(p: Point) -> Point {
    p.map(|v| (v * GRID).round() / GRID)
}

fn key(p: Point) -> [i64; 2] {
    p.map(|v| (v * GRID).round() as i64)
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn near(a: Point, b: Point) -> bool {
    let d = sub(a, b);
    d[0].hypot(d[1]) <= SAME
}

/// The indices `0..n` in order. Not generic, because every sort instantiated in WASM costs kilobytes.
fn sorted(n: usize, order: &dyn Fn(usize, usize) -> Ordering) -> Vec<usize> {
    let mut out: Vec<usize> = (0..n).collect();
    out.sort_unstable_by(|&i, &j| order(i, j).then(i.cmp(&j)));
    out
}

/// The boundary of the area the nonzero rule fills. Paths without overlaps keep their own curves.
fn union_outline(segs: &[Segment]) -> Vec<Segment> {
    let loops = closed_curves(segs);
    let curves: Vec<Curve> = loops.iter().flatten().cloned().collect();
    let mut edges = Vec::new();
    for (source, curve) in curves.iter().enumerate() {
        let n = curve.chords();
        let mut a = snap(curve.0[0]);
        for k in 0..n {
            let (t0, t1) = (k as f64 / n as f64, (k + 1) as f64 / n as f64);
            let b = snap(if k + 1 == n {
                curve.0[curve.0.len() - 1]
            } else {
                curve.at(t1)
            });
            if key(a) != key(b) {
                edges.push(Edge {
                    a,
                    b,
                    source,
                    t0,
                    t1,
                });
            }
            a = b;
        }
    }
    let drawn = edges.len();
    let cut = cut_at_crossings(&mut edges);
    let boundary = boundary_edges(&edges);
    if !cut && boundary.len() == drawn {
        return segments(&loops);
    }
    let loops: Vec<Vec<Curve>> = chain(boundary)
        .into_iter()
        .filter(|l| !is_sliver(l))
        .map(|l| rejoin(&l, &curves))
        .collect();
    segments(&loops)
}

/// Cut edges until they meet only at their ends; whether any had to be.
fn cut_at_crossings(edges: &mut Vec<Edge>) -> bool {
    let mut any = false;
    // Moving a cut onto the grid can make an edge touch a neighbor, which the next round cuts.
    for _ in 0..8 {
        let min_x = |e: &Edge| e.a[0].min(e.b[0]);
        let order = sorted(edges.len(), &|i, j| {
            min_x(&edges[i]).total_cmp(&min_x(&edges[j]))
        });
        let mut cuts: Vec<Vec<Point>> = vec![Vec::new(); edges.len()];
        for (n, &i) in order.iter().enumerate() {
            let e = edges[i];
            let max_x = e.a[0].max(e.b[0]) + SAME;
            let (lo, hi) = (e.a[1].min(e.b[1]) - SAME, e.a[1].max(e.b[1]) + SAME);
            for &j in &order[n + 1..] {
                let f = edges[j];
                if min_x(&f) > max_x {
                    break;
                }
                if f.a[1].max(f.b[1]) < lo || f.a[1].min(f.b[1]) > hi {
                    continue;
                }
                let (on_e, on_f) = meet(&e, &f);
                cuts[i].extend(on_e);
                cuts[j].extend(on_f);
            }
        }
        if cuts.iter().all(Vec::is_empty) {
            break;
        }
        any = true;
        *edges = edges
            .iter()
            .zip(cuts)
            .flat_map(|(e, cuts)| split(e, cuts))
            .collect();
    }
    any
}

/// Where two edges have to be cut: at an end of one inside the other, or where they cross.
fn meet(e: &Edge, f: &Edge) -> (Vec<Point>, Vec<Point>) {
    let inside = |p: Point, e: &Edge| -> bool {
        if near(p, e.a) || near(p, e.b) {
            return false;
        }
        let d = sub(e.b, e.a);
        let len2 = dot(d, d);
        let v = sub(p, e.a);
        let along = dot(v, d);
        along > 0.0 && along < len2 && cross(d, v).abs() <= SAME * len2.sqrt()
    };
    let on_e: Vec<Point> = [f.a, f.b].into_iter().filter(|&p| inside(p, e)).collect();
    let on_f: Vec<Point> = [e.a, e.b].into_iter().filter(|&p| inside(p, f)).collect();
    if !on_e.is_empty() || !on_f.is_empty() {
        return (on_e, on_f);
    }
    if [f.a, f.b].iter().any(|&p| near(p, e.a) || near(p, e.b)) {
        return (on_e, on_f);
    }
    let (d, g) = (sub(e.b, e.a), sub(f.b, f.a));
    let det = cross(d, g);
    if det == 0.0 {
        return (on_e, on_f);
    }
    let v = sub(f.a, e.a);
    let (t, u) = (cross(v, g) / det, cross(v, d) / det);
    if t <= 0.0 || t >= 1.0 || u <= 0.0 || u >= 1.0 {
        return (on_e, on_f);
    }
    let p = snap([e.a[0] + d[0] * t, e.a[1] + d[1] * t]);
    (vec![p], vec![p])
}

fn split(e: &Edge, cuts: Vec<Point>) -> Vec<Edge> {
    let d = sub(e.b, e.a);
    let along = |p: Point| dot(sub(p, e.a), d) / dot(d, d);
    let order = sorted(cuts.len(), &|i, j| {
        along(cuts[i]).total_cmp(&along(cuts[j]))
    });
    let mut out = Vec::with_capacity(cuts.len() + 1);
    let (mut a, mut t0) = (e.a, e.t0);
    for b in order.into_iter().map(|i| cuts[i]).chain([e.b]) {
        if key(a) == key(b) {
            continue;
        }
        let t1 = if key(b) == key(e.b) {
            e.t1
        } else {
            e.t0 + (e.t1 - e.t0) * along(b)
        };
        out.push(Edge { a, b, t0, t1, ..*e });
        (a, t0) = (b, t1);
    }
    out
}

/// The edges with the body on exactly one side, turned so that it is on their right.
fn boundary_edges(edges: &[Edge]) -> Vec<Edge> {
    // All from the smaller key to the larger. Those between the same points then add up to `net`.
    let forward: Vec<(Edge, i32)> = edges
        .iter()
        .map(|e| {
            if key(e.a) < key(e.b) {
                (*e, 1)
            } else {
                (turned(e), -1)
            }
        })
        .collect();
    let ends = |i: usize| (key(forward[i].0.a), key(forward[i].0.b));
    let mut unique: Vec<(Edge, i32)> = Vec::new();
    let mut last = None;
    for i in sorted(forward.len(), &|i, j| ends(i).cmp(&ends(j))) {
        match unique.last_mut() {
            Some((_, net)) if last == Some(ends(i)) => *net += forward[i].1,
            _ => unique.push(forward[i]),
        }
        last = Some(ends(i));
    }
    unique.retain(|(_, net)| *net != 0);
    let mut out = Vec::new();
    for (i, (e, net)) in unique.iter().enumerate() {
        // Count along the axis the edge crosses best, from its middle outward.
        let d = sub(e.b, e.a);
        let axis = usize::from(d[0].abs() > d[1].abs());
        let ray = 1 - axis;
        let level = (e.a[ray] + e.b[ray]) / 2.0;
        let from = (e.a[axis] + e.b[axis]) / 2.0;
        let mut beyond = 0;
        for (j, (f, net)) in unique.iter().enumerate() {
            if i == j || (f.a[ray] <= level) == (f.b[ray] <= level) {
                continue;
            }
            let t = (level - f.a[ray]) / (f.b[ray] - f.a[ray]);
            if f.a[axis] + (f.b[axis] - f.a[axis]) * t > from {
                beyond += if f.b[ray] > f.a[ray] { *net } else { -net };
            }
        }
        let rises = d[ray] > 0.0;
        let before = beyond + if rises { *net } else { -net };
        if (beyond != 0) == (before != 0) {
            continue;
        }
        // Going down the screen the right side has the smaller x; going right, the larger y.
        let body_beyond = beyond != 0;
        let right_is_beyond = if axis == 0 { !rises } else { rises };
        out.push(if body_beyond == right_is_beyond {
            *e
        } else {
            turned(e)
        });
    }
    out
}

/// Boundary edges as closed loops. Where loops touch, each keeps to itself.
fn chain(edges: Vec<Edge>) -> Vec<Vec<Edge>> {
    let by_start = sorted(edges.len(), &|i, j| key(edges[i].a).cmp(&key(edges[j].a)));
    let mut used = vec![false; edges.len()];
    let mut loops = Vec::new();
    for first in 0..edges.len() {
        if used[first] {
            continue;
        }
        let mut path = Vec::new();
        let mut at = first;
        loop {
            used[at] = true;
            let e = edges[at];
            path.push(e);
            if key(e.b) == key(edges[first].a) {
                loops.push(path);
                break;
            }
            // With the body on the right, the sharpest right turn stays on the same piece of it.
            let d = sub(e.b, e.a);
            let turn = |i: usize| {
                let o = sub(edges[i].b, edges[i].a);
                cross(d, o).atan2(dot(d, o))
            };
            let next = by_start[by_start.partition_point(|&i| key(edges[i].a) < key(e.b))..]
                .iter()
                .copied()
                .take_while(|&i| key(edges[i].a) == key(e.b))
                .filter(|&i| !used[i])
                .max_by(|&i, &j| turn(i).total_cmp(&turn(j)));
            match next {
                Some(i) => at = i,
                None => break,
            }
        }
    }
    loops
}

/// Two nearly equal curves leave gaps no wider than their flattening error. Those are not holes.
fn is_sliver(edges: &[Edge]) -> bool {
    let o = edges[0].a;
    let area: f64 = edges
        .iter()
        .map(|e| cross(sub(e.a, o), sub(e.b, o)) / 2.0)
        .sum();
    let length: f64 = edges
        .iter()
        .map(|e| (e.b[0] - e.a[0]).hypot(e.b[1] - e.a[1]))
        .sum();
    area.abs() < FLATNESS * length
}

/// A loop of edges as the curves they came from.
fn rejoin(edges: &[Edge], curves: &[Curve]) -> Vec<Curve> {
    let follows =
        |e: &Edge, f: &Edge| e.source == f.source && e.t1 == f.t0 && (e.t1 > e.t0) == (f.t1 > f.t0);
    let n = edges.len();
    let start = (0..n)
        .find(|&i| !follows(&edges[(i + n - 1) % n], &edges[i]))
        .unwrap_or(0);
    let mut out: Vec<Curve> = Vec::new();
    let mut i = 0;
    while i < n {
        let first = edges[(start + i) % n];
        let mut last = first;
        i += 1;
        while i < n && follows(&last, &edges[(start + i) % n]) {
            last = edges[(start + i) % n];
            i += 1;
        }
        let mut piece = curves[first.source].between(first.t0, last.t1);
        // Pieces of different curves have to end at the very same point.
        let end = piece.0.len() - 1;
        piece.0[0] = first.a;
        piece.0[end] = last.b;
        if let Some(prev) = out.last_mut()
            && extend_line(prev, &piece)
        {
            continue;
        }
        out.push(piece);
    }
    if out.len() > 2 {
        let first = out[0].clone();
        let last = out.len() - 1;
        if extend_line(&mut out[last], &first) {
            out.remove(0);
        }
    }
    out
}

/// Lengthen a line by one that continues it.
fn extend_line(line: &mut Curve, next: &Curve) -> bool {
    let ([a, b], [_, c]) = (&line.0[..], &next.0[..]) else {
        return false;
    };
    let (d, e) = (sub(*b, *a), sub(*c, *b));
    if dot(d, e) <= 0.0 || cross(d, e).abs() > SAME * d[0].hypot(d[1]).max(e[0].hypot(e[1])) {
        return false;
    }
    line.0[1] = *c;
    true
}
