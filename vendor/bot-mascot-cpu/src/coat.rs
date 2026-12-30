//! Matte and fluffy without a GPU. fluffy.wgsl, plus the fixed-function parts it
//! leans on (4x multisampled triangles with a depth buffer, mipmapped texture reads).

use crate::flat::{fiber_tile_rgba, paint_loops_on_pixmap};
use crate::fluffy::{
    DYE_RAMP_SIZE, FluffyMesh, MeshOptions, ROOT_PASSES, STEP, build_mesh, dye_ramp, fluffy_detail,
    roots_in,
};
use crate::shape::MaterialShape;
use crate::socket::{exposed_height, socket_key, socket_region, socket_tile};
use bot_mascot_core::color::parse_hex;
use bot_mascot_core::{
    AvatarDetail, AvatarFrame, DEFAULT_COLOR, DEFAULT_EYE_COLOR, PreparedAvatar, SurfacePaint,
};
use glam::{Mat3, Vec2, Vec3, Vec3Swizzles, vec2, vec3};
use std::collections::HashMap;
use std::sync::OnceLock;
use tiny_skia::{Pixmap, Transform};

const FAR: f32 = 3.8;
const NONE: u32 = u32::MAX;
const STRAND: u32 = 7;
/// Vulkan's standard places of the four samples in a pixel.
const SAMPLES: [[f32; 2]; 4] = [
    [0.375, 0.125],
    [0.875, 0.375],
    [0.125, 0.625],
    [0.625, 0.875],
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Quality {
    Still,
    Moving,
}

impl Quality {
    // Use half as many strands in motion, twice as wide.
    fn strand_width(self) -> usize {
        if self == Self::Moving { 2 } else { 1 }
    }
}

fn clamp01(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}
fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = clamp01((x - a) / (b - a));
    t * t * (3.0 - 2.0 * t)
}
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
fn rgb(hex: &str, fallback: &str) -> Vec3 {
    let c = parse_hex(hex)
        .or_else(|| parse_hex(fallback))
        .unwrap_or_default();
    Vec3::from(c.map(|v| (v / 255.0) as f32))
}

/// The two noise textures, one byte a texel, with their mip levels.
struct Pile {
    flat: Vec<Vec<u8>>,
    solid: Vec<Vec<u8>>,
}

fn pile() -> &'static Pile {
    static PILE: OnceLock<Pile> = OnceLock::new();
    PILE.get_or_init(|| {
        let mut flat = vec![
            fiber_tile_rgba()
                .chunks_exact(4)
                .map(|p| p[0])
                .collect::<Vec<u8>>(),
        ];
        for side in [64usize, 32, 16, 8, 4, 2, 1] {
            let last = flat.last().unwrap();
            let at = |x: usize, y: usize| last[y * 2 * side + x] as u32;
            flat.push(
                (0..side * side)
                    .map(|i| {
                        let (x, y) = (i % side * 2, i / side * 2);
                        ((at(x, y) + at(x + 1, y) + at(x, y + 1) + at(x + 1, y + 1) + 2) / 4) as u8
                    })
                    .collect(),
            );
        }
        let mut seed: u32 = 73021;
        let mut solid = vec![
            (0..64 * 64 * 64)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 24) as u8
                })
                .collect::<Vec<u8>>(),
        ];
        for side in [32usize, 16, 8, 4, 2, 1] {
            let last = solid.last().unwrap();
            solid.push(
                (0..side * side * side)
                    .map(|i| {
                        let (x, y, z) = (i % side * 2, i / side % side * 2, i / side / side * 2);
                        let sum: u32 = (0..8)
                            .map(|c| {
                                last[x
                                    + (c & 1)
                                    + 2 * side * (y + (c >> 1 & 1) + 2 * side * (z + (c >> 2)))]
                                    as u32
                            })
                            .sum();
                        ((sum + 4) / 8) as u8
                    })
                    .collect(),
            );
        }
        Pile { flat, solid }
    })
}

/// Both levels either side of `lod`, blended.
fn trilinear(lod: f32, last: usize, read: impl Fn(usize) -> f32) -> f32 {
    let lod = lod.clamp(0.0, last as f32);
    let (level, t) = (lod as usize, lod.fract());
    if t < 1.0 / 256.0 {
        read(level)
    } else {
        mix(read(level), read(level + 1), t)
    }
}

fn cell(v: f32, side: usize) -> (usize, usize, f32) {
    let v = v * side as f32 - 0.5;
    let low = v.floor();
    let i = low as i32;
    (
        (i & (side as i32 - 1)) as usize,
        ((i + 1) & (side as i32 - 1)) as usize,
        v - low,
    )
}

impl Pile {
    fn flat(&self, u: f32, v: f32, lod: f32) -> f32 {
        trilinear(lod, 7, |level| {
            let side = 128 >> level;
            let t = &self.flat[level];
            let ((x0, x1, fx), (y0, y1, fy)) = (cell(u, side), cell(v, side));
            let row = |y: usize| mix(t[y * side + x0] as f32, t[y * side + x1] as f32, fx);
            mix(row(y0), row(y1), fy) / 255.0
        })
    }

