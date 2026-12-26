//! Avatar definition validation (v1, and v2 with details) and body analysis.
//! Matches Open Bot Avatar's validate.ts.

use crate::color::{js_round, parse_hex, to_hex};
use crate::features::{mouth_outline, mouth_shape};
use crate::path::{
    Bounds, EdgeBands, PATH_MAX_CHARS, Point, bounds, filled_area, flatten_path, is_inside,
    parse_path, serialize_path, split_subpaths,
};
use crate::types::{
    AvatarBody, AvatarDefinition, AvatarDetails, AvatarEyes, AvatarFeature, AvatarMouth, BODY_FILL,
    ValidationResult,
};
use crate::volume::edge_distance;
use serde_json::Value;

pub const EYE_W: f64 = 4.0;
pub const EYE_H: f64 = 11.0;
pub const BODY_MIN: f64 = 6.0;
pub const BODY_MAX: f64 = 94.0;
const EYE_MARGIN: f64 = 1.2;
pub const GAZE_X: f64 = 1.5;
pub const GAZE_Y: f64 = 1.1;

pub const HAPPY_ARC_HALF_WIDTH: f64 = 0.72;
pub const HAPPY_ARC_BASE: f64 = 0.1;
pub const HAPPY_ARC_PEAK: f64 = 0.42;
pub const HAPPY_ARC_STROKE: f64 = 0.6;

pub const EYE_CLEARANCE: f64 = 1.5;
pub const RECESS_MAX_AREA: usize = 110;

const TOP_KEYS: &[&str] = &["version", "id", "name", "body", "eyes"];
const TOP_KEYS_V2: &[&str] = &[
    "version", "id", "name", "body", "eyes", "palette", "features", "mouth",
];
const FEATURE_KEYS: &[&str] = &["id", "path", "fill", "raise"];
const MOUTH_KEYS: &[&str] = &["x", "y", "width"];

pub const MAX_PALETTE: usize = 8;
pub const MAX_FEATURES: usize = 12;
pub const MAX_RAISE: f64 = 8.0;
/// Shortest side of a feature outline.
const FEATURE_MIN: f64 = 1.5;
/// How far a feature may cross the body's edge, so it can trace that edge.
const FEATURE_OVERHANG: f64 = 1.0;
const MOUTH_WIDTH: [f64; 2] = [5.0, 40.0];
const EYE_KEYS: &[&str] = &["x", "y", "spacing", "scale"];

#[derive(Debug, Clone)]
pub struct BodyHole {
    pub d: String,
    pub area: usize,
}

#[derive(Debug, Clone)]
pub struct BodySubpath {
    pub d: String,
    pub polys: Vec<Vec<Point>>,
    pub hole: bool,
    pub probe: Option<Point>,
}

