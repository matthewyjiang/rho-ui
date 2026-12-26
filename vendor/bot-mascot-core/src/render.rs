//! Core frame projection, standalone SVG rendering, and CSS 3D scene rendering.
//! Matches Open Bot Avatar's render.ts.

use crate::color::{
    Rgb, fmt_num, fmt_r4, js_round, mix, oklch, parse_hex, push_fmt_num, push_fmt_r4, to_base36,
    to_hex, to_oklch,
};
use crate::effects::{Rim, body_scale, mark_parts, ribbon_pieces, ribbon_reach, rim_of};
use crate::eyes::{EyeSpot, PlainLook, eye_path, plain_look};
use crate::features::{
    Fill, MouthShape, Piece, Skin, SurfacePaint, build_features, build_mouth, mouth_outline,
    mouth_shape, palette_fill,
};
use crate::motion::{EyeLook, Pose, PoseInput, compute_pose, hash_string, noise};
use crate::path::{Bounds, Point};
use crate::types::{
    AvatarDefinition, AvatarDetail, BODY_FILL, Box2D, RenderOptions, ValidationResult,
};
use crate::validate::{
    EYE_H, EYE_W, GAZE_X, GAZE_Y, GazeRange, HAPPY_ARC_BASE, HAPPY_ARC_HALF_WIDTH, HAPPY_ARC_PEAK,
    HAPPY_ARC_STROKE, analyze_body, eye_centers, gaze_range, validate_avatar,
};
use crate::volume::{EyePlane, SliceAxis, Vec3, Volume, VolumeSlice, build_volume};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

pub const DEFAULT_COLOR: &str = "#ff6a1a";
pub const DEFAULT_EYE_COLOR: &str = "#151515";
pub const DEFAULT_DEPTH: f64 = 6.0;
const MAX_DEPTH: f64 = 14.0;
const CSS_EYE_LIFT: f64 = 1.5;
const POSE_LIFT: f64 = 4.0;
const POSE_SWAY: f64 = 0.2;
const SLICE_SCREEN_GAP_PX: f64 = 0.55;
const SLICE_GAP_PX: f64 = 0.75;

const RAMP_LIGHT: f64 = 0.09;
const RAMP_HUE: f64 = 14.0;
const RAMP_RANGE: [f64; 2] = [0.36, 0.9];
const WARM: f64 = 100.0;
const GRADIENT_LIGHT: f64 = 0.13;
const GRADIENT_HUE: f64 = 25.0;
const GRADIENT_STOPS: usize = 5;
const NEUTRAL: f64 = 0.04;
const NEUTRAL_TINT: f64 = 0.025;
const BAND_SHADES: [[usize; 3]; 3] = [[0, 1, 2], [2, 0, 3], [1, 2, 0]];

pub type Matrix = [f64; 6];

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ViewBasis {
    pub c_y: f64,
    pub s_y: f64,
    pub c_p: f64,
    pub s_p: f64,
    pub facing: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "lowercase")]