    fn solid(&self, p: Vec3, lod: f32) -> f32 {
        trilinear(lod, 6, |level| {
            let side = 64 >> level;
            let t = &self.solid[level];
            let ((x0, x1, fx), (y0, y1, fy), (z0, z1, fz)) =
                (cell(p.x, side), cell(p.y, side), cell(p.z, side));
            let row = |y: usize, z: usize| {
                let o = (z * side + y) * side;
                mix(t[o + x0] as f32, t[o + x1] as f32, fx)
            };
            let plane = |z: usize| mix(row(y0, z), row(y1, z), fy);
            mix(plane(z0), plane(z1), fz) / 255.0
        })
    }
}

/// An eye of this frame and the distance field around its outline.
struct Eye<'a> {
    middle: Vec2,
    span: f32,
    z: f32,
    size: Vec2,
    tile: &'a [u8],
}

impl Eye<'_> {
    fn field(&self, uv: Vec2) -> f32 {
        let at = (uv * 96.0 - 0.5).clamp(Vec2::ZERO, Vec2::splat(95.0));
        let (x, y) = ((at.x as usize).min(94), (at.y as usize).min(94));
        let (fx, fy) = (at.x - x as f32, at.y - y as f32);
        let row = |y: usize| {
            mix(
                self.tile[y * 96 + x] as f32,
                self.tile[y * 96 + x + 1] as f32,
                fx,
            )
        };
        mix(row(y), row(y + 1), fy) / 255.0
    }
}

/// Where a point is from the nearer eye. `d` is `FAR` away from both.
#[derive(Clone, Copy)]
struct Socket {
    d: f32,
    eye: usize,
    uv: Vec2,
    local: Vec3,
}

#[derive(Clone, Copy, Default)]
struct Vert {
    /// Pixels, and depth from 0 (near) to 1.
    at: Vec3,
    p: Vec3,
    n: Vec3,
    v: Vec3,
    pile: Vec3,
    lean: Vec3,
    root: Vec3,
    tip: f32,
    variation: f32,
    across: f32,
    pocket: f32,
}

macro_rules! blend {
    ($t:expr, $w:expr, $($f:ident),*) => { Vert { $($f: $t[0].$f * $w.x + $t[1].$f * $w.y + $t[2].$f * $w.z,)* ..Vert::default() } };
}

/// A colour map of the features and the mouth: premultiplied, front half then back half.
struct Paint {
    map: Vec<u8>,
    side: usize,
    mouth: [f32; 6],
}

impl Paint {
    /// Upstream paints 512 pixels a half and reads the mip level that fits; this paints that level.
    fn new(paint: &SurfacePaint, units: f64) -> Self {
        let level = (units * 5.12).log2().max(0.0).round() as u32;
        let side = 512u32 >> level;
        let mut map = Pixmap::new(2 * side, side).expect("a size above zero");
        for (layers, x) in [(&paint.layers, 0.0), (&paint.back, side as f32)] {
            let tf = Transform::from_scale(side as f32 / 100.0, side as f32 / 100.0)
                .post_translate(x, 0.0);
            for (fill, loops) in layers {
                paint_loops_on_pixmap(&mut map, loops, fill, tf);
            }
        }
        let mouth = paint.mouth.map_or([0.0; 6], |m| {
            [m.x, m.y, m.half, m.sag, m.open, m.r].map(|v| v as f32)
        });
        Self {
            map: map.take(),
            side: side as usize,
            mouth,
        }
    }

    fn read(&self, u: f32, v: f32) -> [f32; 4] {
        let (w, h) = (2 * self.side, self.side);
        let x = (u * w as f32 - 0.5).clamp(0.0, w as f32 - 1.001);
        let y = (v * h as f32 - 0.5).clamp(0.0, h as f32 - 1.001);
        let (ix, iy) = (x as usize, y as usize);
        let o = 4 * (iy * w + ix);
        std::array::from_fn(|k| {
            let row = |o: usize| {
                mix(
                    self.map[o + k] as f32,
                    self.map[o + 4 + k] as f32,
                    x.fract(),
                )
            };
            mix(row(o), row(o + 4 * w), y.fract()) / 255.0
        })
    }
}

/// Everything the shader calls its uniforms.
struct Scene<'a> {
    view: Mat3,
    view_t: Mat3,
    pivot: Vec3,
    radius: f32,
    extent: Vec3,
    color: Vec3,
    ink: Vec3,
    strand_width: f32,
    eyes: Vec<Eye<'a>>,
    paint: Option<&'a Paint>,
    dye: &'a [u8],
    fewer_reads: bool,
    matte: bool,
    quality: Quality,
    pile: &'static Pile,
    pixels: f32,
}

/// The part of the vertex shader that every corner of one hair shares.
struct Seat {
    n: Vec3,
    normal: Vec3,
    lean: Vec3,
    sock: Socket,
    seat: f32,
    p: Vec3,
    loft: f32,
}

/// A hair, with the part of its place and lie that no view changes.
struct Hair {
    position: Vec3,
    n: Vec3,
    normal: Vec3,
    wave: f32,
    stray: Vec3,
    lay: f32,
    long: f32,
}

/// How a hair lies in this frame's view.
struct Lie {
    s: Seat,
    comb: Vec3,
    bend: Vec3,
    base: Vec3,
    len: f32,
    width: f32,
}

