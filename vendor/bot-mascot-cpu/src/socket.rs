//! Eye socket signed-distance field tile generation (96x96 R8).
//! Matches Open Bot Avatar's dom/materials/socket.ts.

use crate::flat::{eye_box, paint_eye_on_pixmap};
use bot_mascot_core::EyeMark;
use tiny_skia::{Color, Pixmap, Transform};

pub const SOCKET_TILE: u32 = 96;
pub const SOCKET_PAD: f64 = 3.8;

pub fn exposed_height(w: f64, h: f64) -> f64 {
    let openness = (h / w - 1.0).clamp(0.0, 1.0);
    0.8 - 0.175 * openness
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SocketRegion {
    pub cx: f64,
    pub cy: f64,
    pub w: f64,
    pub h: f64,
    pub span: f64,
}

pub fn socket_region(mark: &EyeMark) -> SocketRegion {
    let b = eye_box(mark);
    SocketRegion {
        cx: b.x + b.w / 2.0,
        cy: b.y + b.h / 2.0,
        w: b.w,
        h: b.h,
        span: b.w.max(b.h) + 2.0 * SOCKET_PAD,
    }
}

pub fn socket_key(mark: &EyeMark) -> String {
    match mark {
        EyeMark::Pill {
            width,
            height,
            radius,
            ..
        } => format!("{width}|{height}|{radius}"),
        EyeMark::Arc { d, stroke_width } => format!("{stroke_width}|{d}"),
        EyeMark::Path { d } => d.clone(),
    }
}

/// Signed distance to the eye's seated contour, in units of 2 * SOCKET_PAD around 0.5 (inside < 0.5).
pub fn socket_tile(mark: &EyeMark) -> Vec<u8> {
    let size = SOCKET_TILE as usize;
    let region = socket_region(mark);
    let scale = size as f64 / region.span;
    let exposure = exposed_height(region.w, region.h);

    let mut pixmap = Pixmap::new(SOCKET_TILE, SOCKET_TILE).unwrap();
    // Transform: scale around center, then scale Y by exposure about (cx, cy)
    let t_base = Transform::from_row(
        scale as f32,
        0.0,
        0.0,
        scale as f32,
        (size as f64 / 2.0 - region.cx * scale) as f32,
        (size as f64 / 2.0 - region.cy * scale) as f32,
    );
    let t_exp = Transform::from_translate(region.cx as f32, region.cy as f32)
        .pre_scale(1.0, exposure as f32)
        .pre_translate(-region.cx as f32, -region.cy as f32);
    let transform = t_base.pre_concat(t_exp);

    paint_eye_on_pixmap(&mut pixmap, mark, Color::WHITE, transform);

    let rgba = pixmap.data();
    let mut coverage = vec![0u8; size * size];
    let cap = (region.w / region.h).min(1.0);
    for y in 0..size {
        let denom = (scale * region.h * exposure) / 2.0;
        let v = (((y as f64 + 0.5 - size as f64 / 2.0) / denom).abs()).min(0.9999);
        let cap_y = ((v - 1.0 + cap) / cap).max(0.0);
        let stadium = (1.0 - cap_y * cap_y).sqrt();
        let oval = (1.0 - v.powf(2.2)).powf(1.0 / 2.2);
        let taper = if region.h > region.w {
            (oval / stadium).min(1.0)
        } else {
            1.0
        };
        let cant = 0.04 * (1.0 - cap).max(0.0) * (y as f64 + 0.5 - size as f64 / 2.0);
        for x in 0..size {
            let source =
                (x as f64 + 0.5 - size as f64 / 2.0 - cant) / taper + size as f64 / 2.0 - 0.5;
            let i = source.floor() as isize;
            if i < 0 || (i as usize) + 1 >= size {
                continue;
            }
            let iu = i as usize;
            let offset = 4 * (y * size + iu) + 3;
            let a0 = rgba[offset] as f64;
            let a1 = rgba[offset + 4] as f64;
            coverage[y * size + x] = (a0 + (a1 - a0) * (source - i as f64) + 0.5).floor() as u8;
        }
    }

    let mut distance = vec![size as f32; size * size];
    for i in (size + 1)..(distance.len() - size - 1) {
        let a = coverage[i] as f32 / 255.0;
        let inside = a >= 0.5;
        if (a > 0.0 && a < 1.0)
            || (coverage[i - 1] >= 128) != inside
            || (coverage[i + 1] >= 128) != inside
            || (coverage[i - size] >= 128) != inside
            || (coverage[i + size] >= 128) != inside
        {
            distance[i] = (a - 0.5).abs();
        }
    }
    let sqrt2 = std::f32::consts::SQRT_2;
    for step in [1isize, -1isize] {
        for j in 1..(size - 1) {
            for k in 1..(size - 1) {
                let i = if step == 1 {
                    j * size + k
                } else {
                    (size - 1 - j) * size + (size - 1 - k)
                };
                let prev = (i as isize - (size as isize) * step) as usize;
                let adj = (i as isize - step) as usize;
                distance[i] = distance[i]
                    .min(distance[adj] + 1.0)
                    .min(distance[prev] + 1.0)
                    .min(distance[prev - 1] + sqrt2)
                    .min(distance[prev + 1] + sqrt2);
            }
        }
    }
    let mut tile = vec![0u8; size * size];
    for i in 0..tile.len() {
        let signed = (if coverage[i] >= 128 { -1.0 } else { 1.0 }) * distance[i] as f64 / scale;
        let norm = (0.5 + signed / (2.0 * SOCKET_PAD)).clamp(0.0, 1.0);
        tile[i] = (255.0 * norm + 0.5).floor() as u8;
    }
    tile
}
