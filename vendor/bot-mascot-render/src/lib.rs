//! Pure-Rust 2D vector rasterizer using tiny-skia.
//! Paints flat avatar frames, eyes, ribbons, and procedural fiber/socket textures.

use bot_mascot_core::color::{Rgb, parse_hex};
use bot_mascot_core::path::{Segment, flatten_path, parse_path};
use bot_mascot_core::render::mat_mul;
use bot_mascot_core::{
    AvatarFrame, Box2D, DEFAULT_COLOR, DEFAULT_EYE_COLOR, EyeMark, FrameShape, Matrix,
};
use std::collections::HashMap;
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LinearGradient, Paint, Path, PathBuilder, Pixmap,
    Point as SkPoint, SpreadMode, Stroke, Transform,
};

pub fn rgb_to_sk_color(rgb: Rgb) -> Color {
    Color::from_rgba8(
        (rgb[0].clamp(0.0, 255.0) + 0.5).floor() as u8,
        (rgb[1].clamp(0.0, 255.0) + 0.5).floor() as u8,
        (rgb[2].clamp(0.0, 255.0) + 0.5).floor() as u8,
        255,
    )
}

pub fn hex_to_sk_color(hex: &str, fallback: &str) -> Color {
    let rgb = parse_hex(hex)
        .or_else(|| parse_hex(fallback))
        .unwrap_or([255.0, 106.0, 26.0]);
    rgb_to_sk_color(rgb)
}

/// Convert an SVG path string into a `tiny_skia::Path`.
/// Handles M, L, C, Q, A (sampled cleanly via core's flattener), Z.
pub fn svg_path_to_skia(d: &str) -> Option<Path> {
    let segs = parse_path(d, false).ok()?;
    let mut pb = PathBuilder::new();
    let (mut px, mut py) = (0.0f64, 0.0f64);
    let (mut sx, mut sy) = (0.0f64, 0.0f64);
    for s in &segs {
        match *s {
            Segment::M { x, y } => {
                pb.move_to(x as f32, y as f32);
                px = x;
                py = y;
                sx = x;
                sy = y;
            }
            Segment::L { x, y } => {
                pb.line_to(x as f32, y as f32);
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
                pb.cubic_to(
                    x1 as f32, y1 as f32, x2 as f32, y2 as f32, x as f32, y as f32,
                );
                px = x;
                py = y;
            }
            Segment::Q { x1, y1, x, y } => {
                pb.quad_to(x1 as f32, y1 as f32, x as f32, y as f32);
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
                // Flatten single arc segment using core's exact SVG F.6.5 sampler
                let arc_segs = [
                    Segment::M { x: px, y: py },
                    Segment::A {
                        rx,
                        ry,
                        rot,
                        large,
                        sweep,
                        x,
                        y,
                    },
                    Segment::Z,
                ];
                let polys = flatten_path(&arc_segs);
                if let Some(poly) = polys.first() {
                    for &[ax, ay] in poly.iter().skip(1) {
                        pb.line_to(ax as f32, ay as f32);
                    }
                } else {
                    pb.line_to(x as f32, y as f32);
                }
                px = x;
                py = y;
            }
            Segment::Z => {
                pb.close();
                px = sx;
                py = sy;
            }
        }
    }
    pb.finish()
}

/// Build an open SVG path (like happyArc `M...Q...`) without implicit Z close.
pub fn open_svg_path_to_skia(d: &str) -> Option<Path> {
    // Parse M and Q directly for open strokes (parse_path implicitly closes subpaths with Z)
    let mut pb = PathBuilder::new();
    let mut nums = Vec::new();
    let bytes = d.as_bytes();
    let mut i = 0;
    let mut cmds = Vec::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphabetic() {
            cmds.push((b as char, nums.len()));
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() || b == b',' {
            i += 1;
            continue;
        }
        let start = i;
        if bytes[i] == b'+' || bytes[i] == b'-' {
            i += 1;
        }
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            i += 1;
        }
        if let Ok(v) = d[start..i].parse::<f32>() {
            nums.push(v);
        } else {
            i += 1;
        }
    }
    for idx in 0..cmds.len() {
        let (c, start) = cmds[idx];
        let end = if idx + 1 < cmds.len() {
            cmds[idx + 1].1
        } else {
            nums.len()
        };
        let slice = &nums[start..end];
        match c {
            'M' if slice.len() >= 2 => pb.move_to(slice[0], slice[1]),
            'L' if slice.len() >= 2 => pb.line_to(slice[0], slice[1]),
            'Q' if slice.len() >= 4 => pb.quad_to(slice[0], slice[1], slice[2], slice[3]),
            'C' if slice.len() >= 6 => {
                pb.cubic_to(slice[0], slice[1], slice[2], slice[3], slice[4], slice[5])
            }
            'Z' | 'z' => pb.close(),
            _ => {}
        }
    }
    pb.finish()
}