impl Hair {
    fn new(root: &[f32; 8], pivot: Vec3, extent: Vec3) -> Self {
        let position = Vec3::from_slice(root);
        let n = Vec3::from_slice(&root[3..]).normalize();
        let up = if n.y.abs() < 0.93 { Vec3::Y } else { Vec3::X };
        let tangent = n.cross(up).normalize();
        let p = position;
        let flow = 2.3 * (0.24 * p.x + 0.13 * p.z + (0.22 * p.y).sin()).sin()
            + 1.3 * (0.32 * p.y - 0.15 * p.x).sin();
        let (sin, cos) = (flow + (root[6] - 0.5) * 2.6).sin_cos();
        Self {
            position,
            n,
            normal: lit_normal(position, n, pivot, extent),
            wave: wave(position),
            stray: 0.24 * (tangent * cos + n.cross(tangent) * sin),
            lay: root[6],
            long: root[7],
        }
    }
}

fn lit_normal(p: Vec3, n: Vec3, pivot: Vec3, extent: Vec3) -> Vec3 {
    (n + 0.78 * (p - pivot) / extent).normalize()
}

fn wave(p: Vec3) -> f32 {
    0.21 * p.dot(vec3(0.11, 0.045, 0.08)).sin() + 0.14 * (0.13 * p.y - 0.07 * p.z).sin()
}

