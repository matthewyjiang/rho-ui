//! Definition v2 details: colored features and the mouth, laid onto the inferred body surface.
//!
//! A feature is a region of the front surface, seen straight from the front. It belongs to one body
//! part and ends where another part covers that one. To draw it, the stretch of the region that
//! faces the viewer is cut out and its outline lifted to the surface, so it bends with the body and
//! a raised one keeps a solid silhouette. A feature that traces a whole part colors all of it.

use crate::contour::{Field, contour_outlines};
use crate::distance::EdgeIndex;
use crate::path::{Bounds, EdgeBands, Point, bounds, is_inside};
use crate::render::{ViewBasis, facing_of, project_point};
use crate::types::{AvatarDefinition, AvatarFeature, AvatarMouth, BODY_FILL};
use crate::validate::{BodyAnalysis, analyze_body};
use crate::volume::{Volume, VolumePart};

/// Longest outline edge before it is split, so straight edges bend with the surface too.
const MAX_EDGE: f64 = 1.5;
/// Reach of the finite difference behind a surface normal (as for the eye planes).
const SLOPE_REACH: f64 = 0.75;
/// How far a surface has to face the viewer to count as seen, 0..1.
const HORIZON: f64 = 0.02;
/// Facing (0..1) in the units of a distance, so that both can bound the same region.
const FACING_SCALE: f64 = 4.0;
/// How fast a colored part's sections draw back from a seam: enough for a view 45 degrees across it.
const SEAM_SLOPE: f64 = 1.5;
/// How far from the part's own edge that starts, viewBox units.
const EDGE_WALL: f64 = 2.0;
/// How far the color of a whole part reaches past its outline in the paint map, viewBox units:
/// material surfaces are a little rounder than the outline.
const BLEED: f64 = 3.0;

#[derive(Debug, Clone, PartialEq)]
pub enum Fill {
    /// The avatar's effective body color.
    Body,
    /// The eye color.
    Ink,
    Hex(String),
}

impl Fill {
    pub fn hex<'a>(&'a self, body: &'a str, ink: &'a str) -> &'a str {
        match self {
            Fill::Body => body,
            Fill::Ink => ink,
            Fill::Hex(hex) => hex,
        }
    }
}

pub type Loops = Vec<Vec<Point>>;

/// Features and mouth as seen from the front, for materials that project them onto their surface.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfacePaint {
    /// Changes exactly when the drawing does.
    pub key: String,
    /// `(#rrggbb, outlines)` for the front, bottom first, to be filled nonzero.
    pub layers: Vec<(String, Loops)>,
    /// The same for the back, which shows only parts that are colored as a whole.
    pub back: Vec<(String, Loops)>,
    /// The mouth among them, which fur has to keep clear of.
    pub mouth: Option<MouthShape>,
}

#[derive(Debug, Clone, Copy)]
struct SurfacePoint {
    x: f64,
    y: f64,
    z: f64,
    dzdx: f64,
    dzdy: f64,
}

/// The region and the surface under it, sampled on a grid.
#[derive(Debug, Clone)]
struct Patch {
    x0: f64,
    y0: f64,
    step: f64,
    nx: usize,
    ny: usize,
    /// Distance into the region, negative outside.
    inside: Vec<f64>,
    surface: Vec<SurfacePoint>,
}

/// Cross-sections of a part that is colored as a whole.
#[derive(Debug, Clone)]
pub struct Skin {
    /// The volume part these replace.
    pub part: usize,
    /// `(z, outlines in x and y)`; each also stands for its mirror image at `-z`.
    pub z: Vec<(f64, Loops)>,
    /// `(x, outlines in z and y)`.
    pub x: Vec<(f64, Loops)>,
    /// The part's area in the paint map.
    area: Loops,
}