#[derive(Debug, Clone)]
pub struct BodyAnalysis {
    pub polys: Vec<Vec<Point>>,
    pub bounds: Bounds,
    pub area: usize,
    pub holes: Vec<BodyHole>,
    pub subpaths: Vec<BodySubpath>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GazeRange {
    pub left: f64,
    pub right: f64,
    pub up: f64,
    pub down: f64,
}

fn sign_f64(v: f64) -> f64 {
    if v > 0.0 {
        1.0
    } else if v < 0.0 {
        -1.0
    } else {
        0.0
    }
}

fn eye_outline(cx: f64, cy: f64, scale: f64, margin: f64) -> Vec<Point> {
    let hw = (EYE_W * scale) / 2.0 + margin;
    let hh = (EYE_H * scale) / 2.0 + margin;
    let mut pts = Vec::with_capacity(23);
    let straight = hh - hw;
    for k in 0..16 {
        let a = (k as f64 / 16.0) * std::f64::consts::TAU;
        let sa = a.sin();
        let x = a.cos() * hw;
        let y = sa * hw + sign_f64(sa) * straight.max(0.0);
        pts.push([cx + x, cy + y]);
    }
    for f in [-0.5, 0.0, 0.5] {
        pts.push([cx - hw, cy + f * straight]);
        pts.push([cx + hw, cy + f * straight]);
    }
    pts.push([cx, cy]);
    pts
}

fn drawn_eye_outline(cx: f64, cy: f64, scale: f64, margin: f64) -> Vec<Point> {
    let mut pts = eye_outline(cx, cy, scale, margin);
    let w = EYE_W * scale;
    let h = EYE_H * scale;
    let x0 = cx - HAPPY_ARC_HALF_WIDTH * w;
    let x1 = cx + HAPPY_ARC_HALF_WIDTH * w;
    let yb = cy + HAPPY_ARC_BASE * h;
    let yc = cy - HAPPY_ARC_PEAK * h;
    let r = (HAPPY_ARC_STROKE * w) / 2.0 + margin;
    for i in 0..=8 {
        let t = i as f64 / 8.0;
        let m = 1.0 - t;
        let x = m * m * x0 + 2.0 * m * t * cx + t * t * x1;
        let y = (m * m + t * t) * yb + 2.0 * m * t * yc;
        for k in 0..8 {
            let a = (k as f64 / 8.0) * std::f64::consts::TAU;
            pts.push([x + a.cos() * r, y + a.sin() * r]);
        }
    }
    pts
}

pub fn eye_centers(eyes: AvatarEyes) -> [Point; 2] {
    [
        [eyes.x - eyes.spacing / 2.0, eyes.y],
        [eyes.x + eyes.spacing / 2.0, eyes.y],
    ]
}

pub fn eyes_fit(
    polys: &[Vec<Point>],
    eyes: AvatarEyes,
    dx: f64,
    dy: f64,
    margin: f64,
) -> Option<Point> {
    let index = EdgeBands::new(polys);
    for [cx, cy] in eye_centers(eyes) {
        for [x, y] in eye_outline(cx + dx, cy + dy, eyes.scale, margin) {
            if index.winding(x, y) == 0 {
                return Some([x, y]);
            }
        }
    }
    None
}

pub fn drawn_eyes_fit(
    polys: &[Vec<Point>],
    eyes: AvatarEyes,
    dx: f64,
    dy: f64,
    margin: f64,
) -> Option<Point> {
    let index = EdgeBands::new(polys);
    for [cx, cy] in eye_centers(eyes) {
        for [x, y] in drawn_eye_outline(cx + dx, cy + dy, eyes.scale, margin) {
            if index.winding(x, y) == 0 {
                return Some([x, y]);
            }
        }
    }
    None
}

pub fn eye_clearance(polys: &[Vec<Point>], eyes: AvatarEyes) -> f64 {
    if drawn_eyes_fit(polys, eyes, 0.0, 0.0, 0.0).is_some() {
        return 0.0;
    }
    let mut lo = 0.0;
    let mut hi = 20.0;
    while hi - lo > 0.05 {
        let mid = (lo + hi) / 2.0;
        if drawn_eyes_fit(polys, eyes, 0.0, 0.0, mid).is_some() {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    (lo * 10.0).floor() / 10.0
}

pub fn gaze_range(polys: &[Vec<Point>], eyes: AvatarEyes) -> GazeRange {
    let reach = |ux: f64, uy: f64| -> f64 {
        for k in [1.0, 0.8, 0.6, 0.4, 0.2] {
            if drawn_eyes_fit(
                polys,
                eyes,
                ux * k * GAZE_X * eyes.scale,
                uy * k * GAZE_Y * eyes.scale,
                EYE_CLEARANCE,
            )
            .is_none()
            {
                return k;
            }
        }
        0.0
    };
    GazeRange {
        left: reach(-1.0, 0.0),
        right: reach(1.0, 0.0),
        up: reach(0.0, -1.0),
        down: reach(0.0, 1.0),
    }
}

pub fn analyze_body(path: &str, bounded: bool) -> Result<BodyAnalysis, crate::path::PathError> {
    let segs = parse_path(path, bounded)?;
    let polys = flatten_path(&segs);
    let b = bounds(&polys);
    let whole = EdgeBands::new(&polys);
    let mut holes = Vec::new();
    let mut subpaths = Vec::new();
    for sub in split_subpaths(&segs) {
        let own = flatten_path(&sub);
        if own.is_empty() {
            continue;
        }
        let ob = bounds(&own);
        let mut inside = 0.0f64;
        let mut cut = 0.0f64;
        let mut probe: Option<Point> = None;
        let mut cut_probe: Option<Point> = None;
        let step = if (ob.max_x - ob.min_x) * (ob.max_y - ob.min_y) < 900.0 {
            0.5
        } else {
            1.0
        };
        let alone = own.len() == polys.len();
        let mut xs = Vec::new();
        let mut x = ob.min_x.floor() + step / 2.0;
        while x < ob.max_x {
            xs.push(x);
            x += step;
        }
        let mut mine = vec![0u8; xs.len()];
        let mut all = vec![0u8; xs.len()];
        let self_bands = EdgeBands::new(&own);
        let mut y = ob.min_y.floor() + step / 2.0;
        while y < ob.max_y {
            self_bands.inside_row(y, &xs, &mut mine);
            if !alone {
                whole.inside_row(y, &xs, &mut all);
            }
            for k in 0..xs.len() {
                if mine[k] == 0 {
                    continue;
                }
                inside += 1.0;
                if probe.is_none() {
                    probe = Some([xs[k], y]);
                }
                if !alone && all[k] == 0 {
                    cut += 1.0;
                    if cut_probe.is_none() {
                        cut_probe = Some([xs[k], y]);
                    }
                }
            }
            y += step;
        }
        cut *= step * step * 4.0;
        inside *= step * step * 4.0;
        let d = serialize_path(&sub);
        let hole = inside > 0.0 && cut / inside > 0.6;
        if hole {
            holes.push(BodyHole {
                d: d.clone(),
                area: js_round(cut / 4.0) as usize,
            });
        }
        subpaths.push(BodySubpath {
            d,
            polys: own,
            hole,
            probe: if hole { cut_probe } else { probe },
        });
    }
    let area = filled_area(&polys, b);
    Ok(BodyAnalysis {
        polys,
        bounds: b,
        area,
        holes,
        subpaths,
    })
}

fn r1(n: f64) -> f64 {
    js_round(n * 10.0) / 10.0
}

fn is_valid_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 40 {
        return false;
    }
    let is_alnum = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    if !is_alnum(bytes[0]) || !is_alnum(bytes[bytes.len() - 1]) {
        return false;
    }
    bytes.iter().all(|&b| is_alnum(b) || b == b'-')
}

/// The v2 fields. `body` is absent when the body itself is invalid; placement is then unchecked.
fn validate_details(
    obj: &serde_json::Map<String, Value>,
    body: Option<&BodyAnalysis>,
    errors: &mut Vec<String>,
) -> AvatarDetails {
    let mut details = AvatarDetails::default();
    let on_body = |[x, y]: Point| -> bool {
        body.is_none_or(|b| {
            is_inside(&b.polys, x, y) || edge_distance(&b.polys, x, y) <= FEATURE_OVERHANG
        })
    };

    match obj.get("palette").map(|v| v.as_object()) {
        None => {}
        Some(None) => errors.push("palette must be an object of name: \"#rrggbb\"".into()),
        Some(Some(entries)) => {
            if entries.len() > MAX_PALETTE {
                errors.push(format!("palette has more than {MAX_PALETTE} colors"));
            }
            for (name, value) in entries {
                if !is_valid_id(name) {
                    errors.push(format!(
                        "palette name \"{name}\" must be a lowercase slug of 1-40 chars [a-z0-9-]"
                    ));
                }
                match value.as_str().and_then(parse_hex) {
                    Some(rgb) => {
                        details.palette.insert(name.clone(), to_hex(rgb));
                    }
                    None => errors.push(format!(
                        "palette.{name} must be a hex color like \"#8a5a3c\""
                    )),
                }
            }
        }
    }

    match obj.get("features").map(|v| v.as_array()) {
        None => {}
        Some(None) => errors.push("features must be a list".into()),
        Some(Some(list)) => {
            if list.len() > MAX_FEATURES {
                errors.push(format!("more than {MAX_FEATURES} features"));
            }
            let mut length = 0;
            for (i, item) in list.iter().take(MAX_FEATURES).enumerate() {
                let at = format!("features[{i}]");
                let Some(f) = item.as_object() else {
                    errors.push(format!(
                        "{at} must be an object {{ id, path, fill, raise? }}"
                    ));
                    continue;
                };
                for k in f.keys() {
                    if !FEATURE_KEYS.contains(&k.as_str()) {
                        errors.push(format!(
                            "unknown field \"{at}.{k}\" (allowed: {})",
                            FEATURE_KEYS.join(", ")
                        ));
                    }
                }
                let id = f.get("id").and_then(|v| v.as_str()).unwrap_or("");
                if !is_valid_id(id) {
                    errors.push(format!(
                        "{at}.id must be a lowercase slug of 1-40 chars [a-z0-9-]"
                    ));
                } else if details.features.iter().any(|o| o.id == id) {
                    errors.push(format!("{at}.id \"{id}\" is already used"));
                }
                let fill = f.get("fill").and_then(|v| v.as_str()).unwrap_or("");
                let named = obj.get("palette").and_then(|p| p.get(fill)).is_some();
                if fill != BODY_FILL && !named {
                    errors.push(format!(
                        "{at}.fill \"{fill}\" is not in the palette (use one of its names, or \"{BODY_FILL}\")"
                    ));
                }
                let raise = match f.get("raise") {
                    None => 0.0,
                    Some(v) => match v.as_f64().filter(|r| (0.0..=MAX_RAISE).contains(r)) {
                        Some(r) => r,
                        None => {
                            errors.push(format!("{at}.raise must be a number in 0..{MAX_RAISE}"));
                            0.0
                        }
                    },
                };
                let Some(raw) = f.get("path").and_then(|v| v.as_str()) else {
                    errors.push(format!("{at}.path must be a string"));
                    continue;
                };
                let path = match parse_path(raw, true) {
                    Ok(segs) => serialize_path(&segs),
                    Err(e) => {
                        errors.push(format!("{at}.path: {e}"));
                        continue;
                    }
                };
                length += path.len();
                match analyze_body(&path, true) {
                    Err(e) => errors.push(format!("{at}.path: {e}")),
                    Ok(shape) => {
                        if shape.subpaths.iter().any(|s| {
                            let b = bounds(&s.polys);
                            (b.max_x - b.min_x).min(b.max_y - b.min_y) < FEATURE_MIN
                        }) {
                            errors.push(format!(
                                "{at}.path has an outline thinner than {FEATURE_MIN} units"
                            ));
                        }
                        if let Some(p) = shape.polys.iter().flatten().find(|p| !on_body(**p)) {
                            errors.push(format!(
                                "{at} leaves the body at ({}, {}); features are drawn on the body, so add whatever changes the silhouette to body.path",
                                r1(p[0]),
                                r1(p[1])
                            ));
                        }
                    }
                }
                details.features.push(AvatarFeature {
                    id: id.to_string(),
                    path,
                    fill: fill.to_string(),
                    raise,
                });
            }
            if length > PATH_MAX_CHARS {
                errors.push(format!(
                    "feature paths add up to more than {PATH_MAX_CHARS} characters"
                ));
            }
        }
    }

    match obj.get("mouth").map(|v| v.as_object()) {
        None => {}
        Some(None) => errors.push("mouth must be an object { x, y, width }".into()),
        Some(Some(m)) => {
            for k in m.keys() {
                if !MOUTH_KEYS.contains(&k.as_str()) {
                    errors.push(format!(
                        "unknown field \"mouth.{k}\" (allowed: {})",
                        MOUTH_KEYS.join(", ")
                    ));
                }
            }
            let num = |k: &str| m.get(k).and_then(|v| v.as_f64()).filter(|v| v.is_finite());
            match (num("x"), num("y"), num("width")) {
                (Some(x), Some(y), Some(width)) => {
                    let [lo, hi] = MOUTH_WIDTH;
                    if !(lo..=hi).contains(&width) {
                        errors.push(format!("mouth.width {width} out of range {lo}..{hi}"));
                    }
                    let mouth = AvatarMouth { x, y, width };
                    // Both looks: resting, and wide open.
                    if let Some(p) = [0.0, 1.0]
                        .iter()
                        .flat_map(|&arc| mouth_outline(mouth_shape(mouth, arc, 0.0)))
                        .find(|p| !on_body(*p))
                    {
                        errors.push(format!(
                            "mouth leaves the body at ({}, {}) when it moves; make it narrower or move it inward",
                            r1(p[0]),
                            r1(p[1])
                        ));
                    }
                    details.mouth = Some(mouth);
                }
                _ => errors.push("mouth.x, mouth.y, mouth.width must be finite numbers".into()),
            }
        }
    }
    details
}

/// Validate a JSON value against the avatar definition contract, v1 or v2.
pub fn validate_avatar_value(input: &Value) -> ValidationResult {
    let mut errors = Vec::new();
    let Some(obj) = input.as_object() else {
        return ValidationResult::Err(vec!["definition must be a JSON object".into()]);
    };

    let version = match obj.get("version").and_then(|v| v.as_f64()) {
        Some(1.0) => 1u8,
        Some(2.0) => 2,
        _ => {
            errors.push("version must be 1 or 2".into());
            1
        }
    };
    let top_keys = if version == 2 { TOP_KEYS_V2 } else { TOP_KEYS };
    for k in obj.keys() {
        if !top_keys.contains(&k.as_str()) {
            let hint = if TOP_KEYS_V2.contains(&k.as_str()) {
                "needs \"version\": 2".to_string()
            } else {
                format!("allowed: {}", top_keys.join(", "))
            };
            errors.push(format!("unknown field \"{k}\" ({hint})"));
        }
    }

    let id = obj.get("id").and_then(|v| v.as_str());
    if !id.is_some_and(is_valid_id) {
        errors.push("id must be a lowercase slug of 1-40 chars [a-z0-9-]".into());
    }

    let name = obj
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .unwrap_or("");
    let bad_name_char = name
        .chars()
        .any(|c| (c as u32) <= 0x1f || c == '<' || c == '>');
    if name.is_empty() || name.chars().count() > 40 || bad_name_char {
        errors.push("name must be 1-40 printable characters without < or >".into());
    }

    let mut path: Option<&str> = None;
    match obj.get("body").and_then(|v| v.as_object()) {
        None => errors.push("body must be an object { \"path\": \"...\" }".into()),
        Some(body_obj) => {
            for k in body_obj.keys() {
                if k != "path" {
                    errors.push(format!(
                        "unknown field \"body.{k}\" (only \"path\" is allowed)"
                    ));
                }
            }
            match body_obj.get("path").and_then(|v| v.as_str()) {
                Some(p) => path = Some(p),
                None => errors.push("body.path must be a string".into()),
            }
        }
    }

    let mut eyes: Option<AvatarEyes> = None;
    match obj.get("eyes").and_then(|v| v.as_object()) {
        None => errors.push("eyes must be an object { x, y, spacing, scale }".into()),
        Some(e) => {
            for k in e.keys() {
                if !EYE_KEYS.contains(&k.as_str()) {
                    errors.push(format!(
                        "unknown field \"eyes.{k}\" (allowed: {})",
                        EYE_KEYS.join(", ")
                    ));
                }
            }
            let get_num = |k: &str| e.get(k).and_then(|v| v.as_f64()).filter(|v| v.is_finite());
            let bad: Vec<&str> = EYE_KEYS
                .iter()
                .copied()
                .filter(|k| get_num(k).is_none())
                .collect();
            if !bad.is_empty() {
                errors.push(format!(
                    "eyes.{} must be finite numbers",
                    bad.join(", eyes.")
                ));
            } else {
                let parsed = AvatarEyes {
                    x: get_num("x").unwrap(),
                    y: get_num("y").unwrap(),
                    spacing: get_num("spacing").unwrap(),
                    scale: get_num("scale").unwrap(),
                };
                if parsed.scale < 0.6 || parsed.scale > 1.8 {
                    errors.push(format!("eyes.scale {} out of range 0.6..1.8", parsed.scale));
                }
                let min_spacing = EYE_W * parsed.scale * 1.75;
                if parsed.spacing < min_spacing || parsed.spacing > 40.0 {
                    errors.push(format!(
                        "eyes.spacing {} out of range {}..40 for scale {}",
                        parsed.spacing,
                        r1(min_spacing),
                        parsed.scale
                    ));
                }
                eyes = Some(parsed);
            }
        }
    }

    let mut normalized = String::new();
    let mut body: Option<BodyAnalysis> = None;
    if let Some(p) = path {
        match parse_path(p, true) {
            Ok(segs) => {
                normalized = serialize_path(&segs);
                match analyze_body(&normalized, true) {
                    Ok(b) => body = Some(b),
                    Err(err) => errors.push(format!("body.path: {err}")),
                }
            }
            Err(err) => errors.push(format!("body.path: {err}")),
        }
    }

    if let Some(ref b_an) = body {
        let b = b_an.bounds;
        let mut out = Vec::new();
        if b.min_x < BODY_MIN {
            out.push(format!("left edge x={}", r1(b.min_x)));
        }
        if b.min_y < BODY_MIN {
            out.push(format!("top edge y={}", r1(b.min_y)));
        }
        if b.max_x > BODY_MAX {
            out.push(format!("right edge x={}", r1(b.max_x)));
        }
        if b.max_y > BODY_MAX {
            out.push(format!("bottom edge y={}", r1(b.max_y)));
        }
        if !out.is_empty() {
            errors.push(format!(
                "body.path leaves the safe area ({}); keep geometry within 8..92",
                out.join(", ")
            ));
        }
        let w = b.max_x - b.min_x;
        let h = b.max_y - b.min_y;
        if w.max(h) < 40.0 || w.min(h) < 14.0 {
            errors.push(format!(
                "body is too small ({}x{}); use at least 40 units on the long side and 14 on the short side",
                r1(w),
                r1(h)
            ));
        }
        if b_an.area < 600 {
            errors.push(format!(
                "body fill area {} is too thin to carry eyes; must be at least 600 units²",
                b_an.area
            ));
        }
        if let Some(e) = eyes
            && let Some(miss) = eyes_fit(&b_an.polys, e, 0.0, 0.0, EYE_MARGIN)
        {
            errors.push(format!(
                "eyes must sit inside the body with {EYE_MARGIN} units margin; point ({}, {}) is outside or in a hole. Move eyes.x/y toward the widest solid area, reduce spacing or scale.",
                r1(miss[0]),
                r1(miss[1])
            ));
        }
    }

    let details = if version == 2 {
        validate_details(obj, body.as_ref(), &mut errors)
    } else {
        AvatarDetails::default()
    };

    if !errors.is_empty() {
        return ValidationResult::Err(errors);
    }
    let Some(eyes) = eyes else {
        return ValidationResult::Err(errors);
    };
    ValidationResult::Ok(AvatarDefinition {
        version,
        id: id.unwrap().to_string(),
        name: name.to_string(),
        body: AvatarBody { path: normalized },
        eyes,
        details,
    })
}

/// Validate a typed `AvatarDefinition` (serializes to Value and runs full contract validation).
pub fn validate_avatar(def: &AvatarDefinition) -> ValidationResult {
    match serde_json::to_value(def) {
        Ok(val) => validate_avatar_value(&val),
        Err(e) => ValidationResult::Err(vec![e.to_string()]),
    }
}