impl Scene<'_> {
    fn socket(&self, p: Vec3, n: Vec3) -> Socket {
        let far = Socket {
            d: FAR,
            eye: 0,
            uv: Vec2::ZERO,
            local: Vec3::ZERO,
        };
        if n.z < 0.03 || p.z < -0.05 {
            return far;
        }
        for (i, eye) in self.eyes.iter().enumerate() {
            let delta = p.xy() - eye.middle;
            if p.z > eye.z || delta.abs().max_element() >= eye.span * 0.49 {
                continue;
            }
            let uv = delta / eye.span + 0.5;
            let d = (eye.field(uv) - 0.5) * 7.6;
            if d >= 3.77 {
                continue;
            }
            let l = 2.0 * delta / eye.size.max(Vec2::splat(0.01));
            let lz = smoothstep(0.35, 1.5, eye.size.y / eye.size.x.max(0.01));
            return Socket {
                d: d * mix(1.5, 1.0, lz),
                eye: i,
                uv,
                local: l.extend(lz),
            };
        }
        far
    }

    fn mouth_distance(&self, p: Vec3) -> f32 {
        let Some([x, y, half, sag, open, r]) = self.paint.map(|p| p.mouth) else {
            return FAR;
        };
        if half <= 0.0 || p.z <= 0.0 {
            return FAR;
        }
        let q = p.xy() - vec2(x, y);
        let t = (q.x / half).clamp(-1.0, 1.0);
        let upper = sag * (1.0 - t * t);
        let lower = upper + open * (1.0 - t * t * t * t);
        vec2(
            (q.x.abs() - half).max(0.0),
            (upper - q.y).max(q.y - lower).max(0.0),
        )
        .length()
            - r
    }

    fn surface_paint(&self, p: Vec3) -> (Vec3, f32) {
        let Some(paint) = self.paint else {
            return (Vec3::ZERO, 0.0);
        };
        let (u, v) = (p.x.clamp(1.0, 99.0) / 200.0, p.y / 100.0);
        let (front, back) = (paint.read(u, v), paint.read(u + 0.5, v));
        let t = smoothstep(0.0, 0.6, p.z);
        let [r, g, b, a] = std::array::from_fn(|k| mix(back[k], front[k], t));
        (vec3(r, g, b), a)
    }

    fn seat(&self, position: Vec3, n: Vec3, normal: Vec3, wave: f32) -> Seat {
        let sock = self.socket(position, n);
        let d = sock.d;
        let seat = (position.z.max(0.0) * 0.40).min(1.55);
        let mut p = position;
        if d < FAR {
            let dome = (1.0 - sock.local.xy().length_squared()).max(0.0).sqrt();
            let cap =
                mix(smoothstep(0.0, 1.3, -d), dome, sock.local.z) * smoothstep(-0.15, 0.38, -d);
            let floor = 1.0 - smoothstep(-0.15, 1.65, d);
            p.z += seat * (0.56 * cap - 0.98 * floor);
        }
        let (mut lean, mut loft) = (Vec3::ZERO, 0.0);
        if !self.matte {
            let (sin, cos) = (0.22 + 0.94 * (self.view * normal).x + wave).sin_cos();
            let sweep = self.view_t * vec3(sin, cos, 0.18);
            lean = sweep - n * n.dot(sweep);
            loft = mix(0.07, 1.0, smoothstep(0.75, 3.7, d))
                * mix(
                    0.10,
                    1.0,
                    smoothstep(-0.2, 3.4, self.mouth_distance(position)),
                );
        }
        Seat {
            n,
            normal,
            lean,
            sock,
            seat,
            p,
            loft,
        }
    }

    fn place(&self, p: Vec3) -> Vec3 {
        let q = self.view * (p - self.pivot) / self.radius;
        vec3(
            (0.5 + 0.5 * q.x) * self.pixels,
            (0.5 + 0.5 * q.y) * self.pixels,
            0.5 - 0.5 * q.z,
        )
    }

    /// `shell` is 0 for the body.
    fn mesh_vertex(&self, position: Vec3, normal: Vec3, shell: f32) -> Vert {
        let n = normal.normalize();
        let wave = if self.matte { 0.0 } else { wave(position) };
        let s = self.seat(
            position,
            n,
            lit_normal(position, n, self.pivot, self.extent),
            wave,
        );
        let d = s.sock.d;
        let mut p = s.p;
        if shell == 0.0 && d < FAR {
            p.z += s.seat * 0.15 * smoothstep(-0.10, 1.0, d) * (1.0 - smoothstep(1.0, 2.85, d));
        }
        let pile = p.z;
        p += (s.n * 1.10 + s.lean * 1.05) * shell * s.loft;
        Vert {
            at: self.place(p),
            p: vec3(p.x, p.y, position.z),
            n: self.view * s.normal,
            v: normal,
            pile: vec3(position.x, position.y, pile),
            lean: s.lean,
            root: position,
            variation: 0.5,
            pocket: (position - p).dot(s.n) / s.seat.max(0.01),
            ..Vert::default()
        }
    }

    fn lie(&self, h: &Hair) -> Lie {
        let s = self.seat(h.position, h.n, h.normal, h.wave);
        let (n, d) = (h.n, s.sock.d);
        let mut comb = s.lean + h.stray;
        if d < 3.5 {
            let radial = (s.sock.local.xy() * vec2(1.7, 1.0) + 0.001).normalize();
            let mut along = vec2(-radial.y, radial.x);
            if comb.xy().dot(along) < 0.0 {
                along = -along;
            }
            comb = comb
                .xy()
                .lerp(along, 0.88 * (1.0 - smoothstep(0.4, 3.5, d)))
                .extend(comb.z);
        }
        Lie {
            bend: n.cross(comb) * ((h.lay - 0.5) * 0.45),
            base: s.p + n * (0.52 * s.loft + 0.065),
            len: mix(1.6, 3.8, h.long) * s.loft,
            width: (0.073 + 0.11 * h.long) * self.strand_width,
            comb,
            s,
        }
    }

    /// The two corners a hair has at `tip`, 0 at its root and 1 at its end.
    fn corners(&self, h: &Hair, l: &Lie, tip: f32) -> [Vec3; 2] {
        let direction = h.n * (0.30 + 0.18 * tip) + l.comb * (0.93 - 0.12 * tip) + l.bend * tip;
        let screen = self.view * (direction + 0.06 * l.comb);
        let side = (vec2(-screen.y, screen.x) + vec2(0.0001, 0.0)).normalize();
        let half = self.view_t * (side * (l.width * (1.0 - 0.94 * tip))).extend(0.0);
        let q = l.base + direction * (l.len * tip);
        [q - half, q + half]
    }

    /// One of the hair's triangles, with all the shading asks for.
    fn hair_triangle(&self, h: &Hair, first: usize, pieces: usize) -> [Vert; 3] {
        let l = self.lie(h);
        let n = self.view * (h.normal + 0.19 * l.comb).normalize();
        std::array::from_fn(|c| {
            let i = first + c;
            let tip = (i / 2) as f32 / pieces as f32;
            let q = self.corners(h, &l, tip)[i % 2];
            Vert {
                at: self.place(q),
                p: vec3(q.x, q.y, h.position.z),
                n,
                v: h.n,
                pile: vec3(h.position.x, h.position.y, l.s.p.z) + l.comb * (0.7 * l.len * tip),
                lean: l.s.lean,
                root: h.position,
                tip,
                variation: h.lay,
                across: (i % 2) as f32 * 2.0 - 1.0,
                pocket: (h.position - q).dot(h.n) / l.s.seat.max(0.01),
            }
        })
    }

    fn height(&self, at: Vec3, lean: Vec3, lod: f32) -> f32 {
        let at = at / 15.0;
        let step = lean * 0.019;
        let read = |k: f32| self.pile.solid(at + k * step, lod);
        let locks = if self.quality == Quality::Moving {
            // One read of a level further down stands in for the row along the hair.
            16.0 * self.pile.solid(at, lod.max(1.0))
        } else if self.fewer_reads {
            4.0 * read(0.0) + 5.0 * (read(1.4) + read(-1.4)) + read(3.0) + read(-3.0)
        } else {
            4.0 * read(0.0)
                + 3.0 * (read(1.0) + read(-1.0))
                + 2.0 * (read(2.0) + read(-2.0))
                + read(3.0)
                + read(-3.0)
        };
        let tuft = self.pile.solid(at * 0.42, lod - 1.2515);
        clamp01(0.5 + 1.65 * (locks / 16.0 - 0.5) + 0.16 * (tuft - 0.5))
    }

    fn fibers(&self, p: Vec3, n: Vec3, lod: f32) -> f32 {
        let w = n.abs().powf(5.0);
        let w = w / w.element_sum().max(0.001);
        let q = p / 16.0;
        w.dot(vec3(
            self.pile.flat(q.z, q.y, lod),
            self.pile.flat(q.x, q.z, lod),
            self.pile.flat(q.x, q.y, lod),
        ))
    }

    fn dyed(color: Vec3, diffuse: f32, light: f32, fill: f32) -> Vec3 {
        let value = color.max_element();
        let dye = color / value.max(0.001);
        let scatter =
            (1.0 - dye) * (0.09 + 0.91 * (dye - dye.min_element())) * clamp01(1.85 * light);
        (dye + scatter) * clamp01(value * diffuse + (0.35 + 0.65 * value) * light) * fill
    }

    /// The fragment shader past its discards. `kind` is 0 for the body, `STRAND`, or a shell.
    fn shade(
        &self,
        tri: &[Vert; 3],
        w: Vec3,
        grid: &Slopes,
        kind: u32,
        shell: f32,
        quad: Vec2,
    ) -> Vec3 {
        let light = vec3(-0.52, -0.83, 0.62).normalize();
        let mut f = blend!(tri, w, p, n, v, root);
        let n = f.n.normalize();
        let vn = f.v.normalize();
        let sock = self.socket(f.p, vn);
        let d = sock.d;
        let (paint, painted) = self.surface_paint(f.root);
        let color = self.color.lerp(paint / painted.max(0.001), painted);
        let mut base = if self.matte {
            let wrap = clamp01((n.dot(light) + 0.8) / 1.8);
            let lit = color * (0.66 + 0.40 * wrap * wrap + 0.05 * (0.5 - 0.5 * n.y));
            (lit * lit).lerp(lit, 0.55 + 0.45 * wrap)
                * (1.0 - 0.22 * (1.0 - smoothstep(-0.1, 1.7, d)))
        } else {
            let rest = blend!(tri, w, pile, lean, tip, variation, across, pocket);
            f = Vert { p: f.p, ..rest };
            let diffuse = n.dot(light);
            let wrap = clamp01((diffuse + 0.65) / 1.65);
            let facing = clamp01(0.66 + 0.34 * diffuse);
            let mut level = 0.87 + 0.13 * wrap;
            let mut sheen = 0.014 * wrap * wrap;
            let mut rim = 1.0;
            let height = self.height(f.pile, f.lean, grid.lod(tri.map(|v| v.pile / 15.0 * 64.0)));
            let fill = 0.925 + 0.075 * smoothstep(0.22, 0.81, height);
            if kind == STRAND {
                let edge = f.across.abs().min(1.0);
                let glint = smoothstep(0.08, 0.82, f.tip) * (1.0 - 0.32 * edge * edge);
                level *= 0.935 + 0.11 * f.variation + 0.035 * clamp01(f.tip);
                sheen += (0.012 + 0.20 * glint) * (0.44 + 0.56 * f.variation) * facing;
            } else {
                level *= 0.895 + 0.16 * height + 0.035 * shell;
                sheen += (0.012 + 0.13 * smoothstep(0.41, 0.86, height) + 0.022 * shell) * facing;
                rim = 0.80 + 0.34 * shell;
            }
            let grazing = 1.0 - smoothstep(0.09, 0.83, n.z.abs());
            let backlit = smoothstep(-0.20, 0.79, n.xy().dot(vec2(0.66, -0.75)));
            let (mut upper, mut crease, mut relief, mut contact, mut lip_light) =
                (0.0, 0.0, 0.0, 0.0, 0.0);
            if d < 3.7 {
                let fibers = self.fibers(f.p, vn, grid.lod(tri.map(|v| v.p / 16.0 * 128.0)));
                let eye = &self.eyes[sock.eye];
                let slope = |o: Vec2| eye.field(sock.uv + o) - eye.field(sock.uv - o);
                let g = vec2(slope(vec2(1.0 / 96.0, 0.0)), slope(vec2(0.0, 1.0 / 96.0)));
                let out = g / g.length().max(0.001);
                upper = out.dot(vec2(0.96, -0.28).normalize());
                let buried = smoothstep(-0.12, 0.82, f.pocket);
                crease = (1.0 - smoothstep(-0.12, 1.65 + 1.30 * upper + 0.6 * (fibers - 0.5), d))
                    * mix(0.24, 1.0, buried);
                if kind == STRAND {
                    relief = ((f.tip - 0.46) * 0.16 + (fibers - 0.48) * 0.11)
                        * (1.0 - smoothstep(1.5, 3.65, d));
                }
                contact = (1.0 - smoothstep(-0.04, 0.38, d)) * mix(0.35, 1.0, buried);
                let lip = smoothstep(0.03, 0.49, d) * (1.0 - smoothstep(1.10, 3.65, d));
                let gathered = (0.22 - 0.52 * out.x + 1.14 * out.y).clamp(0.0, 1.22);
                lip_light = (0.14 + 0.22 * fibers) * gathered * lip * mix(0.40, 1.0, sock.local.z);
            }
            let hair_light = (sheen + 0.46 * grazing * backlit * rim) * (1.0 - crease) + lip_light;
            level = (level * (1.0 - 0.48 * crease * (0.76 + 0.18 * upper)) + relief)
                * (1.0 - (0.36 + 0.04 * upper) * contact);
            let backing = level * fill;
            let exposure = backing * backing * (0.72 + 0.39 * wrap) + 1.45 * hair_light * fill;
            let x = (exposure / 2.4 * DYE_RAMP_SIZE as f32 - 0.5)
                .clamp(0.0, DYE_RAMP_SIZE as f32 - 1.001);
            let o = 4 * x as usize;
            let ramp = |k: usize| {
                mix(
                    self.dye[o + k] as f32,
                    self.dye[o + 4 + k] as f32,
                    x.fract(),
                ) / 255.0
            };
            let mut base = vec3(ramp(0), ramp(1), ramp(2));
            if ramp(3) > 0.0 {
                base = base.lerp(Self::dyed(self.color, level, hair_light, fill), ramp(3));
            }
            if painted > 0.002 {
                base = base.lerp(
                    Self::dyed(paint / painted, level, hair_light, fill),
                    painted,
                );
            }
            base
        };
        if kind == 0 && d < 3.7 {
            // fwidth(d), from the neighbours in this pixel's block of two by two.
            let near = |dx: f32, dy: f32| {
                let w = w + grid.dx * dx + grid.dy * dy;
                let f = blend!(tri, w, p, v);
                self.socket(f.p, f.v.normalize()).d
            };
            let aa = ((near(quad.x, 0.0) - d).abs() + (near(0.0, quad.y) - d).abs()).max(0.15);
            let curve = sock.local.xy() * 0.94;
            let dome = curve
                .extend((1.0 - curve.length_squared()).max(0.02).sqrt())
                .normalize();
            let bead_n = (self.view * dome).normalize();
            let key = bead_n.xy() - vec2(0.59, -0.865);
            let key = vec2(key.x - 0.76 * key.y, key.y) / vec2(0.55, 0.70);
            let side = bead_n.xy() - vec2(0.61, -0.195);
            let side = vec2(side.x - 0.37 * side.y, side.y) / vec2(0.47, 1.01);
            let strip_light = 0.38 * (-key.length_squared()).exp();
            let side_light = 0.13 * (-side.length_squared()).exp();
            let bounce = 0.003 + 0.018 * (1.0 - clamp01(bead_n.z)).powf(1.6);
            let ink = self.ink.max_element();
            let bead = self.ink * ink.sqrt() * (0.40 + 0.24 * bead_n.z + 0.24 * ink)
                + color * bounce
                + (Vec3::ONE.lerp(color, 0.28) * strip_light
                    + Vec3::ONE.lerp(color, 0.72) * side_light)
                    * smoothstep(-0.12, 0.55, -d);
            base = bead.lerp(base, smoothstep(-aa * 0.5, aa * 0.5, d));
        }
        base.clamp(Vec3::ZERO, Vec3::ONE)
    }
}