#[derive(Debug, Clone)]
pub struct Piece {
    pub fill: Fill,
    /// Earlier pieces this one overlaps, and so has to be painted after.
    pub under: Vec<usize>,
    pub skin: Option<Skin>,
    polys: Loops,
    raise: f64,
    host: usize,
    anchor: Point,
    outline: Vec<Vec<SurfacePoint>>,
    patch: Patch,
    /// Highest point of the surface inside the region.
    crest: f64,
    x_range: [f64; 2],
}

/// Outer loops clockwise on screen, holes against them, so that nonzero fills what even-odd would.
fn wound(mut loops: Loops) -> Loops {
    let original = loops.clone();
    for (i, l) in loops.iter_mut().enumerate() {
        let n = l.len();
        let area: f64 = (0..n)
            .map(|k| l[k][0] * l[(k + 1) % n][1] - l[(k + 1) % n][0] * l[k][1])
            .sum();
        let depth = original
            .iter()
            .enumerate()
            .filter(|(j, o)| *j != i && is_inside(std::slice::from_ref(o), l[0][0], l[0][1]))
            .count();
        if (area > 0.0) != depth.is_multiple_of(2) {
            l.reverse();
        }
    }
    loops
}

fn area(l: &[Point]) -> f64 {
    let n = l.len();
    (0..n)
        .map(|k| l[k][0] * l[(k + 1) % n][1] - l[(k + 1) % n][0] * l[k][1])
        .sum::<f64>()
        .abs()
        / 2.0
}

/// Distance into an outline, negative outside.
struct Region {
    filled: EdgeBands,
    index: EdgeIndex,
}

impl Region {
    fn new(polys: &[Vec<Point>]) -> Self {
        Self {
            filled: EdgeBands::new(polys),
            index: EdgeIndex::new(polys, bounds(polys)),
        }
    }

    fn depth(&self, [x, y]: Point) -> f64 {
        let d = self.index.distance(x, y);
        if self.filled.winding(x, y) != 0 {
            d
        } else {
            -d
        }
    }
}

/// A grid around `b` and a value at each of its points.
fn sample<T>(b: Bounds, step: f64, f: impl Fn(Point) -> T) -> (Point, usize, usize, Vec<T>) {
    let origin = [b.min_x - 2.0 * step, b.min_y - 2.0 * step];
    let nx = ((b.max_x - b.min_x) / step).ceil() as usize + 5;
    let ny = ((b.max_y - b.min_y) / step).ceil() as usize + 5;
    let values = (0..nx * ny)
        .map(|i| {
            f([
                origin[0] + (i % nx) as f64 * step,
                origin[1] + (i / nx) as f64 * step,
            ])
        })
        .collect();
    (origin, nx, ny, values)
}

/// The outlines of where a field is positive.
fn contours(b: Bounds, step: f64, f: impl Fn(Point) -> f64) -> Loops {
    let ([x0, y0], nx, ny, values) = sample(b, step, f);
    contour_outlines(
        &Field {
            values: &values,
            nx,
            ny,
            x0,
            y0,
            step,
        },
        0.0,
        0.02,
        None,
    )
}

/// The part under most of an outline, and whether another one covers it anywhere.
fn host_of(vol: &Volume, polys: &[Vec<Point>]) -> (usize, bool) {
    let filled = EdgeBands::new(polys);
    let (_, _, _, tops) = sample(bounds(polys), 0.6, |[x, y]| {
        if filled.winding(x, y) == 0 {
            return None;
        }
        let heights = vol.parts.iter().map(|p| p.height(x, y)).enumerate();
        heights
            .filter(|(_, h)| *h > 0.0)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    });
    let mut votes = vec![0usize; vol.parts.len()];
    for i in tops.into_iter().flatten() {
        votes[i] += 1;
    }
    let host = (0..votes.len())
        .rev()
        .max_by_key(|&i| votes[i])
        .unwrap_or(0);
    (
        host,
        votes.iter().enumerate().any(|(i, n)| i != host && *n > 0),
    )
}