pub fn eye_box(mark: &EyeMark) -> Box2D {
    match mark {
        EyeMark::Pill {
            x,
            y,
            width,
            height,
            ..
        } => Box2D {
            x: *x,
            y: *y,
            w: *width,
            h: *height,
        },
        EyeMark::Arc { d, stroke_width } => path_nums_box(d, *stroke_width),
        EyeMark::Path { d } => path_nums_box(d, 0.0),
    }
}

fn path_nums_box(d: &str, reach: f64) -> Box2D {
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    let bytes = d.as_bytes();
    let mut i = 0;
    let mut parity = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'-' || b.is_ascii_digit() {
            let start = i;
            if b == b'-' {
                i += 1;
            }
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            if let Ok(v) = d[start..i].parse::<f64>() {
                if parity % 2 == 0 {
                    xs.push(v);
                } else {
                    ys.push(v);
                }
                parity += 1;
            }
        } else {
            i += 1;
        }
    }
    let min_x = xs.iter().copied().fold(f64::INFINITY, f64::min) - reach;
    let max_x = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max) + reach;
    let min_y = ys.iter().copied().fold(f64::INFINITY, f64::min) - reach;
    let max_y = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max) + reach;
    Box2D {
        x: min_x,
        y: min_y,
        w: max_x - min_x,
        h: max_y - min_y,
    }
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    // Cubic approximation of quarter-circle: kappa = 4/3 * tan(pi/8) ≈ 0.55228475
    const K: f32 = 0.55228475;
    let c = r * K;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + c, y, x + w, y + r - c, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + c, x + w - r + c, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - c, y + h, x, y + h - r + c, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - c, x + r - c, y, x + r, y);
    pb.close();
    pb.finish()
}

pub fn paint_eye_on_pixmap(pixmap: &mut Pixmap, mark: &EyeMark, ink: Color, transform: Transform) {
    let mut paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    paint.set_color(ink);
    match mark {
        EyeMark::Path { d } => {
            if let Some(path) = svg_path_to_skia(d) {
                pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
            }
        }
        EyeMark::Arc { d, stroke_width } => {
            if let Some(path) = open_svg_path_to_skia(d) {
                let stroke = Stroke {
                    width: *stroke_width as f32,
                    line_cap: LineCap::Round,
                    ..Default::default()
                };
                pixmap.stroke_path(&path, &paint, &stroke, transform, None);
            }
        }
        EyeMark::Pill {
            x,
            y,
            width,
            height,
            radius,
        } => {
            if let Some(path) = rounded_rect_path(
                *x as f32,
                *y as f32,
                *width as f32,
                *height as f32,
                *radius as f32,
            ) {
                pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
            }
        }
    }
}

pub fn matrix_to_skia(m: Matrix, scale: f64, offset_x: f64, offset_y: f64) -> Transform {
    Transform::from_row(
        (scale * m[0]) as f32,
        (scale * m[1]) as f32,
        (scale * m[2]) as f32,
        (scale * m[3]) as f32,
        (scale * m[4] - offset_x) as f32,
        (scale * m[5] - offset_y) as f32,
    )
}

/// Paint a ribbon shape onto a pixmap with its exact linear gradient.
pub fn paint_ribbon_on_pixmap(
    pixmap: &mut Pixmap,
    d: &str,
    points: &[[f64; 2]],
    gradient: &bot_mascot_core::RibbonGradient,
    transform: Transform,
) {
    let path = if !points.is_empty() {
        let mut pb = PathBuilder::new();
        pb.move_to(points[0][0] as f32, points[0][1] as f32);
        for &[px, py] in points.iter().skip(1) {
            pb.line_to(px as f32, py as f32);
        }
        pb.close();
        pb.finish()
    } else {
        svg_path_to_skia(d)
    };
    let Some(path) = path else {
        return;
    };
    let n = gradient.stops.len();
    let stops: Vec<GradientStop> = gradient
        .stops
        .iter()
        .enumerate()
        .map(|(i, hex)| {
            let pos = if n > 1 {
                i as f32 / (n - 1) as f32
            } else {
                0.0
            };
            GradientStop::new(pos, hex_to_sk_color(hex, DEFAULT_COLOR))
        })
        .collect();
    let shader = LinearGradient::new(
        SkPoint::from_xy(gradient.x1 as f32, gradient.y1 as f32),
        SkPoint::from_xy(gradient.x2 as f32, gradient.y2 as f32),
        stops,
        SpreadMode::Pad,
        Transform::identity(),
    );
    let mut paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    if let Some(sh) = shader {
        paint.shader = sh;
    } else if let Some(first) = gradient.stops.first() {
        paint.set_color(hex_to_sk_color(first, DEFAULT_COLOR));
    }
    pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
}

/// Fill a feature or the mouth.
pub fn paint_loops_on_pixmap(
    pixmap: &mut Pixmap,
    loops: &[Vec<[f64; 2]>],
    fill: &str,
    tf: Transform,
) {
    let mut pb = PathBuilder::new();
    for pts in loops {
        for (i, p) in pts.iter().enumerate() {
            if i == 0 {
                pb.move_to(p[0] as f32, p[1] as f32);
            } else {
                pb.line_to(p[0] as f32, p[1] as f32);
            }
        }
        pb.close();
    }
    if let Some(path) = pb.finish() {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(hex_to_sk_color(fill, DEFAULT_COLOR));
        pixmap.fill_path(&path, &paint, FillRule::Winding, tf, None);
    }
}

