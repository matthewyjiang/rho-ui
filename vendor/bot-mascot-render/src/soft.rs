//! CPU-baked `soft` material: per-pixel subsurface look over the body silhouette
//! (port of open-bot-avatar#32 `softsprite.ts`). Pure CPU, no GPU deps.
//!
//! One sprite per (outline, colour, material): a signed-distance field plus per-direction
//! thickness, then a 16-tap key-light integral. Frames only blit the result.

use bot_mascot_core::Box2D;
use bot_mascot_core::color::{Rgb, parse_hex};
use bot_mascot_core::path::{
    Point, flatten_path, inside_row, parse_path, place_path, serialize_path,
};
use bot_mascot_core::volume::inside_distance;

/// Sprite edge in pixels; maps the `0 0 100 100` viewBox.
pub const SPRITE_SIZE: usize = 200;
const TAPS: usize = 16;

/// Tuning for the soft material (same defaults as open-bot-avatar).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SoftMaterial {
    /// Absorption strength. Higher = deeper, richer shadows.
    pub density: f64,
    /// Share of ambient light, 0..1.
    pub ambient: f64,
    /// Optical travel across the full depth.
    pub spread: f64,
    /// Key-light cone width in degrees.
    pub softness: f64,
    /// Night-floor lift 0..1.
    pub lift: f64,
    /// Floor colour for `lift` (sRGB 0..255).
    pub lift_color: Rgb,
}

impl Default for SoftMaterial {
    fn default() -> Self {
        Self {
            density: 2.2,
            ambient: 0.5,
            spread: 2.4,
            softness: 14.0,
            lift: 0.0,
            lift_color: [91.0, 105.0, 141.0],
        }
    }
}

/// Straight-alpha RGBA, row-major from the top.
#[derive(Debug, Clone, PartialEq)]
pub struct SoftSprite {
    pub size: usize,
    pub data: Vec<u8>,
}

fn mod289(x: f64) -> f64 {
    x - (x / 289.0).floor() * 289.0
}
fn permute(x: f64) -> f64 {
    mod289((x * 34.0 + 1.0) * x)
}
fn fract(x: f64) -> f64 {
    x - x.floor()
}

fn snoise(vx: f64, vy: f64) -> f64 {
    const C0: f64 = 0.211324865405187;
    const C1: f64 = 0.366025403784439;
    const C2: f64 = -0.577350269189626;
    const C3: f64 = 0.024390243902439;
    let s = (vx + vy) * C1;
    let mut i0 = (vx + s).floor();
    let mut i1 = (vy + s).floor();
    let t = (i0 + i1) * C0;
    let x0x = vx - i0 + t;
    let x0y = vy - i1 + t;
    let (i1x, i1y) = if x0x > x0y { (1.0, 0.0) } else { (0.0, 1.0) };
    let x1x = x0x - i1x + C0;
    let x1y = x0y - i1y + C0;
    let x2x = x0x + C2;
    let x2y = x0y + C2;
    i0 = mod289(i0);
    i1 = mod289(i1);
    let p0 = permute(permute(i1) + i0);
    let p1 = permute(permute(i1 + i1y) + i0 + i1x);
    let p2 = permute(permute(i1 + 1.0) + i0 + 1.0);
    let m = |x: f64, y: f64| {
        let v = (0.5 - (x * x + y * y)).max(0.0);
        v * v * v * v
    };
    let (mut m0, mut m1, mut m2) = (m(x0x, x0y), m(x1x, x1y), m(x2x, x2y));
    let x0 = 2.0 * fract(p0 * C3) - 1.0;
    let x1 = 2.0 * fract(p1 * C3) - 1.0;
    let x2 = 2.0 * fract(p2 * C3) - 1.0;
    let (h0, h1, h2) = (x0.abs() - 0.5, x1.abs() - 0.5, x2.abs() - 0.5);
    let (a00, a01, a02) = (
        x0 - (x0 + 0.5).floor(),
        x1 - (x1 + 0.5).floor(),
        x2 - (x2 + 0.5).floor(),
    );
    m0 *= 1.79284291400159 - 0.85373472095314 * (a00 * a00 + h0 * h0);
    m1 *= 1.79284291400159 - 0.85373472095314 * (a01 * a01 + h1 * h1);
    m2 *= 1.79284291400159 - 0.85373472095314 * (a02 * a02 + h2 * h2);
    let g0 = a00 * x0x + h0 * x0y;
    let g1 = a01 * x1x + h1 * x1y;
    let g2 = a02 * x2x + h2 * x2y;
    130.0 * (m0 * g0 + m1 * g1 + m2 * g2)
}