/// How far a part stands above every other one.
fn lead(vol: &Volume, host: usize, [x, y]: Point) -> f64 {
    let others = vol.parts.iter().enumerate().filter(|(i, _)| *i != host);
    vol.parts[host].height(x, y) - others.map(|(_, p)| p.height(x, y)).fold(0.0, f64::max)
}

/// Whether an outline is that of a whole part, give or take a unit.
fn traces(polys: &[Vec<Point>], part: &VolumePart) -> bool {
    let (a, b) = (bounds(polys), part.bounds);
    let near = |p: f64, q: f64| (p - q).abs() <= 1.0;
    let size = |l: &[Vec<Point>]| l.first().map_or(0.0, |l| area(l));
    near(a.min_x, b.min_x)
        && near(a.max_x, b.max_x)
        && near(a.min_y, b.min_y)
        && near(a.max_y, b.max_y)
        && (size(polys) / size(&part.polys) - 1.0).abs() < 0.05
}

/// The surface a feature lies on: its part, with every raised feature on top.
struct Ground<'a> {
    part: &'a VolumePart,
    relief: &'a Volume,
    /// Where a point just off the part looks for its height.
    anchor: Point,
}

impl Ground<'_> {
    /// Height of the part alone.
    fn base(&self, [x, y]: Point) -> f64 {
        // A point off the part takes the nearest height toward the anchor, in small steps first: one
        // on the very edge has to end up level with its neighbors.
        (0..=24)
            .map(|k| {
                let t = (k as f64 / 24.0).powi(3);
                self.part
                    .height(x + (self.anchor[0] - x) * t, y + (self.anchor[1] - y) * t)
            })
            .find(|h| *h > 0.0)
            .unwrap_or(0.0)
    }

    fn height(&self, p: Point) -> f64 {
        self.base(p) + self.relief.relief(p[0], p[1])
    }

    fn point(&self, [x, y]: Point) -> SurfacePoint {
        let base = self.base([x, y]);
        let slope = |dx: f64, dy: f64| {
            let ahead = self.part.height(x + dx, y + dy);
            let behind = self.part.height(x - dx, y - dy);
            // A step off the part says nothing about it: measure from the side that is on it.
            let own = match (ahead > 0.0, behind > 0.0) {
                (true, true) => (ahead - behind) / (2.0 * SLOPE_REACH),
                (true, false) => (ahead - base) / SLOPE_REACH,
                (false, true) => (base - behind) / SLOPE_REACH,
                (false, false) => 0.0,
            };
            own + (self.relief.relief(x + dx, y + dy) - self.relief.relief(x - dx, y - dy))
                / (2.0 * SLOPE_REACH)
        };
        SurfacePoint {
            x,
            y,
            z: base + self.relief.relief(x, y),
            dzdx: slope(SLOPE_REACH, 0.0),
            dzdy: slope(0.0, SLOPE_REACH),
        }
    }
}