/// A triangle's corner weights across the screen: linear, as the view has no perspective.
struct Slopes {
    from: Vec3,
    dx: Vec3,
    dy: Vec3,
}

impl Slopes {
    fn new(t: [Vec3; 3]) -> Option<(Self, f32)> {
        let (a, b, c) = (t[0], t[1], t[2]);
        let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        if area == 0.0 {
            return None;
        }
        Some((
            Self {
                from: a,
                dx: vec3(b.y - c.y, c.y - a.y, a.y - b.y) / area,
                dy: vec3(c.x - b.x, a.x - c.x, b.x - a.x) / area,
            },
            area,
        ))
    }
    /// From the first corner, where they are 1, 0, 0: from the screen's, rounding opens cracks.
    fn weights(&self, x: f32, y: f32) -> Vec3 {
        Vec3::X + self.dx * (x - self.from.x) + self.dy * (y - self.from.y)
    }
    /// The mip level for a texture place given in texels at each corner.
    fn lod(&self, t: [Vec3; 3]) -> f32 {
        let along = |d: Vec3| (t[0] * d.x + t[1] * d.y + t[2] * d.z).length_squared();
        0.5 * along(self.dx).max(along(self.dy)).max(1e-12).log2()
    }
}

/// Four samples a pixel: how near, and which triangle.
struct Target {
    side: usize,
    depth: Vec<[f32; 4]>,
    ids: Vec<[u32; 4]>,
}