/// Paint a flat AvatarFrame onto a `size x size` pixmap covering the `0 0 100 100` viewBox
/// (or a custom viewBox square `(origin_x, origin_y, span)`).
pub fn paint_flat_frame(
    frame: &AvatarFrame,
    width: u32,
    height: u32,
    origin_x: f64,
    origin_y: f64,
    span: f64,
) -> Pixmap {
    let mut pixmap = Pixmap::new(width, height).expect("valid pixmap size");
    let scale = width as f64 / span;
    let off_x = origin_x * scale;
    let off_y = origin_y * scale;

    let fill_color = hex_to_sk_color(&frame.color, DEFAULT_COLOR);
    let ink_color = hex_to_sk_color(&frame.ink, DEFAULT_EYE_COLOR);

    let mut path_map: HashMap<&str, (Option<Path>, FillRule)> = HashMap::new();
    for fp in &frame.paths {
        let rule = if fp.even_odd {
            FillRule::EvenOdd
        } else {
            FillRule::Winding
        };
        path_map.insert(&fp.id, (svg_path_to_skia(&fp.d), rule));
    }

    let mut fill_paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    fill_paint.set_color(fill_color);

    for shape in &frame.shapes {
        match shape {
            FrameShape::Slice { path, matrix, .. } => {
                let m = mat_mul(frame.root, *matrix);
                let tf = matrix_to_skia(m, scale, off_x, off_y);
                if let Some((Some(sk_path), rule)) = path_map.get(path.as_str()) {
                    pixmap.fill_path(sk_path, &fill_paint, *rule, tf, None);
                }
            }
            FrameShape::Eye { matrix, mark, .. } => {
                let m = mat_mul(frame.root, *matrix);
                let tf = matrix_to_skia(m, scale, off_x, off_y);
                paint_eye_on_pixmap(&mut pixmap, mark, ink_color, tf);
            }
            FrameShape::Paint {
                matrix,
                loops,
                fill,
                ..
            } => {
                let m = mat_mul(frame.root, *matrix);
                let tf = matrix_to_skia(m, scale, off_x, off_y);
                paint_loops_on_pixmap(&mut pixmap, loops, fill, tf);
            }
            FrameShape::Ribbon {
                d,
                matrix,
                gradient,
                points,
                ..
            } => {
                let m = mat_mul(frame.root, *matrix);
                let tf = matrix_to_skia(m, scale, off_x, off_y);
                paint_ribbon_on_pixmap(&mut pixmap, d, points, gradient, tf);
            }
        }
    }
    pixmap
}

/// Generate the 128x128 tileable fiber texture used by the fluffy material (matches fluffy/renderer.ts `fiberTile`).
pub fn fiber_tile_rgba() -> Vec<u8> {
    let size = 128u32;
    let size_f = size as f64;
    let mut pixmap = Pixmap::new(size, size).unwrap();
    pixmap.fill(Color::from_rgba8(0x25, 0x25, 0x25, 255));

    let mut seed: u32 = 9213;
    let mut rand = || -> f64 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed as f64) / 4294967296.0
    };

    for _ in 0..1400 {
        let x = rand() * size_f;
        let y = rand() * size_f;
        let angle = 2.4 * (y * std::f64::consts::PI / 32.0).sin()
            + 1.4 * (x * std::f64::consts::PI / 32.0).cos()
            + (rand() - 0.5) * 3.3;
        let dx = angle.cos();
        let dy = angle.sin();
        let length = 3.0 + rand() * 8.0;
        let curl = (rand() - 0.5) * length;
        let grey = ((55.0 + 200.0 * rand()) + 0.5).floor() as u8;
        let line_width = (0.8 + rand() * 1.5) as f32;

        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(Color::from_rgba8(grey, grey, grey, 255));
        let stroke = Stroke {
            width: line_width,
            line_cap: LineCap::Round,
            ..Default::default()
        };

        for ox in [-size_f, 0.0, size_f] {
            for oy in [-size_f, 0.0, size_f] {
                if x + ox < -12.0
                    || x + ox > size_f + 12.0
                    || y + oy < -12.0
                    || y + oy > size_f + 12.0
                {
                    continue;
                }
                let mut pb = PathBuilder::new();
                pb.move_to((x + ox) as f32, (y + oy) as f32);
                pb.quad_to(
                    (x + ox + dx * length * 0.5 - dy * curl) as f32,
                    (y + oy + dy * length * 0.5 + dx * curl) as f32,
                    (x + ox + dx * length) as f32,
                    (y + oy + dy * length) as f32,
                );
                if let Some(path) = pb.finish() {
                    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                }
            }
        }
    }
    pixmap.data().to_vec()
}