fn densify(poly: &[Point]) -> Vec<Point> {
    let mut out = Vec::with_capacity(poly.len() * 2);
    for (i, &a) in poly.iter().enumerate() {
        let b = poly[(i + 1) % poly.len()];
        let n = ((b[0] - a[0]).hypot(b[1] - a[1]) / MAX_EDGE)
            .ceil()
            .max(1.0) as usize;
        for k in 0..n {
            let t = k as f64 / n as f64;
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
    }
    out
}

/// A point well inside a region.
fn middle(polys: &[Vec<Point>]) -> Point {
    let b = bounds(polys);
    let region = Region::new(polys);
    let step = ((b.max_x - b.min_x).max(b.max_y - b.min_y) / 24.0).max(0.2);
    let ([x0, y0], nx, _, depths) = sample(b, step, |p| region.depth(p));
    let best = (0..depths.len())
        .max_by(|&i, &j| depths[i].total_cmp(&depths[j]))
        .unwrap_or(0);
    [
        x0 + (best % nx) as f64 * step,
        y0 + (best / nx) as f64 * step,
    ]
}

fn piece(
    fill: Fill,
    polys: Loops,
    raise: f64,
    host: usize,
    relief: &Volume,
    pieces: &[Piece],
) -> Piece {
    let ground = Ground {
        part: &relief.parts[host],
        relief,
        anchor: middle(&polys),
    };
    let b = bounds(&polys);
    let step = ((b.max_x - b.min_x).max(b.max_y - b.min_y) / 44.0).clamp(0.3, 1.0);
    let region = Region::new(&polys);
    let ([x0, y0], nx, ny, nodes) = sample(b, step, |p| (region.depth(p), ground.point(p)));
    let (inside, surface): (Vec<f64>, Vec<SurfacePoint>) = nodes.into_iter().unzip();
    let crest = inside
        .iter()
        .zip(&surface)
        .filter(|(d, _)| **d >= 0.0)
        .map(|(_, p)| p.z)
        .fold(ground.point(ground.anchor).z, f64::max);
    let under = pieces
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            let o = bounds(&p.polys);
            b.min_x < o.max_x && o.min_x < b.max_x && b.min_y < o.max_y && o.min_y < b.max_y
        })
        .map(|(i, _)| i)
        .collect();
    Piece {
        fill,
        under,
        skin: None,
        raise,
        host,
        anchor: ground.anchor,
        outline: polys
            .iter()
            .map(|l| densify(l).into_iter().map(|p| ground.point(p)).collect())
            .collect(),
        patch: Patch {
            x0,
            y0,
            step,
            nx,
            ny,
            inside,
            surface,
        },
        crest,
        x_range: [b.min_x, b.max_x],
        polys,
    }
}

/// The cross-sections of a part, cut back to where no other part covers it.
fn skin(vol: &Volume, host: usize, polys: &Loops) -> Skin {
    let part = &vol.parts[host];
    let region = Region::new(polys);
    let own = Region::new(&part.polys);
    let b = bounds(polys);
    let step = ((b.max_x - b.min_x).max(b.max_y - b.min_y) / 90.0).clamp(0.25, 0.6);
    let z = part
        .z_slices
        .iter()
        .filter(|s| s.at >= 0.0)
        .map(|s| {
            let loops = if s.at == 0.0 {
                polys.clone()
            } else {
                let section = Region::new(&s.loops);
                contours(b, step, |p| {
                    let above = part.height(p[0], p[1]) - s.at;
                    // Toward a seam with another part, a deeper section draws back under the
                    // surface: its cut edge would show in steps between that part's own sections.
                    let nearest = lead(vol, host, p);
                    let seam = if nearest < part.height(p[0], p[1]) {
                        nearest - SEAM_SLOPE * above
                    } else {
                        f64::INFINITY
                    };
                    region.depth(p).min(section.depth(p)).min(seam)
                })
            };
            (s.at, wound(loops))
        })
        .collect();
    let x = part
        .x_slices
        .iter()
        .map(|s| {
            let mut loops: Loops = Vec::new();
            // Rows of the section: y, its half depth, and the half depth of the hollow in it that
            // keeps it away from a seam, as for the sections above.
            let mut run: Vec<[f64; 3]> = Vec::new();
            let band = |rows: &[[f64; 3]], k: usize| -> Vec<Point> {
                let right = rows.iter().map(|r| [r[k], r[0]]);
                let left = rows.iter().rev().map(|r| [-r[k], r[0]]);
                right.chain(left).collect()
            };
            let rows = ((b.max_y - b.min_y) / step).ceil() as usize + 1;
            for k in 0..=rows {
                let y = b.min_y + k as f64 * step;
                let h = part.height(s.at, y);
                if k < rows && region.depth([s.at, y]) >= 0.0 && h > 0.0 {
                    let nearest = lead(vol, host, [s.at, y]);
                    let hollow = if nearest < h {
                        h - nearest / SEAM_SLOPE
                    } else {
                        0.0
                    };
                    // The part's own edge is seen, so it keeps its wall.
                    let wall = 3.0 * (own.depth([s.at, y]) - EDGE_WALL).max(0.0);
                    run.push([y, h, hollow.min(wall).clamp(0.0, 0.98 * h)]);
                } else if !run.is_empty() {
                    if run.len() > 1 {
                        loops.push(band(&run, 1));
                        for hollow in run.split(|r| r[2] <= 0.0).filter(|r| r.len() > 1) {
                            loops.push(band(hollow, 2));
                        }
                    }
                    run.clear();
                }
            }
            (s.at, wound(loops))
        })
        .collect();

    // In the paint map the part's color runs on past the body's edge, up to where another part
    // is nearer.
    let others: Vec<Region> = vol
        .parts
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != host)
        .map(|(_, p)| Region::new(&p.polys))
        .collect();
    let around = Bounds {
        min_x: b.min_x - BLEED,
        min_y: b.min_y - BLEED,
        max_x: b.max_x + BLEED,
        max_y: b.max_y + BLEED,
    };
    let area = contours(around, step, |p| {
        let mine = own.depth(p);
        let theirs = others
            .iter()
            .map(|o| o.depth(p))
            .fold(f64::NEG_INFINITY, f64::max);
        if mine <= 0.0 || theirs <= 0.0 {
            (mine - theirs.min(0.0))
                .max(mine.min(0.0) - theirs)
                .min(mine + BLEED)
        } else {
            lead(vol, host, p)
        }
    });
    Skin {
        part: host,
        z,
        x,
        area: wound(area),
    }
}