impl Target {
    /// `keep` is the shader's discard, asked once a pixel and only where something would show.
    fn triangle(
        &mut self,
        t: [Vec3; 3],
        cull: bool,
        id: u32,
        keep: impl Fn(&Slopes, Vec3) -> bool,
    ) {
        let low = t[0].min(t[1]).min(t[2]);
        let high = t[0].max(t[1]).max(t[2]);
        let last = self.side as i32 - 1;
        let bounds = |low: f32, high: f32| {
            (
                (low as i32).max(0) as usize,
                (high as i32).clamp(0, last) as usize,
            )
        };
        let (x0, x1) = bounds(low.x, high.x);
        let (y0, y1) = bounds(low.y, high.y);
        let Some((s, area)) = Slopes::new(t) else {
            return;
        };
        if cull && area < 0.0 {
            return;
        }
        let z = vec3(t[0].z, t[1].z, t[2].z);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let corner = s.weights(x as f32, y as f32);
                let i = y * self.side + x;
                let mut near = [f32::INFINITY; 4];
                let mut any = false;
                for (k, [sx, sy]) in SAMPLES.into_iter().enumerate() {
                    let w = corner + s.dx * sx + s.dy * sy;
                    let depth = w.dot(z);
                    if w.min_element() >= -1e-4 && depth <= self.depth[i][k] {
                        near[k] = depth;
                        any = true;
                    }
                }
                if any && keep(&s, corner + (s.dx + s.dy) * 0.5) {
                    for k in 0..4 {
                        if near[k] < f32::INFINITY {
                            self.depth[i][k] = near[k];
                            self.ids[i][k] = id;
                        }
                    }
                }
            }
        }
    }
}

struct Coverage {
    surface: bot_mascot_core::FrameSurface,
    eye_z: Vec<f64>,
    ids: Vec<[u32; 4]>,
}

/// One bot's shape and coat, built once.
pub struct Look {
    mesh: FluffyMesh,
    visible: Option<Coverage>,
    hairs: Vec<Hair>,
    fine: bool,
    middle: [f64; 2],
    extent: Vec3,
    radius: f64,
    color: String,
    dye: Vec<u8>,
    paint: Option<(String, Paint)>,
    tiles: HashMap<String, Vec<u8>>,
    scale: f64,
    matte: bool,
    quality: Quality,
}