pub enum EyeMark {
    Pill {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        radius: f64,
    },
    Arc {
        d: String,
        #[serde(rename = "strokeWidth")]
        stroke_width: f64,
    },
    Path {
        d: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RibbonGradient {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    pub stops: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum FrameShape {
    Slice {
        key: String,
        path: String,
        matrix: Matrix,
    },
    Eye {
        key: String,
        matrix: Matrix,
        mark: EyeMark,
    },
    Ribbon {
        key: String,
        d: String,
        #[serde(rename = "box")]
        box_: Box2D,
        matrix: Matrix,
        front: bool,
        fill: String,
        gradient: RibbonGradient,
        #[serde(skip)]
        points: Vec<[f64; 2]>,
    },
    /// One layer of a feature, or the mouth, in its own color (nonzero fill).
    Paint {
        key: String,
        /// Left empty by [`live_frame`], whose painters use `loops`.
        d: String,
        matrix: Matrix,
        fill: String,
        #[serde(skip)]
        loops: Vec<Vec<Point>>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FramePath {
    pub id: String,
    pub d: String,
    #[serde(rename = "evenOdd")]
    pub even_odd: bool,
    #[serde(rename = "box")]
    pub box_: Box2D,
    #[serde(default, skip_serializing_if = "is_false")]
    pub round: bool,
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurfaceEye {
    pub mark: EyeMark,
    pub dx: f64,
    pub dy: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameSurface {
    pub view: ViewBasis,
    pub scale: f64,
    pub eyes: Vec<SurfaceEye>,
    /// The mouth's look `[arc, slit]`; none when features and mouth are not drawn.
    #[serde(skip)]
    pub details: Option<[f64; 2]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AvatarFrame {
    pub name: String,
    pub color: String,
    pub ink: String,
    pub paths: Vec<FramePath>,
    pub root: Matrix,
    pub shapes: Vec<FrameShape>,
    pub surface: FrameSurface,
    /// The body's shrink about its pivot (before `root`): where a whole-body sprite is drawn.
    #[serde(skip, default = "identity_matrix")]
    pub body_matrix: Matrix,
}

fn identity_matrix() -> Matrix {
    [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AvatarExtent {
    pub x: f64,
    pub y: f64,
    pub size: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneEye {
    pub visible: bool,
    pub happy: bool,
    pub transform: String,
    pub pill: String,
    pub d: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneFrame {
    pub scene: String,
    pub motion: String,
    pub view: String,
    pub body: f64,
    pub back: String,
    pub front: String,
    pub stack: String,
    pub slices: Vec<bool>,
    pub eyes: Vec<SceneEye>,
}

struct Prepared {
    def: AvatarDefinition,
    vol: Volume,
    polys: Vec<Vec<Point>>,
    range: GazeRange,
    seed: u32,
    id: String,
    ids: HashMap<String, String>,
    detail: Mutex<HashMap<String, Vec<bool>>>,
    rims: OnceLock<(Rim, Rim)>,
    features: Vec<Piece>,
    /// The volume with its raised features, and its id; none when nothing is raised.
    relief: Option<(Volume, String)>,
    /// Highest point of the body under each eye, over all parts.
    eye_ground: [f64; 2],
    /// The mouth as last drawn: it only changes while the mood does.
    mouth: Mutex<Option<(MouthShape, Arc<Piece>)>>,
}

impl Prepared {
    fn mouth_piece(&self, look: MouthShape) -> Arc<Piece> {
        let mut last = self.mouth.lock().unwrap();
        if let Some((shape, piece)) = &*last
            && *shape == look
        {
            return piece.clone();
        }
        let ground = self.relief.as_ref().map_or(&self.vol, |(vol, _)| vol);
        let piece = Arc::new(build_mouth(look, Fill::Ink, ground, &self.features));
        *last = Some((look, piece.clone()));
        piece
    }

    fn rims(&self) -> &(Rim, Rim) {
        self.rims
            .get_or_init(|| ribbon_rims(&self.polys, self.vol.bounds))
    }
}

fn prepared_cache() -> &'static Mutex<HashMap<String, Arc<Prepared>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<Prepared>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn depth_option(depth: Option<f64>) -> f64 {
    let d = depth
        .filter(|v| v.is_finite())
        .unwrap_or(DEFAULT_DEPTH)
        .clamp(0.0, MAX_DEPTH);
    js_round(d * 2.0) / 2.0
}

fn prepare(def: &AvatarDefinition, depth: f64) -> Result<Arc<Prepared>, String> {
    let key = format!(
        "{}|{}|{}|{:?}|{:?}|{:?}|{:?}|{}|{:?}",
        def.id,
        def.name,
        def.body.path,
        def.eyes.x,
        def.eyes.y,
        def.eyes.spacing,
        def.eyes.scale,
        depth,
        def.details
    );
    {
        let cache = prepared_cache().lock().unwrap();
        if let Some(hit) = cache.get(&key) {
            return Ok(hit.clone());
        }
    }
    let validated = match validate_avatar(def) {
        ValidationResult::Ok(v) => v,
        ValidationResult::Err(errs) => {
            return Err(format!("Invalid avatar definition: {}", errs.join("; ")));
        }
    };
    let body = analyze_body(&validated.body.path, true).map_err(|e| e.0)?;
    let vol = build_volume(&validated, depth / DEFAULT_DEPTH, Some(&body));
    let depth_str = if depth.fract() == 0.0 {
        format!("{}", depth as i64)
    } else {
        format!("{depth}")
    };
    let id = format!(
        "oba-{}",
        to_base36(hash_string(&format!(
            "{}|{}|{}",
            validated.id, validated.body.path, depth_str
        )))
    );
    let mut ids = HashMap::new();
    for part in &vol.parts {
        for s in part.z_slices.iter().chain(part.x_slices.iter()) {
            if !ids.contains_key(&s.d) {
                let next_id = format!("{}-{}", id, ids.len());
                ids.insert(s.d.clone(), next_id);
            }
        }
    }
    let range = gaze_range(
        &body.polys,
        crate::types::AvatarEyes {
            scale: vol.eye_scale,
            ..validated.eyes
        },
    );
    let seed = hash_string(&validated.id);
    let (features, relief) = build_features(
        &validated.details.features,
        |name| palette_fill(&validated, name),
        &vol,
        depth / DEFAULT_DEPTH,
    );
    let relief = relief.map(|vol| {
        let shape = to_base36(hash_string(&format!("{:?}", validated.details.features)));
        (vol, format!("{id}-{shape}"))
    });
    let eye_ground = eye_centers(validated.eyes).map(|[x, y]| {
        let (w, h) = (EYE_W * vol.eye_scale / 2.0, EYE_H * vol.eye_scale / 2.0);
        (0..81)
            .map(|i| {
                let (u, v) = ((i % 9) as f64 / 4.0 - 1.0, (i / 9) as f64 / 4.0 - 1.0);
                vol.front_height(x + 1.2 * w * u, y + 1.1 * h * v)
            })
            .fold(0.0, f64::max)
    });
    let prepared = Arc::new(Prepared {
        def: validated,
        vol,
        polys: body.polys,
        range,
        seed,
        id,
        ids,
        detail: Mutex::new(HashMap::new()),
        rims: OnceLock::new(),
        features,
        relief,
        eye_ground,
        mouth: Mutex::new(None),
    });
    let mut cache = prepared_cache().lock().unwrap();
    if cache.len() >= 64
        && let Some(first_key) = cache.keys().next().cloned()
    {
        cache.remove(&first_key);
    }
    cache.insert(key, prepared.clone());
    Ok(prepared)
}

/// Pre-validated, pre-sliced avatar geometry handle for zero-overhead per-frame rendering.
#[derive(Clone)]
pub struct PreparedAvatar(Arc<Prepared>);

impl PreparedAvatar {
    pub fn new(def: &AvatarDefinition, depth: Option<f64>) -> Result<Self, String> {
        prepare(def, depth_option(depth)).map(Self)
    }

    pub fn definition(&self) -> &AvatarDefinition {
        &self.0.def
    }

    pub fn volume(&self) -> &Volume {
        &self.0.vol
    }

    pub fn id(&self) -> &str {
        &self.0.id
    }

    /// What a 3D material shapes: the volume, with any raised features on it, and an id for caching.
    pub fn surface(&self, detail: AvatarDetail) -> (&Volume, &str) {
        let p = &self.0;
        match &p.relief {
            Some((vol, id)) if detail == AvatarDetail::Full => (vol, id),
            _ => (&p.vol, &p.id),
        }
    }

    /// The colors a 3D material projects onto that shape in `frame`; none without features or mouth.
    pub fn paint(&self, frame: &AvatarFrame) -> Option<SurfacePaint> {
        let p = &self.0;
        let [arc, slit] = frame.surface.details?;
        // The mouth moves in small steps, so easing between moods redraws it a few times, not always.
        let step = |v: f64| js_round(v.clamp(0.0, 1.0) * 24.0) / 24.0;
        let (arc, slit) = (step(arc), step(slit));
        let painted = |f: &Piece| {
            (
                f.fill.hex(&frame.color, &frame.ink).to_string(),
                f.painted().clone(),
            )
        };
        let mut layers: Vec<_> = p.features.iter().map(painted).collect();
        let back = p
            .features
            .iter()
            .filter(|f| f.skin.is_some())
            .map(painted)
            .collect();
        let mouth = p.def.details.mouth.map(|m| mouth_shape(m, arc, slit));
        if let Some(mouth) = mouth {
            layers.push((frame.ink.clone(), vec![mouth_outline(mouth)]));
        }
        let shape = to_base36(hash_string(&format!("{:?}", p.def.details)));
        let key = format!(
            "{}|{shape}|{}|{}|{arc}|{slit}",
            p.id, frame.color, frame.ink
        );
        Some(SurfacePaint {
            key,
            layers,
            back,
            mouth,
        })
    }

    pub fn frame(&self, options: &RenderOptions) -> AvatarFrame {
        flat_frame_prepared(&self.0, options, None)
    }

    pub fn live_frame(&self, options: &RenderOptions) -> AvatarFrame {
        flat_frame_prepared(&self.0, options, options.size)
    }

    pub fn render_svg(&self, options: &RenderOptions) -> String {
        let frame = self.frame(options);
        serialize_avatar_svg(&frame, options.size)
    }
}

pub fn prepared_volume(
    def: &AvatarDefinition,
    depth: Option<f64>,
) -> Result<(AvatarDefinition, Volume), String> {
    let p = prepare(def, depth_option(depth))?;
    Ok((p.def.clone(), p.vol.clone()))
}

// ---------------------------------------------------------------------------
// Matrix & view math

pub fn mat_mul(m: Matrix, n: Matrix) -> Matrix {
    [
        m[0] * n[0] + m[2] * n[1],
        m[1] * n[0] + m[3] * n[1],
        m[0] * n[2] + m[2] * n[3],
        m[1] * n[2] + m[3] * n[3],
        m[0] * n[4] + m[2] * n[5] + m[4],
        m[1] * n[4] + m[3] * n[5] + m[5],
    ]
}

fn translate(x: f64, y: f64) -> Matrix {
    [1.0, 0.0, 0.0, 1.0, x, y]
}

fn about(x: f64, y: f64, m: Matrix) -> Matrix {
    mat_mul(translate(x, y), mat_mul(m, translate(-x, -y)))
}

fn invert([a, b, c, d, e, g]: Matrix) -> Matrix {
    let det = a * d - b * c;
    [
        d / det,
        -b / det,
        -c / det,
        a / det,
        (c * g - d * e) / det,
        (b * e - a * g) / det,
    ]
}

fn push_mat(out: &mut String, m: Matrix) {
    out.push_str("matrix(");
    push_fmt_r4(out, m[0]);
    out.push(' ');
    push_fmt_r4(out, m[1]);
    out.push(' ');
    push_fmt_r4(out, m[2]);
    out.push(' ');
    push_fmt_r4(out, m[3]);
    out.push(' ');
    push_fmt_num(out, m[4]);
    out.push(' ');
    push_fmt_num(out, m[5]);
    out.push(')');
}

fn format_mat(m: Matrix) -> String {
    let mut s = String::with_capacity(48);
    push_mat(&mut s, m);
    s
}

pub fn view_basis(yaw: f64, pitch: f64) -> ViewBasis {
    let c_y = yaw.cos();
    let c_p = pitch.cos();
    ViewBasis {
        c_y,
        s_y: yaw.sin(),
        c_p,
        s_p: pitch.sin(),
        facing: c_y * c_p,
    }
}

pub fn facing_of(v: ViewBasis, [x, y, z]: Vec3) -> f64 {
    v.s_p * y + v.c_p * (-v.s_y * x + v.c_y * z)
}

fn eye_visible(v: ViewBasis, plane: EyePlane) -> bool {
    facing_of(v, [-plane.dzdx, -plane.dzdy, 1.0]) > 1e-6
}

fn eye_matrix(v: ViewBasis, p: EyePlane, pivot: Point) -> Matrix {
    let mut m = plane_matrix(v, p.z - p.x * p.dzdx - p.y * p.dzdy, pivot);
    m[0] += v.s_y * p.dzdx;
    m[1] -= v.c_y * v.s_p * p.dzdx;
    m[2] += v.s_y * p.dzdy;
    m[3] -= v.c_y * v.s_p * p.dzdy;
    m
}

pub fn active_stack(v: ViewBasis) -> SliceAxis {
    if v.c_y.abs() >= v.s_y.abs() {
        SliceAxis::Z
    } else {
        SliceAxis::X
    }
}

pub fn plane_matrix(v: ViewBasis, z: f64, pivot: Point) -> Matrix {
    let [cx, cy] = pivot;
    [
        v.c_y,
        v.s_y * v.s_p,
        0.0,
        v.c_p,
        cx - v.c_y * cx + v.s_y * z,
        cy - v.c_p * cy - v.s_y * v.s_p * cx - v.c_y * v.s_p * z,
    ]
}

pub fn side_plane_matrix(v: ViewBasis, x0: f64, pivot: Point) -> Matrix {
    let [cx, cy] = pivot;
    [
        -v.s_y,
        v.c_y * v.s_p,
        0.0,
        v.c_p,
        cx + v.c_y * (x0 - cx),
        cy - v.c_p * cy + v.s_y * v.s_p * (x0 - cx),
    ]
}

pub fn project_point(v: ViewBasis, [x, y, z]: Vec3, pivot: Point) -> Vec3 {
    let m = plane_matrix(v, z, pivot);
    let dx = x - pivot[0];
    let dy = y - pivot[1];
    [
        m[0] * x + m[2] * y + m[4],
        m[1] * x + m[3] * y + m[5],
        v.s_p * dy + v.c_p * (-v.s_y * dx + v.c_y * z),
    ]
}

fn root_matrix(pose: &Pose, b: Bounds) -> Matrix {
    let bx = (b.min_x + b.max_x) / 2.0;
    let by = b.max_y;
    let r = pose.roll * std::f64::consts::PI / 180.0;
    let rot = [r.cos(), r.sin(), -r.sin(), r.cos(), 0.0, 0.0];
    mat_mul(
        translate(0.0, pose.lift),
        about(bx, by, mat_mul(rot, [pose.sx, 0.0, 0.0, pose.sy, 0.0, 0.0])),
    )
}

fn pivot_of(b: Bounds) -> Point {
    [(b.min_x + b.max_x) / 2.0, (b.min_y + b.max_y) / 2.0]
}

pub fn ribbon_rims(polys: &[Vec<Point>], b: Bounds) -> (Rim, Rim) {
    let [cx, cy] = pivot_of(b);
    let bx = (b.min_x + b.max_x) / 2.0;
    let by = b.max_y;
    let posed = |rolls: &[f64], sys: &[f64]| -> Vec<Vec<Vec<Point>>> {
        let mut out = Vec::new();
        for &roll in rolls {
            let r = roll * std::f64::consts::PI / 180.0;
            let c = r.cos();
            let sn = r.sin();
            for &k in sys {
                out.push(
                    polys
                        .iter()
                        .map(|poly| {
                            poly.iter()
                                .map(|&[x, y]| {
                                    let lx = bx + c * (x - bx) - sn * (y - by);
                                    let ly = by + sn * (x - bx) + c * (y - by);
                                    [cx + 1.01 * (lx - cx), cy + k * (ly - cy)]
                                })
                                .collect()
                        })
                        .collect(),
                );
            }
        }
        out
    };
    (
        rim_of(&posed(&[2.4, 4.5, 6.6], &[0.98, 1.0]), cx, cy),
        rim_of(&posed(&[-1.7, 0.0, 1.7], &[0.99, 1.055]), cx, cy),
    )
}

pub fn ribbons_follow(rim: &Rim, lift: f64, sx: f64, sy: f64, b: Bounds) -> Rim {
    let bx = (b.min_x + b.max_x) / 2.0;
    let by = b.max_y;
    let mut out = rim.clone();
    out.cx = bx + sx * (rim.cx - bx);
    out.cy = by + sy * (rim.cy - by) + lift;
    out
}

pub fn avatar_extent(def: &AvatarDefinition, depth: Option<f64>) -> Result<AvatarExtent, String> {
    let p = prepare(def, depth_option(depth))?;
    let b = p.vol.bounds;
    let [cx, cy] = pivot_of(b);
    let max_d = p
        .vol
        .parts
        .iter()
        .map(|part| part.depth)
        .fold(0.0f64, f64::max);
    let dx = b.max_x - b.min_x;
    let dy = b.max_y - b.min_y;
    let dz = max_d + 2.0 * CSS_EYE_LIFT;
    let radius = (dx * dx + dy * dy + dz * dz).sqrt() / 2.0;
    let (work, cage) = p.rims();
    let reach = |rim: &Rim| -> f64 {
        let r = ribbon_reach(Some(rim.max));
        (rim.cx - cx).hypot(rim.cy - cy)
            + POSE_LIFT
            + POSE_SWAY * (b.max_y - rim.cy).abs()
            + r.radius
            + r.band
            + 1.2
    };
    let half = (radius + POSE_LIFT + POSE_SWAY * (radius + b.max_y - cy))
        .max(reach(work))
        .max(reach(cage));
    Ok(AvatarExtent {
        x: cx - half,
        y: cy - half,
        size: 2.0 * half,
    })
}

fn slice_cull(v: ViewBasis, s: &VolumeSlice) -> bool {
    if s.axis != SliceAxis::Z || s.inset <= 0.0 {
        return true;
    }
    let sweep = v.s_y.hypot(v.c_y * v.s_p);
    let inset = v.c_y.abs().min(v.c_p.abs());
    s.at.abs() * sweep > s.inset * inset
}

fn slice_detail(p: &Prepared, stack: SliceAxis, size: Option<f64>) -> Vec<bool> {
    let px = size
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| js_round(v) as usize)
        .unwrap_or(0);
    let key = format!("{}{}", if stack == SliceAxis::Z { 'z' } else { 'x' }, px);
    {
        let map = p.detail.lock().unwrap();
        if let Some(hit) = map.get(&key) {
            return hit.clone();
        }
    }
    let gap = if px > 0 {
        (SLICE_GAP_PX * 100.0) / px as f64
    } else {
        0.0
    };
    let mut keep = Vec::new();
    for part in &p.vol.parts {
        let slices = if stack == SliceAxis::Z {
            &part.z_slices
        } else {
            &part.x_slices
        };
        let mut last = f64::NEG_INFINITY;
        for (j, s) in slices.iter().enumerate() {
            let core = s.axis == SliceAxis::Z && s.at == 0.0 && s.inset == 0.0;
            let kept = core || j == 0 || j + 1 == slices.len() || s.at - last >= gap;
            if kept {
                last = s.at;
            }
            keep.push(kept);
        }
    }
    let mut map = p.detail.lock().unwrap();
    if map.len() >= 32 {
        map.clear();
    }
    map.insert(key, keep.clone());
    keep
}

// ---------------------------------------------------------------------------
// Eyes

#[derive(Clone, Copy)]
struct EyeState {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    dx: f64,
    dy: f64,
    open: f64,
    shift: f64,
    look: EyeLook,
    plain: Option<PlainLook>,
}

fn eye_states(p: &Prepared, pose: &Pose) -> [EyeState; 2] {
    let s = p.vol.eye_scale;
    let w = EYE_W * s;
    let h = EYE_H * s;
    let r = p.range;
    let dx = pose.gaze_x * (if pose.gaze_x >= 0.0 { r.right } else { r.left }) * GAZE_X * s;
    let dy = pose.gaze_y * (if pose.gaze_y >= 0.0 { r.down } else { r.up }) * GAZE_Y * s;
    let centers = eye_centers(p.def.eyes);
    let plain = plain_look(pose.eyes);
    [0, 1].map(|i| {
        let squint = if i == 0 { pose.squint_l } else { pose.squint_r };
        let open = (h * (0.09f64).max((1.0 - pose.blink) * (1.0 - squint * 0.4))).max(w * 0.55);
        EyeState {
            x: centers[i][0],
            y: centers[i][1],
            w,
            h,
            dx,
            dy,
            open,
            shift: (h - open) * 0.18,
            look: pose.eyes,
            plain,
        }
    })
}

fn eye_spot(e: EyeState, gaze: bool) -> EyeSpot {
    EyeSpot {
        x: e.x + if gaze { e.dx } else { 0.0 },
        y: e.y + if gaze { e.dy } else { 0.0 },
        w: e.w,
        h: e.h,
        open: e.open,
        shift: e.shift,
    }
}

fn happy_arc(e: EyeState) -> String {
    let ex = e.x + e.dx;
    let ey = e.y + e.dy;
    let hw = e.w * HAPPY_ARC_HALF_WIDTH;
    let base = ey + e.h * HAPPY_ARC_BASE;
    format!(
        "M{} {}Q{} {} {} {}",
        fmt_num(ex - hw),
        fmt_num(base),
        fmt_num(ex),
        fmt_num(ey - e.h * HAPPY_ARC_PEAK),
        fmt_num(ex + hw),
        fmt_num(base)
    )
}

fn eye_mark(e: EyeState) -> EyeMark {
    match e.plain {
        Some(PlainLook::Arc) => EyeMark::Arc {
            d: happy_arc(e),
            stroke_width: e.w * HAPPY_ARC_STROKE,
        },
        None => EyeMark::Path {
            d: eye_path(e.look, eye_spot(e, true)),
        },
        Some(PlainLook::Pill) => {
            let cx = e.x + e.dx;
            let cy = e.y + e.dy + e.shift;
            EyeMark::Pill {
                x: cx - e.w / 2.0,
                y: cy - e.open / 2.0,
                width: e.w,
                height: e.open,
                radius: e.w.min(e.open) / 2.0,
            }
        }
    }
}

fn normalized_color(input: Option<&str>, fallback: &str) -> String {
    let Some(s) = input else {
        return fallback.to_string();
    };
    match parse_hex(s) {
        Some(rgb) => to_hex(rgb),
        None => fallback.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Ribbon palette

fn turn_toward(h: f64, to: f64, by: f64) -> f64 {
    let d = ((to - h + 540.0).rem_euclid(360.0)) - 180.0;
    let sgn = if d > 0.0 {
        1.0
    } else if d < 0.0 {
        -1.0
    } else {
        0.0
    };
    (h + sgn * d.abs().min(by) + 360.0).rem_euclid(360.0)
}

fn run_at(run: &[Rgb], t: f64) -> String {
    let x = t.clamp(0.0, 1.0) * (run.len() - 1) as f64;
    let n = (x.floor() as usize).min(run.len() - 2);
    to_hex(mix(run[n], run[n + 1], x - n as f64))
}

fn palette_cache() -> &'static Mutex<HashMap<(String, u32), Arc<Vec<Vec<Rgb>>>>> {
    static CACHE: OnceLock<Mutex<HashMap<(String, u32), Arc<Vec<Vec<Rgb>>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn ribbon_palette(color: Option<&str>, seed: u32) -> Arc<Vec<Vec<Rgb>>> {
    let key = (color.unwrap_or(DEFAULT_COLOR).to_string(), seed);
    {
        let cache = palette_cache().lock().unwrap();
        if let Some(hit) = cache.get(&key) {
            return hit.clone();
        }
    }
    let rgb = color
        .and_then(parse_hex)
        .unwrap_or_else(|| parse_hex(DEFAULT_COLOR).unwrap());
    let [light, chroma, hue] = to_oklch(rgb);
    let neutral = chroma < NEUTRAL;
    let base = if neutral {
        (130.0 + noise(seed, 500) * 310.0).rem_euclid(360.0)
    } else {
        hue
    };
    let c = if neutral {
        NEUTRAL_TINT
    } else {
        chroma.max(0.17)
    };
    let from = light.clamp(RAMP_RANGE[0], RAMP_RANGE[1]);
    let mut steps: Vec<i32> = Vec::with_capacity(5);
    let mut k = 1i32;
    while steps.len() < 5 && k < 10 {
        for step in [k, -k] {
            let l = from + step as f64 * RAMP_LIGHT;
            if steps.len() < 5 && l >= RAMP_RANGE[0] - 1e-9 && l <= RAMP_RANGE[1] + 1e-9 {
                steps.push(step);
            }
        }
        k += 1;
    }
    while steps.len() < 5 {
        steps.push(*steps.last().unwrap_or(&1));
    }
    let shades: Vec<(i32, Vec<Rgb>)> = steps
        .into_iter()
        .map(|step| {
            let l = from + step as f64 * RAMP_LIGHT;
            let h = turn_toward(
                base,
                if step > 0 { WARM } else { WARM + 180.0 },
                RAMP_HUE * step.abs() as f64,
            );
            let away = if step > 0 { 1.0 } else { -1.0 };
            let run: Vec<Rgb> = (0..GRADIENT_STOPS)
                .map(|n| {
                    let t = n as f64 / (GRADIENT_STOPS - 1) as f64;
                    let hue = turn_toward(
                        h,
                        if away > 0.0 { WARM } else { WARM + 180.0 },
                        GRADIENT_HUE * t,
                    );
                    oklch((l + away * GRADIENT_LIGHT * t).clamp(0.26, 0.9), c, hue)
                })
                .collect();
            (step, run)
        })
        .collect();

    let mut palette = Vec::with_capacity(9);
    for pick in BAND_SHADES {
        let mut band: Vec<(i32, &Vec<Rgb>)> = pick
            .iter()
            .map(|&idx| (shades[idx].0, &shades[idx].1))
            .collect();
        band.sort_by(|x, y| y.0.cmp(&x.0));
        for (_, run) in band {
            palette.push(run.clone());
        }
    }
    let arc = Arc::new(palette);
    let mut cache = palette_cache().lock().unwrap();
    if cache.len() >= 64 {
        cache.clear();
    }
    cache.insert(key, arc.clone());
    arc
}

fn mark_id(shape: &str) -> String {
    let bytes = shape.as_bytes();
    let valid = !bytes.is_empty()
        && bytes[0].is_ascii_alphabetic()
        && bytes.iter().all(|b| b.is_ascii_alphanumeric());
    if valid {
        shape.to_string()
    } else {
        format!("m-{}", to_base36(hash_string(shape)))
    }
}

struct RibbonEffect {
    d: String,
    points: Vec<[f64; 2]>,
    box_: Box2D,
    front: bool,
    fill: String,
    gradient: RibbonGradient,
}

struct MarkEffect {
    id: String,
    d: String,
    box_: Box2D,
    matrix: Matrix,
    round: bool,
}

struct Effects {
    body: f64,
    ribbons: Vec<RibbonEffect>,
    marks: Vec<MarkEffect>,
}

fn effects_of(
    p: &Prepared,
    pose: &Pose,
    options: &RenderOptions,
    need_ribbon_path: bool,
) -> Effects {
    let b = p.vol.bounds;
    let time = options.time.filter(|v| v.is_finite()).unwrap_or(0.0);
    let still = options.reduced_motion;
    let [cx, cy] = pivot_of(b);
    let ribbons = if still || pose.ribbons <= 0.01 {
        Vec::new()
    } else {
        let (work_rim, cage_rim) = p.rims();
        let active_rim = if pose.cage >= 0.5 { cage_rim } else { work_rim };
        let followed = ribbons_follow(active_rim, pose.lift, pose.sx, pose.sy, b);
        let pieces = ribbon_pieces(
            b,
            pose.ribbons,
            p.seed,
            time,
            pose.sweep,
            pose.cage,
            Some(&followed),
            need_ribbon_path,
        );
        let own = p.def.details.palette.get(BODY_FILL);
        let palette = ribbon_palette(options.color.as_deref().or(own.map(String::as_str)), p.seed);
        pieces
            .into_iter()
            .map(|r| {
                let hue = &palette[r.ribbon];
                let [s0, s1] = r.along;
                let stops = vec![
                    run_at(hue, s0),
                    run_at(hue, (s0 + s1) / 2.0),
                    run_at(hue, s1),
                ];
                let long = (r.to[0] - r.from[0]).hypot(r.to[1] - r.from[1]) > 0.01;
                let fill = stops[1].clone();
                let gradient = if long {
                    RibbonGradient {
                        x1: r.from[0],
                        y1: r.from[1],
                        x2: r.to[0],
                        y2: r.to[1],
                        stops,
                    }
                } else {
                    RibbonGradient {
                        x1: r.from[0],
                        y1: r.from[1],
                        x2: r.from[0] + 0.01,
                        y2: r.from[1],
                        stops: vec![fill.clone(), fill.clone(), fill.clone()],
                    }
                };
                RibbonEffect {
                    d: r.d,
                    points: r.points,
                    box_: r.box_,
                    front: r.front,
                    fill,
                    gradient,
                }
            })
            .collect()
    };

    let marks = mark_parts(b, &pose.marks, p.seed, time, still)
        .into_iter()
        .map(|part| {
            let turn = [
                part.turn.cos(),
                part.turn.sin(),
                -part.turn.sin(),
                part.turn.cos(),
                0.0,
                0.0,
            ];
            let m = mat_mul(
                about(cx, cy, turn),
                mat_mul(
                    translate(part.x, part.y),
                    [part.scale, 0.0, 0.0, part.scale, 0.0, 0.0],
                ),
            );
            MarkEffect {
                id: format!("{}-{}", p.id, mark_id(&part.shape)),
                d: part.d,
                box_: part.box_,
                matrix: m,
                round: part.round,
            }
        })
        .collect();

    Effects {
        body: body_scale(&pose.marks),
        ribbons,
        marks,
    }
}

/// The color asked for, else the definition's own, else the default.
fn body_color(p: &Prepared, options: &RenderOptions) -> String {
    let own = p
        .def
        .details
        .palette
        .get(BODY_FILL)
        .map_or(DEFAULT_COLOR, String::as_str);
    normalized_color(
        options.color.as_deref(),
        &normalized_color(Some(own), DEFAULT_COLOR),
    )
}

fn shows_details(p: &Prepared, options: &RenderOptions) -> bool {
    !(p.def.details.features.is_empty() && p.def.details.mouth.is_none())
        && options.detail == AvatarDetail::Full
}

/// Outlines as SVG path data.
pub fn loops_path(loops: &[Vec<Point>]) -> String {
    let mut d = String::new();
    for pts in loops {
        for (i, p) in pts.iter().enumerate() {
            d.push(if i == 0 { 'M' } else { 'L' });
            push_fmt_num(&mut d, p[0]);
            d.push(' ');
            push_fmt_num(&mut d, p[1]);
        }
        d.push('Z');
    }
    d
}

fn pose_of(p: &Prepared, options: &RenderOptions) -> Pose {
    compute_pose(&PoseInput {
        seed: p.seed,
        time: options.time.filter(|v| v.is_finite()).unwrap_or(0.0),
        state: options.state.clone(),
        mood: options.mood,
        motion: options.motion,
        state_age: options.state_age,
        gaze: options.gaze,
        reduced_motion: options.reduced_motion,
        view: options.view,
        blend: options.motion_blend.clone(),
    })
}

fn flat_frame(
    def: &AvatarDefinition,
    options: &RenderOptions,
    size: Option<f64>,
) -> Result<AvatarFrame, String> {
    let p = prepare(def, depth_option(options.depth))?;
    Ok(flat_frame_prepared(&p, options, size))
}

fn flat_frame_prepared(p: &Prepared, options: &RenderOptions, size: Option<f64>) -> AvatarFrame {
    let color = body_color(p, options);
    let ink = normalized_color(options.eye_color.as_deref(), DEFAULT_EYE_COLOR);
    let pose = pose_of(p, options);
    let v = view_basis(pose.yaw, pose.pitch);
    let root = root_matrix(&pose, p.vol.bounds);
    let states = eye_states(p, &pose);
    let eyes: Vec<SurfaceEye> = states
        .iter()
        .map(|&e| SurfaceEye {
            mark: eye_mark(EyeState {
                dx: 0.0,
                dy: 0.0,
                ..e
            }),
            dx: e.dx,
            dy: e.dy,
        })
        .collect();

    let b = p.vol.bounds;
    let pivot = pivot_of(b);
    let stack = active_stack(v);
    let fx = effects_of(p, &pose, options, size.is_none());
    let shrink_mat = if fx.body > 0.0 && fx.body < 1.0 {
        Some(about(
            pivot[0],
            pivot[1],
            [fx.body, 0.0, 0.0, fx.body, 0.0, 0.0],
        ))
    } else {
        None
    };
    let shrink = |m: Matrix| match shrink_mat {
        Some(sm) => mat_mul(sm, m),
        None => m,
    };

    let mut path_order: Vec<FramePath> = Vec::new();
    let mut path_idx: HashMap<String, usize> = HashMap::new();
    let mut items: Vec<(f64, FrameShape)> = Vec::new();

    if fx.body > 0.0 {
        let kept = slice_detail(p, stack, size);
        let px = size.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0);
        let sweep = if stack == SliceAxis::Z {
            v.s_y.hypot(v.c_y * v.s_p)
        } else {
            0.0
        };
        let min_shift = if px > 0.0 && stack == SliceAxis::Z {
            if sweep > 1e-4 {
                (SLICE_SCREEN_GAP_PX * 100.0) / (px * sweep)
            } else {
                f64::INFINITY
            }
        } else {
            0.0
        };
        // Slices that change nothing on a one-color body are skipped, a different set at every
        // angle. One in front of a feature covers part of it, so those are always drawn.
        let details = shows_details(p, options);
        let lowest = if !details || stack != SliceAxis::Z {
            f64::INFINITY
        } else if p.features.iter().any(|f| f.skin.is_some()) {
            f64::NEG_INFINITY
        } else if v.facing > 0.0 {
            p.features
                .iter()
                .map(|f| f.depth_z(v))
                .fold(f64::INFINITY, f64::min)
        } else {
            f64::INFINITY
        };
        let mut k = 0usize;
        let stack_ch = if stack == SliceAxis::Z { 'z' } else { 'x' };
        for (i, part) in p.vol.parts.iter().enumerate() {
            let slices = if stack == SliceAxis::Z {
                &part.z_slices
            } else {
                &part.x_slices
            };
            let colored = details
                && p.features
                    .iter()
                    .any(|f| f.skin.as_ref().is_some_and(|s| s.part == i));
            let mut last_at = f64::NEG_INFINITY;
            for (j, s) in slices.iter().enumerate() {
                let keep_it = kept[k];
                k += 1;
                let covers = v.facing * s.at > lowest;
                if colored || !keep_it || !(covers || slice_cull(v, s)) {
                    continue;
                }
                if min_shift > 0.0 && !covers {
                    let essential =
                        (s.at == 0.0 && s.inset == 0.0) || j == 0 || j + 1 == slices.len();
                    if !essential && s.at - last_at < min_shift {
                        continue;
                    }
                    last_at = s.at;
                }
                let m = if stack == SliceAxis::Z {
                    plane_matrix(v, s.at, pivot)
                } else {
                    side_plane_matrix(v, s.at, pivot)
                };
                let pid = if let Some(&idx) = path_idx.get(&s.d) {
                    path_order[idx].id.clone()
                } else {
                    let id = p.ids[&s.d].clone();
                    path_idx.insert(s.d.clone(), path_order.len());
                    path_order.push(FramePath {
                        id: id.clone(),
                        d: s.d.clone(),
                        even_odd: s.even_odd,
                        box_: s.box_,
                        round: false,
                    });
                    id
                };
                let depth = if stack == SliceAxis::Z {
                    v.facing * s.at
                } else {
                    -v.s_y * v.c_p * s.at
                };
                items.push((
                    depth,
                    FrameShape::Slice {
                        key: format!("{i}{stack_ch}{j}"),
                        path: pid,
                        matrix: shrink(m),
                    },
                ));
            }
        }

        // How near the features covering each eye come: the eyes are painted over them.
        let mut eye_floor = [f64::NEG_INFINITY; 2];
        if details {
            let mouth = p
                .def
                .details
                .mouth
                .map(|m| p.mouth_piece(mouth_shape(m, pose.eyes.arc, pose.eyes.slit)));
            let centers = eye_centers(p.def.eyes);
            let ground = p.relief.as_ref().map_or(&p.vol, |(vol, _)| vol);
            let mut nearest: Vec<f64> = Vec::with_capacity(p.features.len());
            let mut paint = |depth: f64, key: String, fill: &str, loops: Vec<Vec<Point>>| {
                if !loops.is_empty() {
                    items.push((
                        depth,
                        FrameShape::Paint {
                            key,
                            d: if size.is_none() {
                                loops_path(&loops)
                            } else {
                                String::new()
                            },
                            matrix: shrink(identity_matrix()),
                            fill: fill.to_string(),
                            loops,
                        },
                    ));
                }
            };
            for (i, piece) in p.features.iter().chain(mouth.as_deref()).enumerate() {
                let fill = piece.fill.hex(&color, &ink);
                // A part colored as a whole: these slices take the place of its own.
                if let Some(skin) = &piece.skin {
                    if stack == SliceAxis::Z {
                        for (j, (at, loops)) in skin.z.iter().enumerate() {
                            for (side, z) in [("a", *at), ("b", -at)] {
                                let seen = Skin::project_z(loops, z, v, pivot);
                                paint(v.facing * z + 1e-9, format!("f{i}{side}{j}"), fill, seen);
                            }
                        }
                    } else {
                        for (j, (x, loops)) in skin.x.iter().enumerate() {
                            let seen = Skin::project_x(loops, *x, v, pivot);
                            paint(-v.s_y * v.c_p * x + 1e-9, format!("f{i}x{j}"), fill, seen);
                        }
                    }
                    if stack == SliceAxis::X || v.facing < 0.0 {
                        let behind = if stack == SliceAxis::Z {
                            -piece.depth_z(v)
                        } else {
                            piece.depth_x(v)
                        };
                        paint(
                            behind + 1e-7,
                            format!("f{i}back"),
                            fill,
                            piece.project(ground, v, pivot, true),
                        );
                    }
                }
                let own = if stack == SliceAxis::Z {
                    piece.depth_z(v)
                } else {
                    piece.depth_x(v)
                };
                let near = piece.under.iter().map(|&u| nearest[u]).fold(own, f64::max) + 1e-7;
                paint(
                    near,
                    format!("f{i}"),
                    fill,
                    piece.project(ground, v, pivot, false),
                );
                nearest.push(near);
                for (floor, center) in eye_floor.iter_mut().zip(centers) {
                    if piece.covers(center) {
                        *floor = floor.max(near);
                    }
                }
            }
        }

        for (idx, &e) in states.iter().enumerate() {
            let plane = p.vol.eye_planes[idx];
            if !eye_visible(v, plane) {
                continue;
            }
            let half_w = e.w
                * if e.plain == Some(PlainLook::Pill) {
                    0.5
                } else {
                    HAPPY_ARC_HALF_WIDTH + 0.5 * HAPPY_ARC_STROKE
                };
            let x_depth = -v.s_y * v.c_p;
            let z = plane.z + e.dx * plane.dzdx + e.dy * plane.dzdy;
            let depth = if stack == SliceAxis::Z {
                v.facing * z
                    + v.facing.abs() * (plane.dzdx.abs() * half_w + (plane.dzdy.abs() * e.h) / 2.0)
            } else {
                x_depth * (e.x + e.dx) + x_depth.abs() * half_w
            };
            // An ear may reach under an eye and stand higher than the face there.
            let surface = if details && stack == SliceAxis::Z && v.facing > 0.0 {
                v.facing * p.eye_ground[idx]
            } else {
                f64::NEG_INFINITY
            };
            items.push((
                depth.max(eye_floor[idx]).max(surface) + 1e-6,
                FrameShape::Eye {
                    key: if idx == 0 {
                        "eye-0".into()
                    } else {
                        "eye-1".into()
                    },
                    matrix: shrink(eye_matrix(v, plane, pivot)),
                    mark: eye_mark(e),
                },
            ));
        }
        items.sort_by(|a, c| a.0.total_cmp(&c.0));
    }

    let fixed = if !fx.ribbons.is_empty() || !fx.marks.is_empty() {
        Some(invert(root))
    } else {
        None
    };

    let mut shapes = Vec::with_capacity(items.len() + fx.ribbons.len() + fx.marks.len());
    let mut back_ribbons = Vec::new();
    let mut front_ribbons = Vec::new();
    for (i, r) in fx.ribbons.into_iter().enumerate() {
        let shape = FrameShape::Ribbon {
            key: format!("ribbon-{i}"),
            d: r.d,
            box_: r.box_,
            matrix: fixed.unwrap(),
            front: r.front,
            fill: r.fill,
            gradient: r.gradient,
            points: r.points,
        };
        if r.front {
            front_ribbons.push(shape);
        } else {
            back_ribbons.push(shape);
        }
    }
    shapes.extend(back_ribbons);
    shapes.extend(items.into_iter().map(|(_, s)| s));
    shapes.extend(front_ribbons);

    let mut id_to_d: HashMap<String, String> = path_order
        .iter()
        .map(|fp| (fp.id.clone(), fp.d.clone()))
        .collect();
    for (i, mark) in fx.marks.into_iter().enumerate() {
        let id = match id_to_d.get(&mark.id) {
            Some(existing_d) if existing_d != &mark.d => {
                format!("{}-{}", mark.id, to_base36(hash_string(&mark.d)))
            }
            _ => mark.id.clone(),
        };
        if !id_to_d.contains_key(&id) {
            id_to_d.insert(id.clone(), mark.d.clone());
            path_order.push(FramePath {
                id: id.clone(),
                d: mark.d,
                even_odd: false,
                box_: mark.box_,
                round: mark.round,
            });
        }
        shapes.push(FrameShape::Slice {
            key: format!("mark-{i}"),
            path: id,
            matrix: mat_mul(fixed.unwrap(), mark.matrix),
        });
    }

    AvatarFrame {
        name: p.def.name.clone(),
        color,
        ink,
        paths: path_order,
        root,
        shapes,
        surface: FrameSurface {
            view: v,
            scale: fx.body,
            eyes: if fx.body > 0.0 { eyes } else { Vec::new() },
            details: shows_details(p, options).then_some([pose.eyes.arc, pose.eyes.slit]),
        },
        body_matrix: shrink(identity_matrix()),
    }
}

pub fn avatar_frame(
    def: &AvatarDefinition,
    options: &RenderOptions,
) -> Result<AvatarFrame, String> {
    flat_frame(def, options, None)
}

pub fn live_frame(def: &AvatarDefinition, options: &RenderOptions) -> Result<AvatarFrame, String> {
    flat_frame(def, options, options.size)
}

// ---------------------------------------------------------------------------
// Standalone SVG

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' | '<' | '>' | '"' | '\'' => {
                out.push_str(&format!("&#{};", ch as u32));
            }
            _ => out.push(ch),
        }
    }
    out
}

fn eye_svg(mark: &EyeMark, ink: &str) -> String {
    match mark {
        EyeMark::Path { d } => format!(r#"<path d="{d}" fill="{ink}"/>"#),
        EyeMark::Arc { d, stroke_width } => format!(
            r#"<path d="{d}" fill="none" stroke="{ink}" stroke-width="{}" stroke-linecap="round"/>"#,
            fmt_num(*stroke_width)
        ),
        EyeMark::Pill {
            x,
            y,
            width,
            height,
            radius,
        } => format!(
            r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" fill="{ink}"/>"#,
            fmt_num(*x),
            fmt_num(*y),
            fmt_num(*width),
            fmt_num(*height),
            fmt_num(*radius)
        ),
    }
}

fn ribbon_svg(d: &str, g: &RibbonGradient) -> String {
    let key = format!(
        "{},{},{},{},{}",
        fmt_num(g.x1),
        fmt_num(g.y1),
        fmt_num(g.x2),
        fmt_num(g.y2),
        g.stops.join(",")
    );
    let id = format!("oba-g{}", to_base36(hash_string(&key)));
    let stops: String = g
        .stops
        .iter()
        .enumerate()
        .map(|(i, c)| {
            format!(
                r#"<stop offset="{}" stop-color="{c}"/>"#,
                fmt_num(i as f64 / (g.stops.len() - 1) as f64)
            )
        })
        .collect();
    format!(
        r#"<linearGradient id="{id}" gradientUnits="userSpaceOnUse" x1="{}" y1="{}" x2="{}" y2="{}">{stops}</linearGradient><path d="{d}" fill="url(#{id})"/>"#,
        fmt_num(g.x1),
        fmt_num(g.y1),
        fmt_num(g.x2),
        fmt_num(g.y2)
    )
}

fn serialize_avatar_svg(frame: &AvatarFrame, size_opt: Option<f64>) -> String {
    let mut out = String::with_capacity(4096);
    let label = esc(&frame.name);
    out.push_str(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100""#);
    if let Some(v) = size_opt.filter(|v| v.is_finite() && *v > 0.0) {
        let sz = fmt_num(v.clamp(8.0, 4096.0));
        out.push_str(r#" width=""#);
        out.push_str(&sz);
        out.push_str(r#"" height=""#);
        out.push_str(&sz);
        out.push('"');
    }
    out.push_str(r#" role="img" aria-label=""#);
    out.push_str(&label);
    out.push_str(r#"" overflow="visible"><title>"#);
    out.push_str(&label);
    out.push_str("</title><defs>");
    for d in &frame.paths {
        out.push_str(r#"<path id=""#);
        out.push_str(&d.id);
        out.push_str(r#"" d=""#);
        out.push_str(&esc(&d.d));
        out.push('"');
        if d.even_odd {
            out.push_str(r#" fill-rule="evenodd""#);
        }
        out.push_str("/>");
    }
    out.push_str(r#"</defs><g transform=""#);
    push_mat(&mut out, frame.root);
    out.push_str(r#"" fill=""#);
    out.push_str(&frame.color);
    out.push_str(r#"">"#);
    for s in &frame.shapes {
        match s {
            FrameShape::Slice { path, matrix, .. } => {
                out.push_str(r##"<use href="#"##);
                out.push_str(path);
                out.push_str(r#"" transform=""#);
                push_mat(&mut out, *matrix);
                out.push_str(r#""/>"#);
            }
            FrameShape::Eye { matrix, mark, .. } => {
                out.push_str(r#"<g transform=""#);
                push_mat(&mut out, *matrix);
                out.push_str(r#"">"#);
                out.push_str(&eye_svg(mark, &frame.ink));
                out.push_str("</g>");
            }
            FrameShape::Paint {
                d, matrix, fill, ..
            } => {
                out.push_str(r#"<path d=""#);
                out.push_str(d);
                out.push_str(r#"" fill=""#);
                out.push_str(fill);
                out.push_str(r#"" transform=""#);
                push_mat(&mut out, *matrix);
                out.push_str(r#""/>"#);
            }
            FrameShape::Ribbon {
                d,
                matrix,
                gradient,
                ..
            } => {
                out.push_str(r#"<g transform=""#);
                push_mat(&mut out, *matrix);
                out.push_str(r#"">"#);
                out.push_str(&ribbon_svg(d, gradient));
                out.push_str("</g>");
            }
        }
    }
    out.push_str("</g></svg>");
    out
}

pub fn render_avatar_svg(
    def: &AvatarDefinition,
    options: &RenderOptions,
) -> Result<String, String> {
    let frame = avatar_frame(def, options)?;
    Ok(serialize_avatar_svg(&frame, options.size))
}

// ---------------------------------------------------------------------------
// CSS 3D Scene

fn u_cqw(n: f64) -> String {
    format!("{}cqw", fmt_num(n))
}

fn eye_plane_css(ep: EyePlane) -> String {
    format!(
        "translateZ({}) matrix3d(1,0,{},0,0,1,{},0,0,0,1,0,0,0,0,1)",
        u_cqw(ep.z + CSS_EYE_LIFT),
        fmt_r4(ep.dzdx),
        fmt_r4(ep.dzdy)
    )
}

const FILL: &str = "position:absolute;left:0;top:0;width:100%;height:100%;";

fn slice_markup(s: &VolumeSlice) -> String {
    let pad = 0.3;
    let x = s.box_.x - pad;
    let y = s.box_.y - pad;
    let w = s.box_.w + 2.0 * pad;
    let h = s.box_.h + 2.0 * pad;
    let rule = if s.even_odd {
        r#" fill-rule="evenodd""#
    } else {
        ""
    };
    let place = if s.axis == SliceAxis::Z {
        format!(
            "left:{};top:{};transform:translateZ({})",
            u_cqw(x),
            u_cqw(y),
            u_cqw(s.at)
        )
    } else {
        format!(
            "left:{};top:{};transform-origin:{} 50%;transform:rotateY(90deg)",
            u_cqw(s.at + x),
            u_cqw(y),
            u_cqw(-x)
        )
    };
    format!(
        r#"<svg viewBox="{} {} {} {}" style="position:absolute;width:{};height:{};overflow:visible;{place}" aria-hidden="true"><path d="{}"{rule} fill="currentColor"/></svg>"#,
        fmt_num(x),
        fmt_num(y),
        fmt_num(w),
        fmt_num(h),
        u_cqw(w),
        u_cqw(h),
        s.d
    )
}

fn overlay(side: &str) -> String {
    format!(
        r#"<svg data-fx="{side}" viewBox="0 0 100 100" style="{FILL}overflow:visible;pointer-events:none" fill="currentColor" aria-hidden="true"></svg>"#
    )
}

pub fn render_avatar_scene(def: &AvatarDefinition, depth: Option<f64>) -> Result<String, String> {
    let p = prepare(def, depth_option(depth))?;
    let b = p.vol.bounds;
    let [cx, cy] = pivot_of(b);
    let ink = format!("var(--avatar-ink,{DEFAULT_EYE_COLOR})");
    let stack = |axis: SliceAxis| -> String {
        let name = if axis == SliceAxis::Z { "z" } else { "x" };
        let inner: String = p
            .vol
            .parts
            .iter()
            .flat_map(|part| {
                if axis == SliceAxis::Z {
                    part.z_slices.iter()
                } else {
                    part.x_slices.iter()
                }
            })
            .map(slice_markup)
            .collect();
        format!(
            r#"<div data-stack="{name}" style="{FILL}transform-style:preserve-3d">{inner}</div>"#
        )
    };
    let rest_opts = RenderOptions {
        reduced_motion: true,
        ..Default::default()
    };
    let eyes: String = eye_states(&p, &pose_of(&p, &rest_opts))
        .iter()
        .enumerate()
        .map(|(i, &e)| {
            let box_css = format!(
                "left:{};top:{};width:{};height:{}",
                u_cqw(e.x - e.w / 2.0),
                u_cqw(e.y - e.h / 2.0),
                u_cqw(e.w),
                u_cqw(e.h)
            );
            let vb = format!(
                "{} {} {} {}",
                fmt_num(e.x - e.w / 2.0),
                fmt_num(e.y - e.h / 2.0),
                fmt_num(e.w),
                fmt_num(e.h)
            );
            format!(
                r#"<div data-eye="{i}" style="position:absolute;{box_css};backface-visibility:hidden;transform:{}"><i style="position:absolute;inset:0;border-radius:999px;background:{ink}"></i><svg viewBox="{vb}" style="{FILL}overflow:visible;display:none" aria-hidden="true"><path d="{}" fill="none" stroke="{ink}" stroke-width="{}" stroke-linecap="round"/></svg><svg data-morph viewBox="{vb}" style="{FILL}overflow:visible;display:none" aria-hidden="true"><path fill="{ink}"/></svg></div>"#,
                eye_plane_css(p.vol.eye_planes[i]),
                happy_arc(e),
                fmt_num(e.w * HAPPY_ARC_STROKE)
            )
        })
        .collect();
    Ok(format!(
        r#"<div data-avatar-scene="{}" style="position:relative;width:100%;height:100%;container-type:size">{}<div data-motion style="{FILL}will-change:transform;transform-origin:{} {}"><div data-view style="{FILL}transform-style:preserve-3d;transform-origin:{} {}">{}{}{}</div></div>{}</div>"#,
        p.id,
        overlay("back"),
        u_cqw((b.min_x + b.max_x) / 2.0),
        u_cqw(b.max_y),
        u_cqw(cx),
        u_cqw(cy),
        stack(SliceAxis::Z),
        stack(SliceAxis::X),
        eyes,
        overlay("front")
    ))
}

pub fn scene_frame(def: &AvatarDefinition, options: &RenderOptions) -> Result<SceneFrame, String> {
    let p = prepare(def, depth_option(options.depth))?;
    let pose = pose_of(&p, options);
    let v = view_basis(pose.yaw, pose.pitch);
    let states = eye_states(&p, &pose);
    let stack = active_stack(v);
    let kept = slice_detail(&p, stack, options.size);
    let fx = effects_of(&p, &pose, options, true);
    let piece = |front: bool| -> String {
        fx.ribbons
            .iter()
            .filter(|r| r.front == front)
            .map(|r| ribbon_svg(&r.d, &r.gradient))
            .collect()
    };
    let marks_svg: String = fx
        .marks
        .iter()
        .map(|m| {
            format!(
                r#"<path d="{}" transform="{}"/>"#,
                esc(&m.d),
                format_mat(m.matrix)
            )
        })
        .collect();
    let mut k = 0usize;
    let slices: Vec<bool> = p
        .vol
        .parts
        .iter()
        .flat_map(|part| {
            if stack == SliceAxis::Z {
                part.z_slices.iter()
            } else {
                part.x_slices.iter()
            }
        })
        .map(|s| {
            let keep_it = kept[k];
            k += 1;
            keep_it && slice_cull(v, s)
        })
        .collect();
    let view_prefix = if fx.body < 1.0 {
        format!("scale({}) ", fmt_r4(fx.body))
    } else {
        String::new()
    };
    Ok(SceneFrame {
        scene: p.id.clone(),
        motion: format!(
            "translate(0,{}) rotate({}deg) scale({},{})",
            u_cqw(pose.lift),
            fmt_num(pose.roll),
            fmt_r4(pose.sx),
            fmt_r4(pose.sy)
        ),
        view: format!(
            "{view_prefix}rotateX({}rad) rotateY({}rad)",
            fmt_r4(pose.pitch),
            fmt_r4(pose.yaw)
        ),
        body: fx.body,
        back: piece(false),
        front: format!("{}{marks_svg}", piece(true)),
        stack: if stack == SliceAxis::Z { "z" } else { "x" }.into(),
        slices,
        eyes: states
            .iter()
            .enumerate()
            .map(|(i, &e)| SceneEye {
                visible: eye_visible(v, p.vol.eye_planes[i]),
                happy: e.plain == Some(PlainLook::Arc),
                transform: format!(
                    "{} translate({},{})",
                    eye_plane_css(p.vol.eye_planes[i]),
                    u_cqw(e.dx),
                    u_cqw(e.dy)
                ),
                pill: format!(
                    "translateY({}) scaleY({})",
                    u_cqw(e.shift),
                    fmt_r4(e.open / e.h)
                ),
                d: if e.plain.is_none() {
                    eye_path(e.look, eye_spot(e, false))
                } else {
                    String::new()
                },
            })
            .collect(),
    })
}