fn fbm(mut px: f64, mut py: f64) -> f64 {
    let (mut sum, mut amp, mut norm) = (0.0, 0.5, 0.0);
    for _ in 0..5 {
        sum += amp * snoise(px, py);
        norm += amp;
        px = px * 2.0 + 19.0;
        py = py * 2.0 + 19.0;
        amp *= 0.5;
    }
    sum / norm
}

struct Field {
    size: usize,
    dist: Vec<f32>,
    thick: Vec<Vec<f32>>,
    dirs: Vec<[f64; 2]>,
}

fn sample(dist: &[f32], n: usize, x: f64, y: f64) -> f64 {
    if x < 0.0 || y < 0.0 || x >= n as f64 || y >= n as f64 {
        return 0.0;
    }
    let (x0, y0) = (x.floor() as usize, y.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(n - 1), (y0 + 1).min(n - 1));
    let (fx, fy) = (x - x0 as f64, y - y0 as f64);
    let g = |xx: usize, yy: usize| dist[yy * n + xx] as f64;
    let (a, b, c, e) = (g(x0, y0), g(x1, y0), g(x0, y1), g(x1, y1));
    (a + (b - a) * fx) * (1.0 - fy) + (c + (e - c) * fx) * fy
}

/// Felzenszwalb-Huttenlocher 1D squared distance transform in place.
fn edt1d(line: &mut [f64], v: &mut [usize], z: &mut [f64]) {
    const INF: f64 = 1e12;
    let n = line.len();
    let f: Vec<f64> = line.to_vec();
    let mut k = 0usize;
    v[0] = 0;
    z[0] = -INF;
    z[1] = INF;
    for q in 1..n {
        let inter = |q: usize, p: usize| {
            ((f[q] + (q * q) as f64) - (f[p] + (p * p) as f64)) / (2.0 * q as f64 - 2.0 * p as f64)
        };
        let mut s = inter(q, v[k]);
        while s <= z[k] {
            k -= 1;
            s = inter(q, v[k]);
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = INF;
    }
    k = 0;
    for (q, out) in line.iter_mut().enumerate() {
        while z[k + 1] < q as f64 {
            k += 1;
        }
        let dq = q as f64 - v[k] as f64;
        *out = dq * dq + f[v[k]];
    }
}

fn build_field(polys: &[Vec<Point>], size: usize) -> Field {
    const INF: f64 = 1e12;
    let scale = size as f64 / 100.0;
    let xs: Vec<f64> = (0..size).map(|i| (i as f64 + 0.5) / scale).collect();
    let mut row = vec![0u8; size];
    let mut f = vec![0.0f64; size * size];
    for y in 0..size {
        inside_row(polys, (y as f64 + 0.5) / scale, &xs, &mut row);
        for x in 0..size {
            f[y * size + x] = if row[x] != 0 { INF } else { 0.0 };
        }
    }
    let mut v = vec![0usize; size];
    let mut z = vec![0.0f64; size + 1];
    let mut line = vec![0.0f64; size];
    for x in 0..size {
        for y in 0..size {
            line[y] = f[y * size + x];
        }
        edt1d(&mut line, &mut v, &mut z);
        for y in 0..size {
            f[y * size + x] = line[y];
        }
    }
    let mut dist = vec![0.0f32; size * size];
    for y in 0..size {
        line.copy_from_slice(&f[y * size..(y + 1) * size]);
        edt1d(&mut line, &mut v, &mut z);
        for x in 0..size {
            dist[y * size + x] = line[x].sqrt() as f32;
        }
    }
    // Refine the stair-stepped near-edge band analytically.
    for y in 0..size {
        for x in 0..size {
            let i = y * size + x;
            if dist[i] > 0.0 && dist[i] < 2.5 {
                dist[i] =
                    (inside_distance(polys, (x as f64 + 0.5) / scale, (y as f64 + 0.5) / scale)
                        * scale) as f32;
            }
        }
    }
    let dirs: Vec<[f64; 2]> = (0..TAPS)
        .map(|i| {
            let t = ((i as f64 + 0.5) / TAPS as f64) * std::f64::consts::TAU;
            [t.cos(), t.sin()]
        })
        .collect();
    let thick = dirs
        .iter()
        .map(|&[dx, dy]| {
            let mut out = vec![0.0f32; size * size];
            for y in 0..size {
                for x in 0..size {
                    let i = y * size + x;
                    if dist[i] <= 0.0 {
                        continue;
                    }
                    let mut t = 0.0f64;
                    loop {
                        let (px, py) = (x as f64 + dx * t, y as f64 + dy * t);
                        if px < 0.0 || py < 0.0 || px >= size as f64 || py >= size as f64 {
                            break;
                        }
                        let r = sample(&dist, size, px, py);
                        if r <= 0.0 {
                            break;
                        }
                        t += r.max(1.0);
                    }
                    out[i] = t as f32;
                }
            }
            out
        })
        .collect();
    Field {
        size,
        dist,
        thick,
        dirs,
    }
}

fn to_linear(v: f64) -> f64 {
    (v / 255.0).powf(2.2)
}
fn to_gamma(v: f64) -> f64 {
    v.clamp(0.0, 1.0).powf(1.0 / 2.2)
}
fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The soft-shape look of one body colour (`#rgb`/`#rrggbb`) over one outline path `d`.
/// `light_angle` follows the source shader (270 = key from the top in screen space).
/// Returns `None` for an unparsable colour or path.
pub fn soft_sprite(
    d: &str,
    color: &str,
    material: &SoftMaterial,
    size: usize,
    light_angle: f64,
) -> Option<SoftSprite> {
    if size == 0 {
        return None;
    }
    let rgb = parse_hex(color)?;
    let polys = flatten_path(&parse_path(d, false).ok()?);
    let field = build_field(&polys, size);
    Some(shade(&field, rgb, material, light_angle))
}

/// A state mark placed in the sprite's viewBox, and the area the whole sprite then covers in the
/// mark's units. Round marks get one stroke width, so a dot and the bar above it shade alike.
pub fn soft_mark(d: &str, b: Box2D, round: bool) -> Option<(String, Box2D)> {
    const STROKE: f64 = 36.0;
    const FIT: f64 = 88.0;
    let fit = FIT / b.w.max(b.h);
    let k = if round { fit.min(STROKE / b.w) } else { fit };
    if !(k > 0.0 && k.is_finite()) {
        return None;
    }
    let (cx, cy) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
    let placed = place_path(&parse_path(d, false).ok()?, [cx, cy], k, [50.0, 50.0]);
    let side = 100.0 / k;
    Some((
        serialize_path(&placed),
        Box2D {
            x: cx - side / 2.0,
            y: cy - side / 2.0,
            w: side,
            h: side,
        },
    ))
}

fn shade(field: &Field, color: Rgb, m: &SoftMaterial, light_angle: f64) -> SoftSprite {
    let n = field.size;
    let lin = color.map(to_linear);
    let absorb = lin.map(|v| m.density.max(0.0) * (1.0 - v));
    let scatter = m.spread.max(0.02) * 0.12;
    let ambient = m.ambient.clamp(0.0, 1.0);
    let lift = m.lift.clamp(0.0, 1.0);
    let floor = m.lift_color.map(|v| v / 255.0);
    let softness = m.softness.clamp(1.0, 45.0);
    let k = (0.5f64.ln() / (softness.to_radians().cos().max(1e-4)).ln()).clamp(1.0, 400.0);
    let a = light_angle.to_radians();
    let lc = [a.cos(), a.sin()];
    let weights: Vec<f64> = field
        .dirs
        .iter()
        .map(|d| (d[0] * lc[0] + d[1] * lc[1]).max(0.0).powf(k))
        .collect();
    let key_w = weights.iter().sum::<f64>().max(1e-4);
    let mut data = vec![0u8; n * n * 4];
    let penetration0 = (scatter * n as f64).max(1.0);
    for y in 0..n {
        for x in 0..n {
            let i = y * n + x;
            let depth = field.dist[i] as f64;
            if depth <= 0.0 {
                continue;
            }
            let clouds = fbm(
                (x as f64 / n as f64 - 0.5) * 2.0,
                (y as f64 / n as f64 - 0.5) * 2.0,
            );
            let penetration = penetration0 * (1.0 + 0.15 * clouds).clamp(0.2, 3.0);
            let (mut key, mut amb) = ([0.0f64; 3], [0.0f64; 3]);
            for (thick, w) in field.thick.iter().zip(&weights) {
                let travel = thick[i] as f64 / penetration;
                for ch in 0..3 {
                    let tr = (-absorb[ch] * travel).exp();
                    amb[ch] += tr;
                    key[ch] += tr * w;
                }
            }
            let o = i * 4;
            for ch in 0..3 {
                let mut g = to_gamma(lin[ch] * (key[ch] / key_w + ambient * amb[ch] / TAPS as f64));
                g = 1.0 - (1.0 - g) * (1.0 - floor[ch] * lift);
                data[o + ch] = (g.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
            data[o + 3] = (smoothstep(0.0, 1.5, depth) * 255.0).round() as u8;
        }
    }
    SoftSprite { size: n, data }
}

impl SoftSprite {
    /// Premultiplied RGBA8, as tiny-skia pixmaps expect.
    pub fn premultiplied(&self) -> Vec<u8> {
        let mut out = self.data.clone();
        for px in out.as_chunks_mut::<4>().0 {
            let a = px[3] as u16;
            for c in &mut px[..3] {
                *c = ((*c as u16 * a + 127) / 255) as u8;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DISC: &str = "M50 10 A40 40 0 1 1 49.99 10 Z";

    #[test]
    fn sprite_is_deterministic_and_covers_the_body() {
        let a = soft_sprite(DISC, "#ff6a1a", &SoftMaterial::default(), 64, 270.0).unwrap();
        let b = soft_sprite(DISC, "#ff6a1a", &SoftMaterial::default(), 64, 270.0).unwrap();
        assert_eq!(a, b);
        let c = |x: usize, y: usize| &a.data[(y * 64 + x) * 4..][..4];
        assert_eq!(c(0, 0)[3], 0, "outside the body stays transparent");
        assert_eq!(c(32, 32)[3], 255, "centre is opaque");
    }

    #[test]
    fn deeper_core_is_not_lighter_than_the_lit_rim() {
        let s = soft_sprite(DISC, "#3b82f6", &SoftMaterial::default(), 64, 270.0).unwrap();
        let lum = |x: usize, y: usize| {
            let p = &s.data[(y * 64 + x) * 4..][..4];
            p[0] as u32 + p[1] as u32 + p[2] as u32
        };
        assert!(
            lum(32, 12) >= lum(32, 32),
            "top rim (key light) is at least as bright as the core"
        );
    }

    #[test]
    fn invalid_colour_or_path_yields_none() {
        assert!(soft_sprite(DISC, "red", &SoftMaterial::default(), 32, 270.0).is_none());
        assert!(soft_sprite("not a path", "#fff", &SoftMaterial::default(), 32, 270.0).is_none());
        assert!(soft_sprite(DISC, "#fff", &SoftMaterial::default(), 0, 270.0).is_none());
    }
}