pub struct Coat {
    pub rgba: Vec<u8>,
    pub size: u32,
    pub cx: f64,
    pub cy: f64,
    pub radius: f64,
}

impl Look {
    pub fn new(avatar: &PreparedAvatar, matte: bool, pixels: u32, quality: Quality) -> Self {
        let scale = pixels as f64 / 100.0;
        let shape = MaterialShape::Volume(avatar.surface(AvatarDetail::Full).0);
        let detail = fluffy_detail(scale);
        let cell = detail.cell;
        // As upstream's `want_sockets`, which leaves only the coarsest mesh without them.
        let sockets = cell == STEP || detail.fine_sockets;
        let mut mesh = build_mesh(
            &shape,
            MeshOptions {
                cell,
                sockets,
                roots: !matte,
            },
        );
        let total = mesh.roots.len() / 8;
        mesh.roots
            .truncate(8 * (roots_in(total, detail.strand_passes) / quality.strand_width()));
        let b = shape.bounds();
        let (rx, ry, rz) = (
            (b.max_x - b.min_x) / 2.0,
            (b.max_y - b.min_y) / 2.0,
            shape.half_depth(),
        );
        let extent = vec3(rx as f32, ry as f32, rz as f32);
        let pivot = vec3((b.min_x + rx) as f32, (b.min_y + ry) as f32, 0.0);
        let hairs = std::mem::take(&mut mesh.roots)
            .as_chunks::<8>()
            .0
            .iter()
            .map(|r| Hair::new(r, pivot, extent))
            .collect();
        Self {
            hairs,
            fine: detail.fine_sockets,
            middle: [b.min_x + rx, b.min_y + ry],
            extent,
            radius: ((rx * rx + ry * ry + rz * rz).sqrt() + 4.0).ceil(),
            dye: Vec::new(),
            color: String::new(),
            paint: None,
            tiles: HashMap::new(),
            mesh,
            visible: None,
            scale,
            matte,
            quality,
        }
    }