/// Lay a validated definition's features onto its volume; `volume` is the depth factor (1 = default).
/// Also returns the volume with the raised ones on it.
pub fn build_features(
    features: &[AvatarFeature],
    fill_of: impl Fn(&str) -> Fill,
    vol: &Volume,
    volume: f64,
) -> (Vec<Piece>, Option<Volume>) {
    struct Placed {
        fill: Fill,
        polys: Loops,
        raise: f64,
        host: usize,
        whole: bool,
    }
    let mut placed: Vec<Placed> = Vec::new();
    for feature in features {
        let Ok(BodyAnalysis { subpaths, .. }) = analyze_body(&feature.path, true) else {
            continue;
        };
        // Each outline is placed by itself, so a pair of ears needs only one feature.
        for outline in subpaths.iter().filter(|s| !s.hole) {
            let mut polys = outline.polys.clone();
            for hole in subpaths.iter().filter(|s| s.hole) {
                if hole
                    .probe
                    .is_some_and(|[x, y]| is_inside(&outline.polys, x, y))
                {
                    polys.extend(hole.polys.iter().cloned());
                }
            }
            let (host, covered) = host_of(vol, &polys);
            let whole = traces(&polys, &vol.parts[host]);
            if whole {
                polys = vol.parts[host].polys.clone();
            }
            if covered {
                let region = Region::new(&polys);
                let b = bounds(&polys);
                let step = ((b.max_x - b.min_x).max(b.max_y - b.min_y) / 120.0).clamp(0.15, 0.4);
                polys = contours(b, step, |p| region.depth(p).min(lead(vol, host, p)));
                polys.retain(|l| area(l) > 1.0);
            }
            if polys.is_empty() {
                continue;
            }
            placed.push(Placed {
                fill: fill_of(&feature.fill),
                polys: wound(polys),
                raise: if whole { 0.0 } else { feature.raise * volume },
                host,
                whole,
            });
        }
    }
    let raised: Vec<_> = placed
        .iter()
        .map(|p| (p.polys.as_slice(), p.raise))
        .collect();
    let relief = raised
        .iter()
        .any(|(_, r)| *r > 0.0)
        .then(|| vol.with_relief(&raised));
    let ground = relief.as_ref().unwrap_or(vol);
    let mut pieces: Vec<Piece> = Vec::new();
    for p in placed {
        let skin = p.whole.then(|| skin(vol, p.host, &p.polys));
        let piece = piece(p.fill, p.polys, p.raise, p.host, ground, &pieces);
        pieces.push(Piece { skin, ..piece });
    }
    (pieces, relief)
}

