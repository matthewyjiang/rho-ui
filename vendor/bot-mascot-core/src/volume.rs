//! Implied volume for a flat silhouette: inflate, revolve-x, revolve-y, z-slices, x-slices,
//! eye planes, and faceRoom metrics. Matches Open Bot Avatar's volume.ts.

use crate::color::js_round;
use crate::contour::{
    Field, RUN, contour_outlines, loops_to_path, run_range, runs_of, simplified_loop,
};
use crate::distance::{EdgeIndex, SampleGrid, seg_dist2};
use crate::path::{Bounds, EdgeBands, Point, bounds, is_inside};
use crate::types::{AvatarDefinition, AvatarEyes, Box2D};
use crate::validate::{
    BodyAnalysis, EYE_H, EYE_W, GAZE_X, GAZE_Y, GazeRange, analyze_body, drawn_eyes_fit,
    eye_centers, eye_clearance, gaze_range,
};

pub type Vec3 = [f64; 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    Inflate,
    RevolveX,
    RevolveY,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliceAxis {
    Z,
    X,
}

#[derive(Debug, Clone)]
pub struct VolumeSlice {
    pub axis: SliceAxis,
    pub at: f64,
    pub d: String,
    pub loops: Vec<Vec<Point>>,
    pub even_odd: bool,
    pub box_: Box2D,
    pub inset: f64,
}

#[derive(Debug, Clone)]
struct Profile {
    start: f64,
    step: f64,
    r: Vec<f64>,
}

#[derive(Debug, Clone)]
struct Surface {
    kind: PartKind,
    depth: f64,
    rxy: f64,
    rz: f64,
    profile: Option<Profile>,
    axis: f64,
    v: f64,
}

#[derive(Debug, Clone)]
pub struct VolumePart {
    pub kind: PartKind,
    pub d: String,
    pub polys: Vec<Vec<Point>>,
    pub bounds: Bounds,
    pub center: Point,
    pub thickness: f64,
    pub depth: f64,
    pub rxy: f64,
    pub rz: f64,
    pub axis: Option<f64>,
    pub z_slices: Vec<VolumeSlice>,
    pub x_slices: Vec<VolumeSlice>,
    surface: Surface,
    filled: EdgeBands,
    index: EdgeIndex,
}

impl VolumePart {
    /// Front surface height at `(x, y)`, 0 outside the part.
    pub fn height(&self, x: f64, y: f64) -> f64 {
        if self.filled.winding(x, y) != 0 {
            let sd = if self.kind == PartKind::Inflate {
                self.index.distance(x, y)
            } else {
                0.0
            };
            surface_height(&self.surface, x, y, sd)
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EyePlane {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub dzdx: f64,
    pub dzdy: f64,
}

#[derive(Debug, Clone)]
pub struct Volume {
    pub parts: Vec<VolumePart>,
    pub bounds: Bounds,
    pub eye_part: usize,
    pub eye_z: [f64; 2],
    pub eye_scale: f64,
    pub eye_planes: [EyePlane; 2],
    relief: Vec<ReliefPiece>,
    max_relief: f64,
}

/// A raised feature: the front surface swells inside its outline.
#[derive(Debug, Clone)]
struct ReliefPiece {
    filled: EdgeBands,
    index: EdgeIndex,
    raise: f64,
    /// Distance from the outline over which it rises to its full height.
    rim: f64,
}

impl Volume {
    /// This volume with raised outlines `(polys, raise)` on its front, each on top of the earlier ones.
    pub fn with_relief(&self, raised: &[(&[Vec<Point>], f64)]) -> Volume {
        let mut out = self.clone();
        out.relief = raised
            .iter()
            .filter(|(_, raise)| *raise > 0.0)
            .map(|&(polys, raise)| {
                let b = bounds(polys);
                let index = EdgeIndex::new(polys, b);
                let half = grid_thickness(polys, b, 0.6, &index) / 2.0;
                ReliefPiece {
                    filled: EdgeBands::new(polys),
                    index,
                    raise,
                    rim: half.min(1.0 + 1.5 * raise).max(0.5),
                }
            })
            .collect();
        out.max_relief = out.relief.iter().map(|p| p.raise).sum();
        let lifts = self.eye_planes.map(|eye| out.relief(eye.x, eye.y));
        for (z, lift) in out.eye_z.iter_mut().zip(lifts) {
            *z += lift;
        }
        out
    }

    /// How far raised features lift the front surface at `(x, y)`.
    pub fn relief(&self, x: f64, y: f64) -> f64 {
        self.relief
            .iter()
            .filter(|p| p.filled.winding(x, y) != 0)
            .map(|p| {
                let t = (p.index.distance(x, y) / p.rim).min(1.0);
                p.raise * (t * std::f64::consts::FRAC_PI_2).sin()
            })
            .sum()
    }

    /// An upper bound of [`Volume::relief`].
    pub fn max_relief(&self) -> f64 {
        self.max_relief
    }

    /// Height of the front surface at `(x, y)`, over all parts; 0 outside the body.
    pub fn front_height(&self, x: f64, y: f64) -> f64 {
        self.parts
            .iter()
            .map(|p| p.height(x, y))
            .fold(0.0, f64::max)
    }
}

pub const MAX_PART_DEPTH: f64 = 30.0;
pub const EYE_BOOST: f64 = 1.45;
pub const EYE_BOOST_PAD: f64 = 3.0;
pub const FACE_ROOM_TARGET: f64 = 4.5;

const MAX_X_SLICES: f64 = 40.0;
const THIN: f64 = 4.0;
const THIN_REACH: f64 = 5.0;
const THIN_MARGIN: f64 = 2.0;
const FINE_Z: f64 = 0.6;

pub fn edge_distance(polys: &[Vec<Point>], x: f64, y: f64) -> f64 {
    let mut best = f64::INFINITY;
    for poly in polys {
        let len = poly.len();
        if len == 0 {
            continue;
        }
        let mut j = len - 1;
        for i in 0..len {
            let d2 = seg_dist2(x, y, poly[j][0], poly[j][1], poly[i][0], poly[i][1]);
            if d2 < best {
                best = d2;
            }
            j = i;
        }
    }
    best.sqrt()
}

pub fn inside_distance(polys: &[Vec<Point>], x: f64, y: f64) -> f64 {
    if is_inside(polys, x, y) {
        edge_distance(polys, x, y)
    } else {
        0.0
    }
}

pub fn erosion_at(depth: f64, rxy: f64, rz: f64, z: f64) -> f64 {
    let half = depth / 2.0;
    if rz <= 0.0 {
        return 0.0;
    }
    let u = (z.abs() - (half - rz)) / rz;
    if u <= 0.0 {
        return 0.0;
    }
    rxy * (1.0 - (1.0 - u.min(1.0).powi(2)).max(0.0).sqrt())
}

pub fn inset_at(depth: f64, rxy: f64, rz: f64, level: f64) -> f64 {
    let half = depth / 2.0;
    if rxy <= 0.0 || rz <= 0.0 || level <= half - rz {
        return 0.0;
    }
    if level >= half {
        return rxy;
    }
    let s = (level - (half - rz)) / rz;
    rxy * (1.0 - (1.0 - s * s).max(0.0).sqrt())
}

pub fn surface_z(depth: f64, rxy: f64, rz: f64, dist: f64) -> f64 {
    let half = depth / 2.0;
    if rxy <= 0.0 || dist >= rxy {
        return half;
    }
    let k = 1.0 - dist.max(0.0) / rxy;
    half - rz + (1.0 - k * k).max(0.0).sqrt() * rz
}

pub fn part_depth(thickness: f64, b: Bounds, volume: f64) -> f64 {
    let long = (b.max_x - b.min_x).max(b.max_y - b.min_y);
    let raw = 0.8 * thickness.max((0.4 * long).min(2.4 * thickness));
    raw.clamp(3.0, MAX_PART_DEPTH) * volume
}

fn crossings(polys: &[Vec<Point>], rows: bool, s: f64) -> Vec<f64> {
    let mut out = Vec::new();
    let a = if rows { 1 } else { 0 };
    let b = if rows { 0 } else { 1 };
    for poly in polys {
        let len = poly.len();
        if len == 0 {
            continue;
        }
        let mut j = len - 1;
        for i in 0..len {
            let p = poly[j];
            let q = poly[i];
            if (p[a] <= s && q[a] > s) || (q[a] <= s && p[a] > s) {
                out.push(p[b] + ((s - p[a]) * (q[b] - p[b])) / (q[a] - p[a]));
            }
            j = i;
        }
    }
    out.sort_by(|m, n| m.total_cmp(n));
    out
}

fn revolve_profile(
    polys: &[Vec<Point>],
    rows: bool,
    lo: f64,
    hi: f64,
    center: f64,
) -> Option<Profile> {
    let step = 0.2;
    let n = 2usize.max(((hi - lo) / step).ceil() as usize + 1);
    let mut r = vec![0.0; n];
    let mut span = 0.0f64;
    let mut mids = Vec::new();
    for (k, rk) in r.iter_mut().enumerate() {
        let s = (lo + k as f64 * step).max(lo + 0.01).min(hi - 0.01);
        let xs = crossings(polys, rows, s);
        if xs.is_empty() {
            continue;
        }
        if xs.len() != 2 {
            return None;
        }
        *rk = (xs[1] - xs[0]) / 2.0;
        span = span.max(xs[1] - xs[0]);
        mids.push((xs[0] + xs[1]) / 2.0);
    }
    let tol = 0.8f64.max(0.04 * span);
    if mids.is_empty() || mids.iter().any(|&m| (m - center).abs() > tol) {
        return None;
    }
    Some(Profile { start: lo, step, r })
}

fn radius_at(p: &Profile, s: f64) -> f64 {
    let t = (s - p.start) / p.step;
    if t < 0.0 || t > (p.r.len() - 1) as f64 {
        return 0.0;
    }
    let k = (p.r.len() - 2).min(t.floor() as usize);
    p.r[k] + (p.r[k + 1] - p.r[k]) * (t - k as f64)
}

fn surface_height(s: &Surface, x: f64, y: f64, sd: f64) -> f64 {
    if s.kind == PartKind::Inflate {
        return surface_z(s.depth, s.rxy, s.rz, sd);
    }
    let p = s.profile.as_ref().unwrap();
    if s.kind == PartKind::RevolveX {
        s.v * (radius_at(p, x).powi(2) - (y - s.axis).powi(2))
            .max(0.0)
            .sqrt()
    } else {
        s.v * (radius_at(p, y).powi(2) - (x - s.axis).powi(2))
            .max(0.0)
            .sqrt()
    }
}

pub fn revolve_axis(body: &BodyAnalysis) -> Option<f64> {
    let b = body.bounds;
    let outlines: Vec<_> = body.subpaths.iter().filter(|s| !s.hole).collect();
    if outlines.len() < 2 || b.max_x - b.min_x < 1.1 * (b.max_y - b.min_y) {
        return None;
    }
    let axis = (b.min_y + b.max_y) / 2.0;
    for o in outlines {
        let ob = bounds(&o.polys);
        if ((ob.min_y + ob.max_y) / 2.0 - axis).abs() > 1.5 {
            return None;
        }
    }
    let mut filled = 0usize;
    let mut off = 0usize;
    let mut xs = Vec::new();
    let mut x = b.min_x + 0.5;
    while x < b.max_x {
        xs.push(x);
        x += 1.0;
    }
    let mut top = vec![0u8; xs.len()];
    let mut bottom = vec![0u8; xs.len()];
    let index = EdgeBands::new(&body.polys);
    let mut y = b.min_y + 0.5;
    while y < axis {
        index.inside_row(y, &xs, &mut top);
        index.inside_row(2.0 * axis - y, &xs, &mut bottom);
        for k in 0..xs.len() {
            if top[k] != 0 || bottom[k] != 0 {
                filled += 1;
            }
            if top[k] != bottom[k] {
                off += 1;
            }
        }
        y += 1.0;
    }
    if filled > 0 && (off as f64 / filled as f64) < 0.02 {
        Some(axis)
    } else {
        None
    }
}

struct Grid {
    x0: f64,
    y0: f64,
    step: f64,
    nx: usize,
    ny: usize,
    sd: Vec<f64>,
    h: Vec<f64>,
    inside: Vec<u8>,
}

fn sample_grid(polys: &[Vec<Point>], b: Bounds, step: f64, index: &EdgeIndex) -> Grid {
    let pad = 1.0;
    let x0 = b.min_x - pad;
    let y0 = b.min_y - pad;
    let nx = ((b.max_x - b.min_x + 2.0 * pad) / step).ceil() as usize + 1;
    let ny = ((b.max_y - b.min_y + 2.0 * pad) / step).ceil() as usize + 1;
    let mut sd = index.distances(SampleGrid {
        x0,
        y0,
        step,
        nx,
        ny,
    });
    let mut inside = vec![0u8; nx * ny];
    let xs: Vec<f64> = (0..nx).map(|i| x0 + i as f64 * step).collect();
    let mut row = vec![0u8; nx];
    let rows = EdgeBands::new(polys);
    for j in 0..ny {
        rows.inside_row(y0 + j as f64 * step, &xs, &mut row);
        inside[j * nx..(j + 1) * nx].copy_from_slice(&row);
        for i in 0..nx {
            if row[i] == 0 {
                sd[j * nx + i] = -sd[j * nx + i];
            }
        }
    }
    Grid {
        x0,
        y0,
        step,
        nx,
        ny,
        sd,
        h: vec![0.0; nx * ny],
        inside,
    }
}

fn grid_thickness(polys: &[Vec<Point>], b: Bounds, step: f64, index: &EdgeIndex) -> f64 {
    let pad = 1.0;
    let nx = ((b.max_x - b.min_x + 2.0 * pad) / step).ceil() as usize + 1;
    let ny = ((b.max_y - b.min_y + 2.0 * pad) / step).ceil() as usize + 1;
    2.0 * index.widest(
        SampleGrid {
            x0: b.min_x - pad,
            y0: b.min_y - pad,
            step,
            nx,
            ny,
        },
        &EdgeBands::new(polys),
    )
}

fn sample_heights(g: &mut Grid, surface: &Surface) {
    for j in 0..g.ny {
        let y = g.y0 + j as f64 * g.step;
        for i in 0..g.nx {
            let k = j * g.nx + i;
            if g.inside[k] != 0 {
                g.h[k] = surface_height(surface, g.x0 + i as f64 * g.step, y, g.sd[k]);
            }
        }
    }
}

fn loop_box(loops: &[Vec<Point>]) -> Box2D {
    let b = bounds(loops);
    Box2D {
        x: b.min_x,
        y: b.min_y,
        w: b.max_x - b.min_x,
        h: b.max_y - b.min_y,
    }
}

#[derive(Debug, Clone, Copy)]
struct CellBox {
    i0: usize,
    i1: usize,
    j0: usize,
    j1: usize,
}

#[derive(Debug, Clone, Copy)]
struct ThinBox {
    cell: CellBox,
    top: f64,
}

enum LevelCutter<'a> {
    Inset {
        g: &'a Grid,
        depth: f64,
        rxy: f64,
        rz: f64,
        range_min: Vec<f64>,
        range_max: Vec<f64>,
        flat: Vec<u8>,
    },
    Revolve {
        g: &'a Grid,
        v: f64,
        base: Vec<f64>,
        over: Vec<f64>,
        values: Vec<f64>,
        rise_min: Vec<f64>,
        rise_max: Vec<f64>,
        edge_min: Vec<f64>,
        edge_max: Vec<f64>,
        flat: Vec<u8>,
    },
}

impl<'a> LevelCutter<'a> {
    fn inset(g: &'a Grid, depth: f64, rxy: f64, rz: f64) -> Self {
        let range = run_range(&g.sd, g.nx, g.ny);
        let flat = vec![0u8; range.min.len()];
        Self::Inset {
            g,
            depth,
            rxy,
            rz,
            range_min: range.min,
            range_max: range.max,
            flat,
        }
    }

    fn revolve(g: &'a Grid, surface: &Surface) -> Self {
        let nx = g.nx;
        let ny = g.ny;
        let p = surface.profile.as_ref().unwrap();
        let along_x = surface.kind == PartKind::RevolveX;
        let mut base = vec![0.0; nx * ny];
        let mut over = vec![0.0; nx * ny];
        for j in 0..ny {
            let y = g.y0 + j as f64 * g.step;
            for i in 0..nx {
                let x = g.x0 + i as f64 * g.step;
                let r = radius_at(p, if along_x { x } else { y });
                let t = if along_x {
                    y - surface.axis
                } else {
                    x - surface.axis
                };
                base[j * nx + i] = r * r - t * t;
                over[j * nx + i] = 2.0 * r.max(0.5);
            }
        }
        let rise = run_range(&base, nx, ny);
        let edge = run_range(&g.sd, nx, ny);
        let flat = vec![0u8; rise.min.len()];
        Self::Revolve {
            g,
            v: surface.v,
            base,
            over,
            values: vec![0.0; nx * ny],
            rise_min: rise.min,
            rise_max: rise.max,
            edge_min: edge.min,
            edge_max: edge.max,
            flat,
        }
    }

    fn cut(&mut self, level: f64, cbox: Option<CellBox>) -> Vec<Vec<Point>> {
        match self {
            LevelCutter::Inset {
                g,
                depth,
                rxy,
                rz,
                range_min,
                range_max,
                flat,
            } => {
                let drop = inset_at(*depth, *rxy, *rz, level);
                if let Some(cb) = cbox {
                    let i0 = cb.i0.saturating_sub(1);
                    let i1 = (g.nx - 1).min(cb.i1 + 1);
                    let j0 = cb.j0.saturating_sub(1);
                    let j1 = (g.ny - 1).min(cb.j1 + 1);
                    let nx = i1 - i0 + 1;
                    let ny = j1 - j0 + 1;
                    let mut values = vec![0.0; nx * ny];
                    for j in 0..ny {
                        for i in 0..nx {
                            let gi = (i + i0) as isize;
                            let gj = (j + j0) as isize;
                            let sd = g.sd[(j + j0) * g.nx + (i + i0)];
                            let v = (sd - drop).min(sd);
                            let box_clip = (gi - cb.i0 as isize)
                                .min(cb.i1 as isize - gi)
                                .min(gj - cb.j0 as isize)
                                .min(cb.j1 as isize - gj)
                                as f64;
                            values[j * nx + i] = v.min(g.step * box_clip);
                        }
                    }
                    let field = Field {
                        values: &values,
                        nx,
                        ny,
                        x0: g.x0 + i0 as f64 * g.step,
                        y0: g.y0 + j0 as f64 * g.step,
                        step: g.step,
                    };
                    contour_outlines(&field, 0.0, 0.04, None)
                } else {
                    for k in 0..flat.len() {
                        flat[k] = if range_min[k] - drop >= 0.0 || range_max[k] - drop < 0.0 {
                            1
                        } else {
                            0
                        };
                    }
                    let field = Field {
                        values: &g.sd,
                        nx: g.nx,
                        ny: g.ny,
                        x0: g.x0,
                        y0: g.y0,
                        step: g.step,
                    };
                    contour_outlines(&field, drop, 0.04, Some(flat))
                }
            }
            LevelCutter::Revolve {
                g,
                v,
                base,
                over,
                values,
                rise_min,
                rise_max,
                edge_min,
                edge_max,
                flat,
            } => {
                let nx = g.nx;
                let runs = runs_of(nx);
                let drop = (level / v.max(1e-6)).powi(2);
                for k in 0..flat.len() {
                    let out = rise_max[k] - drop < 0.0 || edge_max[k] < 0.0;
                    let within = rise_min[k] - drop >= 0.0 && edge_min[k] >= 0.0;
                    flat[k] = if out || within { 1 } else { 0 };
                    if flat[k] != 0 {
                        continue;
                    }
                    let r = k % runs;
                    let j = (k - r) / runs;
                    let start = j * nx + r * RUN;
                    let end = j * nx + (nx - 1).min((r + 1) * RUN);
                    for q in start..=end {
                        values[q] = ((base[q] - drop) / over[q]).min(g.sd[q]);
                        values[q + nx] = ((base[q + nx] - drop) / over[q + nx]).min(g.sd[q + nx]);
                    }
                }
                let field = Field {
                    values,
                    nx: g.nx,
                    ny: g.ny,
                    x0: g.x0,
                    y0: g.y0,
                    step: g.step,
                };
                contour_outlines(&field, 0.0, 0.04, Some(flat))
            }
        }
    }
}

fn thin_boxes(g: &Grid) -> Vec<ThinBox> {
    let nx = g.nx;
    let ny = g.ny;
    let reach = (THIN_REACH / g.step).ceil() as usize;
    let mut wide = vec![0u8; nx * ny];
    let mut near = vec![0u8; nx * ny];
    let mut count = vec![0i32; nx.max(ny) + 1];
    for j in 0..ny {
        count[0] = 0;
        for i in 0..nx {
            count[i + 1] = count[i] + if g.sd[j * nx + i] >= THIN { 1 } else { 0 };
        }
        for i in 0..nx {
            wide[j * nx + i] = if count[nx.min(i + reach + 1)] > count[i.saturating_sub(reach)] {
                1
            } else {
                0
            };
        }
    }
    for i in 0..nx {
        count[0] = 0;
        for j in 0..ny {
            count[j + 1] = count[j] + wide[j * nx + i] as i32;
        }
        for j in 0..ny {
            near[j * nx + i] = if count[ny.min(j + reach + 1)] > count[j.saturating_sub(reach)] {
                1
            } else {
                0
            };
        }
    }
    let is_thin = |k: usize| g.sd[k] > 0.0 && near[k] == 0;
    let mut seen = vec![0u8; nx * ny];
    let grow = (THIN_MARGIN / g.step).ceil() as usize;
    let mut boxes: Vec<ThinBox> = Vec::new();
    for start in 0..(nx * ny) {
        if seen[start] != 0 || !is_thin(start) {
            continue;
        }
        let mut i0 = nx;
        let mut i1 = 0usize;
        let mut j0 = ny;
        let mut j1 = 0usize;
        let mut top = 0.0f64;
        let mut cells = 0usize;
        let mut stack = vec![start];
        seen[start] = 1;
        while let Some(k) = stack.pop() {
            let i = k % nx;
            let j = (k - i) / nx;
            cells += 1;
            top = top.max(g.h[k]);
            i0 = i0.min(i);
            i1 = i1.max(i);
            j0 = j0.min(j);
            j1 = j1.max(j);
            let neighbors = [
                if i > 0 { Some(k - 1) } else { None },
                if i + 1 < nx { Some(k + 1) } else { None },
                if j > 0 { Some(k - nx) } else { None },
                if j + 1 < ny { Some(k + nx) } else { None },
            ];
            for n in neighbors.into_iter().flatten() {
                if seen[n] == 0 && is_thin(n) {
                    seen[n] = 1;
                    stack.push(n);
                }
            }
        }
        if (cells as f64) * g.step * g.step < 2.0 {
            continue;
        }
        boxes.push(ThinBox {
            cell: CellBox {
                i0: i0.saturating_sub(grow),
                i1: (nx - 1).min(i1 + grow),
                j0: j0.saturating_sub(grow),
                j1: (ny - 1).min(j1 + grow),
            },
            top,
        });
    }
    let mut a = 0;
    while a < boxes.len() {
        let mut b = a + 1;
        while b < boxes.len() {
            let p = boxes[a];
            let q = boxes[b];
            if p.cell.i0 > q.cell.i1
                || q.cell.i0 > p.cell.i1
                || p.cell.j0 > q.cell.j1
                || q.cell.j0 > p.cell.j1
            {
                b += 1;
                continue;
            }
            boxes[a] = ThinBox {
                cell: CellBox {
                    i0: p.cell.i0.min(q.cell.i0),
                    i1: p.cell.i1.max(q.cell.i1),
                    j0: p.cell.j0.min(q.cell.j0),
                    j1: p.cell.j1.max(q.cell.j1),
                },
                top: p.top.max(q.top),
            };
            boxes.remove(b);
            b = a + 1;
        }
        a += 1;
    }
    boxes
}

#[allow(clippy::too_many_arguments)]
fn rim_point(
    g: &Grid,
    c0: usize,
    c1: usize,
    surface: &Surface,
    sd: &[f64],
    h: &[f64],
    inside: usize,
    outside: usize,
    xy: &mut [f64],
    n: usize,
) -> usize {
    let y_in = g.y0 + inside as f64 * g.step;
    let y =
        y_in + ((g.y0 + outside as f64 * g.step - y_in) * sd[inside]) / (sd[inside] - sd[outside]);
    let mut top = 0.0f64;
    for c in c0..=c1 {
        top = top.max(surface_height(surface, g.x0 + c as f64 * g.step, y, 0.0));
    }
    xy[n] = h[inside].min(top);
    xy[n + 1] = y;
    n + 2
}

fn column_loops(g: &Grid, c0: usize, c1: usize, surface: &Surface) -> Vec<Vec<Point>> {
    let mut loops = Vec::new();
    let mut sd = vec![f64::NEG_INFINITY; g.ny];
    let mut h = vec![0.0; g.ny];
    for j in 0..g.ny {
        for c in c0..=c1 {
            let k = j * g.nx + c;
            if g.sd[k] > sd[j] {
                sd[j] = g.sd[k];
            }
            if g.sd[k] > 0.0 && g.h[k] > h[j] {
                h[j] = g.h[k];
            }
        }
    }
    let mut xy = vec![0.0; 4 * (g.ny + 2)];
    let mut j = 0;
    while j < g.ny {
        if sd[j] <= 0.0 {
            j += 1;
            continue;
        }
        let j0 = j;
        while j < g.ny && sd[j] > 0.0 {
            j += 1;
        }
        let j1 = j - 1;
        let mut n = 0;
        if j0 > 0 {
            n = rim_point(g, c0, c1, surface, &sd, &h, j0, j0 - 1, &mut xy, n);
        } else {
            xy[n] = h[j0];
            xy[n + 1] = g.y0 + j0 as f64 * g.step;
            n += 2;
        }
        for k in j0..=j1 {
            xy[n] = h[k];
            xy[n + 1] = g.y0 + k as f64 * g.step;
            n += 2;
        }
        if j1 + 1 < g.ny {
            n = rim_point(g, c0, c1, surface, &sd, &h, j1, j1 + 1, &mut xy, n);
        } else {
            xy[n] = h[j1];
            xy[n + 1] = g.y0 + j1 as f64 * g.step;
            n += 2;
        }
        let mut top = f64::NEG_INFINITY;
        let mut k = 0;
        while k < n {
            top = top.max(xy[k]);
            k += 2;
        }
        if top < 0.05 {
            continue;
        }
        let mut m = n;
        let mut k = n;
        while k >= 2 {
            k -= 2;
            xy[m] = -xy[k];
            xy[m + 1] = xy[k + 1];
            m += 2;
        }
        loops.push(simplified_loop(&xy, n, 0.04));
    }
    loops
}

fn levels(flat: f64, round: f64, steps: usize) -> Vec<f64> {
    (1..steps)
        .map(|k| flat + round * ((k as f64 / steps as f64) * std::f64::consts::FRAC_PI_2).sin())
        .collect()
}

pub fn build_volume(def: &AvatarDefinition, volume: f64, body: Option<&BodyAnalysis>) -> Volume {
    let owned_body;
    let body = match body {
        Some(b) => b,
        None => {
            owned_body = analyze_body(&def.body.path, true).expect("valid avatar path");
            &owned_body
        }
    };
    let outlines: Vec<_> = body.subpaths.iter().filter(|s| !s.hole).collect();
    let holes: Vec<_> = body.subpaths.iter().filter(|s| s.hole).collect();
    let v = if volume.is_finite() {
        volume.max(0.0)
    } else {
        1.0
    };
    let x_axis = revolve_axis(body);

    let parts: Vec<VolumePart> = outlines
        .iter()
        .map(|o| {
            let cuts: Vec<_> = holes
                .iter()
                .filter(|h| h.probe.is_some_and(|[px, py]| is_inside(&o.polys, px, py)))
                .collect();
            let mut polys = o.polys.clone();
            for h in &cuts {
                polys.extend(h.polys.iter().cloned());
            }
            let b = bounds(&o.polys);
            let center: Point = [(b.min_x + b.max_x) / 2.0, (b.min_y + b.max_y) / 2.0];
            let min_dim = (b.max_x - b.min_x).min(b.max_y - b.min_y);
            let step = (min_dim / 24.0).clamp(0.25, 0.45);

            let mut kind = PartKind::Inflate;
            let mut profile: Option<Profile> = None;
            if let Some(xa) = x_axis {
                profile = revolve_profile(&polys, false, b.min_x, b.max_x, xa);
                if profile.is_some() {
                    kind = PartKind::RevolveX;
                }
            } else if outlines.len() > 1 && cuts.is_empty() {
                profile = revolve_profile(&polys, true, b.min_y, b.max_y, center[0]);
                if profile.is_some() {
                    kind = PartKind::RevolveY;
                }
            }

            let index = EdgeIndex::new(&polys, b);
            let (thickness, depth, rxy, rz, axis) =
                if kind == PartKind::Inflate || profile.is_none() {
                    let thickness = grid_thickness(&polys, b, step.max(0.6), &index);
                    let depth = part_depth(thickness, b, v);
                    let rxy = (thickness / 2.0).min(depth / 2.0) * 0.9;
                    let rz = (depth / 2.0) * 0.85;
                    (thickness, depth, rxy, rz, 0.0)
                } else {
                    let axis = if kind == PartKind::RevolveX {
                        x_axis.unwrap()
                    } else {
                        center[0]
                    };
                    let radius = profile
                        .as_ref()
                        .unwrap()
                        .r
                        .iter()
                        .copied()
                        .fold(f64::NEG_INFINITY, f64::max);
                    (2.0 * radius, 2.0 * radius * v, 0.0, 0.0, axis)
                };

            let surface = Surface {
                kind,
                depth,
                rxy,
                rz,
                profile,
                axis,
                v,
            };
            let filled = EdgeBands::new(&polys);

            let mut core_d = o.d.clone();
            for h in &cuts {
                core_d.push_str(&h.d);
            }
            let core = VolumeSlice {
                axis: SliceAxis::Z,
                at: 0.0,
                d: core_d.clone(),
                loops: polys.clone(),
                even_odd: false,
                box_: Box2D {
                    x: b.min_x,
                    y: b.min_y,
                    w: b.max_x - b.min_x,
                    h: b.max_y - b.min_y,
                },
                inset: 0.0,
            };
            let mut z_slices = vec![core];
            let mut x_slices = Vec::new();
            let half = depth / 2.0;
            if half > 0.05 {
                let mut g = sample_grid(&polys, b, step, &index);
                sample_heights(&mut g, &surface);
                let steps = if kind == PartKind::Inflate {
                    (js_round(rz / 0.8) as usize).clamp(4, 14)
                } else {
                    (js_round(half / 1.1) as usize).clamp(5, 18)
                };
                let mut ls = if kind == PartKind::Inflate {
                    let mut v = vec![half - rz];
                    v.extend(levels(half - rz, rz, steps));
                    v
                } else {
                    levels(0.0, half, steps)
                };
                let mut cutter = if kind == PartKind::Inflate {
                    LevelCutter::inset(&g, depth, rxy, rz)
                } else {
                    LevelCutter::revolve(&g, &surface)
                };
                let mut add_level = |level: f64, cbox: Option<CellBox>| -> bool {
                    let loops = cutter.cut(level, cbox);
                    if loops.is_empty() {
                        return false;
                    }
                    let mut inset = f64::INFINITY;
                    let mut k = 0usize;
                    for lp in &loops {
                        for p in lp {
                            if k % 3 == 0 {
                                inset = inset.min(index.distance(p[0], p[1]));
                            }
                            k += 1;
                        }
                    }
                    let d = loops_to_path(&loops);
                    let box_ = loop_box(&loops);
                    z_slices.push(VolumeSlice {
                        axis: SliceAxis::Z,
                        at: level,
                        d: d.clone(),
                        loops: loops.clone(),
                        even_odd: true,
                        box_,
                        inset,
                    });
                    z_slices.push(VolumeSlice {
                        axis: SliceAxis::Z,
                        at: -level,
                        d,
                        loops,
                        even_odd: true,
                        box_,
                        inset,
                    });
                    true
                };
                let mut used = vec![0.0];
                for level in ls.drain(..) {
                    if level >= 0.02 && add_level(level, None) {
                        used.push(level);
                    }
                }
                let thin = if kind == PartKind::Inflate {
                    thin_boxes(&g)
                } else {
                    Vec::new()
                };
                for tb in thin {
                    for k in 1..used.len() {
                        if used[k - 1] >= tb.top {
                            break;
                        }
                        let a = used[k - 1];
                        let gap = used[k] - a;
                        let m = ((gap / FINE_Z - 1e-9).ceil() as usize).max(1);
                        for q in 1..m {
                            let lvl = a + (gap * q as f64) / m as f64;
                            if lvl >= tb.top {
                                break;
                            }
                            add_level(lvl, Some(tb.cell));
                        }
                    }
                }
                z_slices.sort_by(|m, n| m.at.total_cmp(&n.at));

                let width = b.max_x - b.min_x;
                let every =
                    1usize.max(js_round(1.1f64.max(width / MAX_X_SLICES) / g.step) as usize);
                let before = (every - 1) / 2;
                let mut i = 1;
                while i + 1 < g.nx {
                    let c0 = i.saturating_sub(before);
                    let c1 = (g.nx - 1).min((i + every).saturating_sub(before + 1));
                    let loops = column_loops(&g, c0, c1, &surface);
                    if !loops.is_empty() {
                        let d = loops_to_path(&loops);
                        let box_ = loop_box(&loops);
                        x_slices.push(VolumeSlice {
                            axis: SliceAxis::X,
                            at: g.x0 + i as f64 * g.step,
                            d,
                            loops,
                            even_odd: true,
                            box_,
                            inset: 0.0,
                        });
                    }
                    i += every;
                }
            }

            let part_axis = match kind {
                PartKind::RevolveX => x_axis,
                PartKind::RevolveY => Some(center[0]),
                PartKind::Inflate => None,
            };

            VolumePart {
                kind,
                d: core_d,
                polys,
                bounds: b,
                center,
                thickness,
                depth,
                rxy,
                rz,
                axis: part_axis,
                z_slices,
                x_slices,
                surface,
                filled,
                index,
            }
        })
        .collect();

    let eye_scale = boosted_eye_scale(body, def.eyes);
    let centers = eye_centers(def.eyes);
    let mut eye_part = 0usize;
    let mut best_z = f64::NEG_INFINITY;
    for (i, part) in parts.iter().enumerate() {
        let z0 = part.height(centers[0][0], centers[0][1]);
        let z1 = part.height(centers[1][0], centers[1][1]);
        if z0 <= 0.0 || z1 <= 0.0 {
            continue;
        }
        let z = z0.min(z1);
        if z > best_z {
            best_z = z;
            eye_part = i;
        }
    }
    let host = parts.get(eye_part);
    let w = (EYE_W * eye_scale) / 2.0 + GAZE_X * eye_scale;
    let hh = (EYE_H * eye_scale) / 2.0 + GAZE_Y * eye_scale;
    let eye_z = [0, 1].map(|idx| {
        let [x, y] = centers[idx];
        let mut top = 0.0f64;
        for fx in [-1.0, -0.5, 0.0, 0.5, 1.0] {
            for fy in [-1.0, -0.5, 0.0, 0.5, 1.0] {
                if let Some(h) = host {
                    top = top.max(h.height(x + fx * w, y + fy * hh));
                }
            }
        }
        top
    });

    let eye_planes = [0, 1].map(|idx| {
        let [x, y] = centers[idx];
        match host {
            None => EyePlane {
                x,
                y,
                z: 0.0,
                dzdx: 0.0,
                dzdy: 0.0,
            },
            Some(h) => {
                let e = 0.75;
                let dzdx = (h.height(x + e, y) - h.height(x - e, y)) / (2.0 * e);
                let dzdy = (h.height(x, y + e) - h.height(x, y - e)) / (2.0 * e);
                EyePlane {
                    x,
                    y,
                    z: h.height(x, y),
                    dzdx,
                    dzdy,
                }
            }
        }
    });

    Volume {
        parts,
        bounds: body.bounds,
        eye_part,
        eye_z,
        eye_scale,
        eye_planes,
        relief: Vec::new(),
        max_relief: 0.0,
    }
}

pub fn boosted_eye_scale(body: &BodyAnalysis, eyes: AvatarEyes) -> f64 {
    for k in [EYE_BOOST, 1.38, 1.3, 1.22, 1.15, 1.08] {
        let scaled = AvatarEyes {
            scale: eyes.scale * k,
            ..eyes
        };
        if drawn_eyes_fit(&body.polys, scaled, 0.0, 0.0, EYE_BOOST_PAD).is_none() {
            return eyes.scale * k;
        }
    }
    eyes.scale
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceRoom {
    pub boost: f64,
    pub clearance: f64,
    pub gaze: GazeRange,
    pub ok: bool,
}

pub fn face_room(def: &AvatarDefinition, body: Option<&BodyAnalysis>) -> FaceRoom {
    let owned_body;
    let body = match body {
        Some(b) => b,
        None => {
            owned_body = analyze_body(&def.body.path, true).expect("valid avatar path");
            &owned_body
        }
    };
    let scale = boosted_eye_scale(body, def.eyes);
    let eyes = AvatarEyes { scale, ..def.eyes };
    let clearance = eye_clearance(&body.polys, eyes);
    let gaze = gaze_range(&body.polys, eyes);
    let boost = js_round((scale / def.eyes.scale) * 100.0) / 100.0;
    let min_gaze = gaze.left.min(gaze.right).min(gaze.up).min(gaze.down);
    let ok = boost >= EYE_BOOST - 1e-9 && clearance >= FACE_ROOM_TARGET && min_gaze == 1.0;
    FaceRoom {
        boost,
        clearance,
        gaze,
        ok,
    }
}