    pub fn coat(
        &mut self,
        frame: &AvatarFrame,
        eye_z: &[f64],
        paint: Option<&SurfacePaint>,
    ) -> Coat {
        if self.color != frame.color {
            self.dye = dye_ramp(parse_hex(&frame.color).expect("hex body colour"));
            self.color.clone_from(&frame.color);
        }
        let detail = fluffy_detail(self.scale);
        let size = ((2.0 * self.radius * self.scale).ceil() as u32).clamp(32, 1024);
        for eye in frame.surface.eyes.iter().take(2) {
            let key = socket_key(&eye.mark);
            if !self.tiles.contains_key(&key) {
                // A blink passes through many shapes; keep a couple of them.
                if self.tiles.len() >= 4 {
                    self.tiles.clear();
                }
            }
        }
        for eye in frame.surface.eyes.iter().take(2) {
            self.tiles
                .entry(socket_key(&eye.mark))
                .or_insert_with(|| socket_tile(&eye.mark));
        }
        match paint {
            Some(p) if self.paint.as_ref().is_none_or(|(key, _)| *key != p.key) => {
                self.paint = Some((
                    p.key.clone(),
                    Paint::new(p, 2.0 * self.radius / size as f64),
                ));
            }
            Some(_) => {}
            None => self.paint = None,
        }
        let v = frame.surface.view;
        let f = |x: f64, y: f64, z: f64| vec3(x as f32, y as f32, z as f32);
        let view = Mat3::from_cols(
            f(v.c_y, v.s_y * v.s_p, -v.s_y * v.c_p),
            f(0.0, v.c_p, v.s_p),
            f(v.s_y, -v.c_y * v.s_p, v.facing),
        );
        let scene = Scene {
            view,
            view_t: view.transpose(),
            pivot: f(self.middle[0], self.middle[1], 0.0),
            radius: self.radius as f32,
            extent: self.extent,
            color: rgb(&self.color, DEFAULT_COLOR),
            ink: rgb(&frame.ink, DEFAULT_EYE_COLOR),
            strand_width: ROOT_PASSES as f32 / detail.strand_passes as f32
                * self.quality.strand_width() as f32,
            eyes: frame
                .surface
                .eyes
                .iter()
                .take(2)
                .enumerate()
                .map(|(i, eye)| {
                    let r = socket_region(&eye.mark);
                    Eye {
                        middle: vec2((r.cx + eye.dx) as f32, (r.cy + eye.dy) as f32),
                        span: r.span as f32,
                        z: (eye_z.get(i).copied().unwrap_or(0.0) + 0.8) as f32,
                        size: vec2(r.w as f32, (r.h * exposed_height(r.w, r.h)) as f32),
                        tile: &self.tiles[&socket_key(&eye.mark)],
                    }
                })
                .collect(),
            paint: self.paint.as_ref().map(|(_, p)| p),
            dye: &self.dye,
            fewer_reads: detail.fewer_reads,
            matte: self.matte,
            quality: self.quality,
            pile: pile(),
            pixels: size as f32,
        };
        let side = size as usize;
        // Still colours do not affect coverage. Keep only the four winning ids per pixel.
        if self
            .visible
            .as_ref()
            .is_some_and(|coverage| coverage.surface != frame.surface || coverage.eye_z != eye_z)
        {
            self.visible = None;
        }
        let mut target = self.visible.is_none().then(|| Target {
            side,
            depth: vec![[1.0; 4]; side * side],
            ids: vec![[NONE; 4]; side * side],
        });

        // Where each triangle is nearest. An id is the pass, then the triangle's place in it.
        let mesh = &self.mesh;
        let layers = if self.matte || self.quality == Quality::Moving {
            0
        } else {
            detail.drawn_shells
        };
        let shell_of = |layer: u32| layer as f32 / detail.shells as f32;
        let mut passes: Vec<(Vec<Vert>, &[u32])> = Vec::new();
        for layer in 0..=layers as u32 {
            let range = if layer == 0 && self.fine {
                mesh.fine
            } else {
                mesh.coarse
            };
            let list = &mesh.indices[range.start as usize..(range.start + range.count) as usize];
            let used = if range == mesh.fine {
                mesh.vertices.len() / 6
            } else {
                list.iter().max().map_or(0, |i| *i as usize + 1)
            };
            let verts: Vec<Vert> = mesh.vertices.as_chunks::<6>().0[..used]
                .iter()
                .map(|v| {
                    scene.mesh_vertex(
                        Vec3::from_slice(v),
                        Vec3::from_slice(&v[3..]),
                        shell_of(layer),
                    )
                })
                .collect();
            if let Some(target) = &mut target {
                for (i, t) in list.as_chunks::<3>().0.iter().enumerate() {
                    let t = t.map(|i| &verts[i as usize]);
                    target.triangle(t.map(|v| v.at), true, layer << 28 | i as u32, |s, w| {
                        if layer == 0 {
                            return true;
                        }
                        let f = blend!(t, w, p, v, pile, lean);
                        scene.socket(f.p, f.v.normalize()).d >= 0.1
                            && scene.height(f.pile, f.lean, s.lod(t.map(|v| v.pile / 15.0 * 64.0)))
                                >= 0.21 + 0.59 * shell_of(layer)
                    });
                }
            }
            passes.push((verts, list));
        }
        let pieces = if self.quality == Quality::Moving {
            2
        } else {
            3
        };
        if let Some(target) = &mut target {
            for (i, root) in self.hairs.iter().enumerate() {
                if self.quality == Quality::Moving && view.row(2).dot(root.n) < -0.5 {
                    continue;
                }
                let l = scene.lie(root);
                let mut q = [Vec3::ZERO; 8];
                for i in 0..=pieces {
                    [q[2 * i], q[2 * i + 1]] = scene.corners(root, &l, i as f32 / pieces as f32);
                }
                let at = q.map(|q| scene.place(q));
                for k in 0..2 * pieces {
                    target.triangle(
                        [at[k], at[k + 1], at[k + 2]],
                        false,
                        STRAND << 28 | (i * 6 + k) as u32,
                        |_, w| {
                            let p = q[k] * w.x + q[k + 1] * w.y + q[k + 2] * w.z;
                            scene.socket(vec3(p.x, p.y, root.position.z), root.n).d
                                >= 0.10 - 0.08 * root.lay
                        },
                    );
                }
            }
        }
        let ids = self
            .visible
            .as_ref()
            .map(|coverage| &coverage.ids)
            .or_else(|| target.as_ref().map(|t| &t.ids))
            .expect("rasterized coat");
        // Then colour only what shows, once for each triangle in a pixel.
        let mut rgba = vec![0u8; side * side * 4];
        for (i, out) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let ids = ids[i];
            let (mut sum, mut seen) = (Vec3::ZERO, 0.0);
            for k in 0..4 {
                let id = ids[k];
                if id == NONE || ids[..k].contains(&id) {
                    continue;
                }
                let count = ids.iter().filter(|other| **other == id).count() as f32;
                let (kind, at) = (id >> 28, (id & 0x0fff_ffff) as usize);
                let tri = if kind == STRAND {
                    scene.hair_triangle(&self.hairs[at / 6], at % 6, pieces)
                } else {
                    let (verts, list) = &passes[kind as usize];
                    std::array::from_fn(|c| verts[list[3 * at + c] as usize])
                };
                let Some((s, _)) = Slopes::new(tri.map(|v| v.at)) else {
                    continue;
                };
                let (x, y) = (i % side, i / side);
                let quad = vec2(1.0 - 2.0 * (x & 1) as f32, 1.0 - 2.0 * (y & 1) as f32);
                let w = s.weights(x as f32 + 0.5, y as f32 + 0.5);
                sum += count
                    * scene.shade(
                        &tri,
                        w,
                        &s,
                        kind,
                        shell_of(if kind == STRAND { 0 } else { kind }),
                        quad,
                    );
                seen += count;
            }
            let c = (sum * 63.75 + 0.5).to_array().map(|v| v as u8);
            *out = [c[0], c[1], c[2], (seen * 63.75 + 0.5) as u8];
        }
        if self.quality == Quality::Still
            && let Some(target) = target
        {
            self.visible = Some(Coverage {
                surface: frame.surface.clone(),
                eye_z: eye_z.to_vec(),
                ids: target.ids,
            });
        }
        Coat {
            rgba,
            size,
            cx: self.middle[0],
            cy: self.middle[1],
            radius: self.radius,
        }
    }
}