/// The mouth in one look: two lips between shared corners, each `r` thick around its curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MouthShape {
    pub x: f64,
    pub y: f64,
    /// Half the distance between the corners.
    pub half: f64,
    /// How far the upper lip hangs in the middle.
    pub sag: f64,
    /// How far the lower lip opens below it.
    pub open: f64,
    pub r: f64,
}

/// A smile that opens as the mood turns happy (`arc`) and flattens as the eyes narrow to slits (`slit`).
pub fn mouth_shape(m: AvatarMouth, arc: f64, slit: f64) -> MouthShape {
    let arc = arc.clamp(0.0, 1.0);
    let w = m.width;
    MouthShape {
        x: m.x,
        y: m.y,
        half: w / 2.0,
        sag: (0.2 - 0.14 * arc) * (1.0 - slit.clamp(0.0, 1.0)) * w,
        open: 0.42 * arc * w,
        r: (0.16 * w).clamp(1.6, 2.8) / 2.0,
    }
}

pub fn mouth_outline(m: MouthShape) -> Vec<Point> {
    const STEPS: usize = 20;
    const CAP: usize = 6;
    let MouthShape {
        half,
        sag: upper,
        open,
        r,
        ..
    } = m;
    // Each lip is a parabola; the opening below adds a fuller, rounder curve.
    let curve = |t: f64, open: f64| -> Point {
        let u = 2.0 * t - 1.0;
        [
            m.x + half * u,
            m.y + upper * (1.0 - u * u) + open * (1.0 - u.powi(4)),
        ]
    };
    let normal = |t: f64, open: f64| -> Point {
        let u = 2.0 * t - 1.0;
        let slope = -(2.0 * upper * u + 4.0 * open * u.powi(3)) / half;
        let len = slope.hypot(1.0);
        [-slope / len, 1.0 / len]
    };
    let mut out = Vec::with_capacity(2 * (STEPS + CAP + 1));
    let mut side = |open_here: f64, sign: f64, from_left: bool| {
        for k in 0..=STEPS {
            // Closer together toward the corners, where the open mouth is steep.
            let t = (1.0 - (std::f64::consts::PI * k as f64 / STEPS as f64).cos()) / 2.0;
            let t = if from_left { t } else { 1.0 - t };
            let [x, y] = curve(t, open_here);
            let [nx, ny] = normal(t, open_here);
            out.push([x + sign * r * nx, y + sign * r * ny]);
        }
        // Round the corner from this side's normal to the other's.
        let (end, other) = if from_left { (1.0, 0.0) } else { (0.0, open) };
        let [x, y] = curve(end, open_here);
        let a = normal(end, open_here).map(|v| v * sign);
        let b = normal(end, other).map(|v| v * -sign);
        let from = a[1].atan2(a[0]);
        let mut to = b[1].atan2(b[0]);
        // Travelling down the lower side left to right, then back along the upper one, the
        // outline turns counter-clockwise in y-down space: the angle falls.
        while to > from {
            to -= std::f64::consts::TAU;
        }
        for k in 1..CAP {
            let q = from + (to - from) * k as f64 / CAP as f64;
            out.push([x + r * q.cos(), y + r * q.sin()]);
        }
    };
    side(open, 1.0, true);
    side(0.0, -1.0, false);
    out
}

pub fn build_mouth(mouth: MouthShape, fill: Fill, relief: &Volume, pieces: &[Piece]) -> Piece {
    let polys = wound(vec![mouth_outline(mouth)]);
    let (host, _) = host_of(relief, &polys);
    piece(fill, polys, 0.0, host, relief, pieces)
}

/// `fill` names: `body`, or a palette entry.
pub fn palette_fill(def: &AvatarDefinition, name: &str) -> Fill {
    match def.details.palette.get(name) {
        _ if name == BODY_FILL => Fill::Body,
        Some(hex) => Fill::Hex(hex.clone()),
        None => Fill::Body,
    }
}

impl Piece {
    pub fn covers(&self, [x, y]: Point) -> bool {
        is_inside(&self.polys, x, y)
    }

    /// Its outlines in the paint map.
    pub fn painted(&self) -> &Loops {
        self.skin.as_ref().map_or(&self.polys, |s| &s.area)
    }

    pub fn is_raised(&self) -> bool {
        self.raise > 0.0
    }

    /// How near the piece comes to the viewer, in the measure the z stack is sorted by.
    pub fn depth_z(&self, v: ViewBasis) -> f64 {
        v.facing * self.crest
    }

    /// The same for the x stack.
    pub fn depth_x(&self, v: ViewBasis) -> f64 {
        let k = -v.s_y * v.c_p;
        (k * self.x_range[0]).max(k * self.x_range[1])
    }

    /// What is seen of the region on the front surface, or of its mirror image on the back, in
    /// viewBox space, to be filled nonzero.
    /// `ground` is the volume the piece was built on.
    pub fn project(&self, ground: &Volume, v: ViewBasis, pivot: Point, back: bool) -> Loops {
        let side = if back { -1.0 } else { 1.0 };
        let facing = |p: &SurfacePoint| {
            let len = (p.dzdx * p.dzdx + p.dzdy * p.dzdy + 1.0).sqrt();
            facing_of(v, [-p.dzdx / len, -p.dzdy / len, side / len]) - HORIZON
        };
        let place = |x: f64, y: f64, z: f64| {
            let [px, py, _] = project_point(v, [x, y, side * z], pivot);
            [px, py]
        };
        let g = &self.patch;
        // Nodes just outside count too, because the outline runs between them and the inner ones.
        let near = || {
            g.inside
                .iter()
                .zip(&g.surface)
                .filter(|(d, _)| **d > -1.5 * g.step)
        };
        if near().all(|(_, p)| facing(p) > 0.0) {
            return self
                .outline
                .iter()
                .map(|l| l.iter().map(|p| place(p.x, p.y, p.z)).collect())
                .collect();
        }
        if near().all(|(_, p)| facing(p) <= 0.0) {
            return Vec::new();
        }
        let values: Vec<f64> = g
            .inside
            .iter()
            .zip(&g.surface)
            .map(|(d, p)| {
                if *d < -3.0 * g.step {
                    *d
                } else {
                    d.min(FACING_SCALE * facing(p))
                }
            })
            .collect();
        let field = Field {
            values: &values,
            nx: g.nx,
            ny: g.ny,
            x0: g.x0,
            y0: g.y0,
            step: g.step,
        };
        let ground = Ground {
            part: &ground.parts[self.host],
            relief: ground,
            anchor: self.anchor,
        };
        wound(contour_outlines(&field, 0.0, 0.02, None))
            .into_iter()
            .map(|l| {
                densify(&l)
                    .into_iter()
                    .map(|p| place(p[0], p[1], ground.height(p)))
                    .collect()
            })
            // Along the horizon the grid leaves specks too small to be part of the drawing.
            .filter(|l: &Vec<Point>| area(l) > 0.1)
            .collect()
    }
}

impl Skin {
    /// A cross-section at depth `z` in viewBox space.
    pub fn project_z(loops: &Loops, z: f64, v: ViewBasis, pivot: Point) -> Loops {
        Self::project(loops, |[x, y]| [x, y, z], v, pivot)
    }

    /// A cross-section at `x`.
    pub fn project_x(loops: &Loops, x: f64, v: ViewBasis, pivot: Point) -> Loops {
        Self::project(loops, |[z, y]| [x, y, z], v, pivot)
    }

    fn project(loops: &Loops, at: impl Fn(Point) -> [f64; 3], v: ViewBasis, pivot: Point) -> Loops {
        loops
            .iter()
            .map(|l| {
                l.iter()
                    .map(|&p| {
                        let [x, y, _] = project_point(v, at(p), pivot);
                        [x, y]
                    })
                    .collect()
            })
            .collect()
    }
}
