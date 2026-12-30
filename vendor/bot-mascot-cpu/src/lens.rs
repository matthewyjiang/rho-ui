//! Glass and metal without a GPU: upstream's own shaders, translated to Rust, and by hand only
//! what a GPU does around them (filtered reads, one call a pixel, the paste into the picture).

use crate::glass::{GRID_HI, GRID_LO, GlassStyle, bake_volume_3d_with};
use crate::paint::{PAINT_SIZE, paint_lod, paint_map};
use crate::shape::MaterialShape;
use crate::socket::{SOCKET_TILE, exposed_height, socket_key, socket_region, socket_tile};
use bot_mascot_core::color::parse_hex;
use bot_mascot_core::{AvatarFrame, PreparedAvatar, RenderOptions};
use naga_rust_rt::{Scalar, Vec2, Vec3, Vec4};
use std::sync::Arc;

/// `smoothstep`, called on its first argument as the translator writes it.
trait Edges {
    fn edges(self, high: Self, x: Self) -> Self;
}
impl Edges for Scalar<f32> {
    #[inline]
    fn edges(self, high: Self, x: Self) -> Self {
        let t = ((x.0 - self.0) / (high.0 - self.0)).max(0.0).min(1.0);
        Scalar(t * t * (3.0 - 2.0 * t))
    }
}
/// `refract`, which the runtime does not have yet.
trait Refract {
    fn refract(self, n: Self, eta: Scalar<f32>) -> Self;
}
impl Refract for Vec3<f32> {
    #[inline]
    fn refract(self, n: Self, eta: Scalar<f32>) -> Self {
        let cos = n.dot(self).0;
        let k = 1.0 - eta.0 * eta.0 * (1.0 - cos * cos);
        if k < 0.0 {
            return Vec3::new(0.0, 0.0, 0.0);
        }
        self * eta - n * Scalar(eta.0 * cos + k.sqrt())
    }
}

/// `select` of whole values by one condition, which the runtime has for scalars only.
trait Pick: Sized {
    #[inline(always)]
    fn pick(self, other: Self, yes: Scalar<bool>) -> Self {
        if yes.0 { other } else { self }
    }
}
impl<T> Pick for T {}
trait Roots {
    fn sqrt(self) -> Self;
}
impl Roots for Scalar<f32> {
    #[inline(always)]
    fn sqrt(self) -> Self {
        Scalar(self.0.sqrt())
    }
}
trait Logs {
    fn log(self) -> Self;
}
impl Logs for Vec3<f32> {
    fn log(self) -> Self {
        Vec3::new(self.x.ln(), self.y.ln(), self.z.ln())
    }
}
/// `fract`, which the runtime takes from Rust, whose own is negative below zero.
trait Part {
    fn part(self) -> Self;
}
impl Part for Scalar<f32> {
    #[inline(always)]
    fn part(self) -> Self {
        Scalar(self.0 - self.0.floor())
    }
}
impl Part for Vec2<f32> {
    #[inline(always)]
    fn part(self) -> Self {
        self - self.floor()
    }
}
impl Part for Vec3<f32> {
    #[inline(always)]
    fn part(self) -> Self {
        self - self.floor()
    }
}
/// The swizzles that the runtime lacks.
trait Swizzle3 {
    fn xz(self) -> Vec2<f32>;
}
impl Swizzle3 for Vec3<f32> {
    #[inline(always)]
    fn xz(self) -> Vec2<f32> {
        Vec2::new(self.x, self.z)
    }
}
trait Swizzle4 {
    fn zw(self) -> Vec2<f32>;
}
impl Swizzle4 for Vec4<f32> {
    #[inline(always)]
    fn zw(self) -> Vec2<f32> {
        Vec2::new(self.z, self.w)
    }
}

/// What the shader reads through its sampler. Shared, so that a frame copies no texels.
#[derive(Clone)]
pub struct Maps {
    volume: Arc<Vec<f32>>,
    nxy: usize,
    box_min: [f32; 3],
    box_span: [f32; 3],
    /// Grid steps in a unit, and the last cell, along each axis.
    steps: [f32; 3],
    last: [usize; 3],
    two_sided: bool,
    eyes: Arc<Vec<u8>>,
    /// Each mip level of the paint map, with its width and height.
    paint: Arc<Vec<(Vec<u8>, usize, usize)>>,
}

#[inline(always)]
fn spot(at: f32, n: usize) -> (usize, usize, f32) {
    let at = (at * n as f32 - 0.5).clamp(0.0, (n - 1) as f32);
    let i = at as usize;
    let t = at - i as f32;
    (i, (i + 1).min(n - 1), t)
}

impl Maps {
    /// The shader's `map_sdf`, which nearly all of the time goes to: the same field, but in
    /// grid steps from the start rather than by way of texture coordinates.
    #[inline]
    fn distance(&self, p: Vec3<f32>) -> f32 {
        let z = if self.two_sided { p.z } else { p.z.abs() };
        let at = [
            p.x - self.box_min[0],
            p.y - self.box_min[1],
            z - self.box_min[2],
        ];
        let mut out = 0.0;
        let mut cell = [0usize; 3];
        let mut t = [0.0f32; 3];
        for i in 0..3 {
            let inside = at[i].max(0.0).min(self.box_span[i]);
            out += (at[i] - inside) * (at[i] - inside);
            let g = inside * self.steps[i];
            cell[i] = (g as i32 as usize).min(self.last[i]);
            t[i] = g - cell[i] as f32;
        }
        let (n, plane) = (self.nxy, self.nxy * self.nxy);
        let near = &self.volume[cell[2] * plane + cell[1] * n + cell[0]..][..plane + n + 2];
        let row = |i: usize| near[i] + (near[i + 1] - near[i]) * t[0];
        let layer = |i: usize| {
            let (a, b) = (row(i), row(i + n));
            a + (b - a) * t[1]
        };
        let (a, b) = (layer(0), layer(plane));
        let d = -(a + (b - a) * t[2]);
        if out > 1e-8 {
            d.max(0.0) + out.sqrt()
        } else {
            d
        }
    }

    fn eye(&self, p: Vec2<f32>) -> f32 {
        flat_read(
            &self.eyes,
            2 * SOCKET_TILE as usize,
            SOCKET_TILE as usize,
            1,
            p,
        )[0]
    }

    fn paint(&self, p: Vec2<f32>, lod: f32) -> Vec4<f32> {
        // The sampler takes the nearest level.
        let at = (lod + 0.5) as usize;
        let Some((data, w, h)) = self.paint.get(at.min(self.paint.len().saturating_sub(1))) else {
            return Vec4::new(0.0, 0.0, 0.0, 0.0);
        };
        let [r, g, b, a] = flat_read(data, *w, *h, 4, p);
        Vec4::new(r, g, b, a)
    }
}

fn flat_read(data: &[u8], w: usize, h: usize, parts: usize, p: Vec2<f32>) -> [f32; 4] {
    let ((x0, x1, tx), (y0, y1, ty)) = (spot(p.x, w), spot(p.y, h));
    std::array::from_fn(|c| {
        let c = c.min(parts - 1);
        let at = |x: usize, y: usize| data[(y * w + x) * parts + c] as f32 / 255.0;
        let (a, b) = (
            at(x0, y0) + (at(x1, y0) - at(x0, y0)) * tx,
            at(x0, y1) + (at(x1, y1) - at(x0, y1)) * tx,
        );
        a + (b - a) * ty
    })
}

// For a fixed camera, size and volume the edge test selects the same rays in
// the same order. One depth and normal for each ray, including misses.
struct Hits {
    next: usize,
    rays: Vec<Vec4<f32>>,
}

macro_rules! shader {
    ($name:ident, $file:literal) => {
        #[allow(unused_labels,unused_imports,dead_code,unused_variables,unused_mut,unused_parens,non_snake_case,reason="generated WGSL")]
        #[rustfmt::skip]
        mod $name {
            use super::{Edges as _, Logs as _, Part as _, Roots as _, Pick as _, Refract as _, Swizzle3 as _, Swizzle4 as _};
            use naga_rust_rt as rt;
            include!($file);
            impl Shader {
                #[inline]
                fn intersect(&self, origin: rt::Vec3<f32>, direction: rt::Vec3<f32>) -> rt::Vec4<f32> {
                    let Some(hits) = &self.hits else {
                        return self.v_intersect(origin, direction);
                    };
                    let mut hits = hits.borrow_mut();
                    let i = hits.next;
                    hits.next += 1;
                    if i == hits.rays.len() {
                        hits.rays.push(self.v_intersect(origin, direction));
                    }
                    hits.rays[i]
                }
                #[inline]
                fn v_map_sdf(&self, p: rt::Vec3<f32>) -> rt::Scalar<f32> {
                    rt::Scalar(self.maps.distance(p))
                }
                fn v_eye(&self, p: rt::Vec2<f32>) -> rt::Vec4<f32> {
                    rt::Vec4::new(self.maps.eye(p), 0.0, 0.0, 1.0)
                }
                fn v_eye_size(&self) -> rt::Vec2<u32> {
                    rt::Vec2::new(2 * super::SOCKET_TILE, super::SOCKET_TILE)
                }
                fn v_paint(&self, p: rt::Vec2<f32>, lod: rt::Scalar<f32>) -> rt::Vec4<f32> {
                    self.maps.paint(p, lod.0)
                }
                pub fn pixel(&self, x: f32, y: f32) -> [f32; 4] {
                    let at = rt::Vec4::new(x, y, 0.0, 1.0);
                    let c = self.v_fs_main(VsOut { clip_pos: at, gen_v_ndc: rt::Vec2::new(x, y) });
                    [c.x, c.y, c.z, c.w]
                }
            }
        }
    };
}
shader!(glass, "generated/glass_gen.rs");
shader!(metal, "generated/metal_gen.rs");

/// One look's distance field, ready to be drawn from any side.
struct Baked {
    strips: Vec<[f64; 3]>,
    maps: Maps,
    box_min: [f32; 3],
    box_span: [f32; 3],
    voxel: [f32; 2],
    centre: [f64; 2],
    bottom: f64,
    radius: f64,
    half_depth: f64,
    two_sided: bool,
}

pub struct CpuGlass {
    style: GlassStyle,
    avatar: PreparedAvatar,
    baked: Baked,
    eye_keys: [String; 2],
    paint_key: String,
    rays_for: Option<(u32, bot_mascot_core::render::ViewBasis)>,
    rays: Vec<Vec4<f32>>,
}

impl Baked {
    // Orthographic view: a strip projects to the same span of columns throughout
    // its projected height, or less. Round outwards for all four subpixel rays.
    fn spans(
        &self,
        view: bot_mascot_core::render::ViewBasis,
        size: u32,
        units: f64,
    ) -> Vec<std::ops::Range<u32>> {
        let mut spans = vec![size..0; size as usize];
        let z = self.box_min[2]
            .abs()
            .max((self.box_min[2] + self.box_span[2]).abs()) as f64;
        let project = |centre: f64, extent: f64| {
            let mid = self.radius + centre;
            (((mid - extent) / units) as u32).min(size)
                ..(((mid + extent) / units).ceil() as u32).min(size)
        };
        for &[x, y, half] in &self.strips {
            let cols = project(view.c_y * x, view.c_y.abs() * half + view.s_y.abs() * z);
            let tilt = view.s_y * view.s_p;
            let rows = project(
                tilt * x + view.c_p * y,
                tilt.abs() * half
                    + view.c_p.abs() * self.voxel[0] as f64
                    + (view.c_y * view.s_p).abs() * z,
            );
            for span in &mut spans[rows.start as usize..rows.end as usize] {
                span.start = span.start.min(cols.start);
                span.end = span.end.max(cols.end);
            }
        }
        spans
    }
}

impl CpuGlass {
    pub fn new(
        avatar: PreparedAvatar,
        side: u32,
        detail: bot_mascot_core::AvatarDetail,
        style: GlassStyle,
    ) -> Self {
        let (vol, _) = avatar.surface(detail);
        let fine = side >= 140;
        let (nxy, nz) = if fine { GRID_HI } else { GRID_LO };
        let sdf = bake_volume_3d_with(vol, nxy, nz, &style.sdf_options());
        let b = MaterialShape::Volume(vol).bounds();
        let (rx, ry) = ((b.max_x - b.min_x) / 2.0, (b.max_y - b.min_y) / 2.0);
        let dims = [nxy, nxy, sdf.nz];
        // A hit requires a nonnegative corner in the interpolated cell. Keep
        // the horizontal extent of those cells on each row, over all depths.
        let volume: Vec<_> = sdf.data_f16.iter().map(|&h| from_f16(h)).collect();
        let mut strips = Vec::new();
        let step = sdf.voxel_step[0] as f64;
        for y in 0..nxy {
            let (mut first, mut last) = (nxy, 0);
            for plane in volume.chunks_exact(nxy * nxy) {
                let row = &plane[y * nxy..(y + 1) * nxy];
                if let Some(i) = row.iter().position(|&v| v >= 0.) {
                    first = first.min(i);
                    last = last.max(row.iter().rposition(|&v| v >= 0.).expect("occupied row"));
                }
            }
            if first < nxy {
                strips.push([
                    sdf.box_min[0] as f64 + (first + last) as f64 * step * 0.5 - (b.min_x + rx),
                    sdf.box_min[1] as f64 + y as f64 * step - (b.min_y + ry),
                    (1. + (last - first) as f64 * 0.5) * step,
                ]);
            }
        }
        let baked = Baked {
            strips,
            maps: Maps {
                volume: Arc::new(volume),
                nxy,
                box_min: sdf.box_min,
                box_span: sdf.box_span,
                steps: std::array::from_fn(|i| (dims[i] - 1) as f32 / sdf.box_span[i]),
                last: dims.map(|n| n - 2),
                two_sided: sdf.two_sided,
                eyes: Arc::new(vec![0; (2 * SOCKET_TILE * SOCKET_TILE) as usize]),
                paint: Arc::default(),
            },
            box_min: sdf.box_min,
            box_span: sdf.box_span,
            voxel: sdf.voxel_step,
            centre: [b.min_x + rx, b.min_y + ry],
            bottom: sdf.bottom_y,
            radius: ((rx * rx + ry * ry + sdf.half_depth * sdf.half_depth).sqrt() + 4.0).ceil(),
            half_depth: sdf.half_depth,
            two_sided: sdf.two_sided,
        };
        Self {
            style,
            avatar,
            baked,
            eye_keys: Default::default(),
            paint_key: String::new(),
            rays_for: None,
            rays: Vec::new(),
        }
    }

    /// The body alone, premultiplied, `size` pixels to a side.
    pub fn body(
        &mut self,
        frame: &AvatarFrame,
        options: &RenderOptions,
        scale: f64,
        moving: bool,
    ) -> crate::Coat {
        let paint = self.avatar.paint(frame);
        let eye_z = self.avatar.surface(options.detail).0.eye_z.clone();
        let b = &mut self.baked;
        let (mut regions, mut eye_size) = ([[0.0f32; 4]; 2], [0.0f32; 4]);
        for (slot, eye) in frame.surface.eyes.iter().take(2).enumerate() {
            let r = socket_region(&eye.mark);
            let z = eye_z.get(slot).copied().unwrap_or(0.0) + 0.8;
            regions[slot] = [
                (r.cx + eye.dx) as f32,
                (r.cy + eye.dy) as f32,
                r.span as f32,
                z as f32,
            ];
            eye_size[2 * slot] = r.w as f32;
            eye_size[2 * slot + 1] = (r.h * exposed_height(r.w, r.h)) as f32;
            let key = socket_key(&eye.mark);
            if self.eye_keys[slot] != key {
                let side = SOCKET_TILE as usize;
                let eyes = Arc::make_mut(&mut b.maps.eyes);
                for (y, row) in socket_tile(&eye.mark).chunks_exact(side).enumerate() {
                    eyes[(2 * y + slot) * side..][..side].copy_from_slice(row);
                }
                self.eye_keys[slot] = key;
            }
        }
        if let Some(paint) = paint.as_ref().filter(|p| p.key != self.paint_key) {
            b.maps.paint = Arc::new(mips(paint_map(paint)));
            self.paint_key.clone_from(&paint.key);
        }
        let size = ((2.0 * b.radius * scale).ceil() as u32).clamp(32, 1024);
        let units = 2.0 * b.radius / size as f64;
        let v = frame.surface.view;
        if !moving && self.rays_for != Some((size, v)) {
            self.rays.clear();
            self.rays_for = Some((size, v));
        }
        let vec =
            |x: f64, y: f64, z: f64, w: f64| Vec4::new(x as f32, y as f32, z as f32, w as f32);
        let rgb = |hex: &str, tint| {
            let [r, g, b] = parse_hex(hex).expect("a frame's colour is a hex colour");
            vec(r / 255.0, g / 255.0, b / 255.0, tint)
        };
        let of = |a: [f32; 3], w: f64| Vec4::new(a[0], a[1], a[2], w as f32);
        let of4 = |a: [f32; 4]| Vec4::new(a[0], a[1], a[2], a[3]);
        macro_rules! draw {
            ($shader:ident) => {{
                let shader = $shader::Shader {
                    u: $shader::Uniforms::new(
                        vec(v.c_y, v.s_y * v.s_p, -v.s_y * v.c_p, 0.0),
                        vec(0.0, v.c_p, v.s_p, 0.0),
                        vec(v.s_y, -v.c_y * v.s_p, v.facing, 0.0),
                        of(b.box_min, b.radius),
                        of(b.box_span, b.half_depth),
                        vec(b.centre[0], b.centre[1], 0.0, b.bottom),
                        Vec4::new(b.voxel[0], b.voxel[1], units as f32, 0.0),
                        Vec4::new(
                            0.0,
                            0.0,
                            paint.as_ref().map_or(-1.0, |_| paint_lod(units)),
                            f32::from(u8::from(b.two_sided)),
                        ),
                        rgb(
                            &frame.color,
                            if matches!(self.style, GlassStyle::Glass { tint: true }) {
                                0.25
                            } else {
                                0.
                            },
                        ),
                        rgb(&frame.ink, 0.),
                        of4(regions[0]),
                        of4(regions[1]),
                        of4(eye_size),
                        u32::from(moving),
                    ),
                    maps: b.maps.clone(),
                    hits: (!moving).then(|| {
                        std::cell::RefCell::new(Hits {
                            next: 0,
                            rays: std::mem::take(&mut self.rays),
                        })
                    }),
                };
                let mut out = vec![0; (size * size * 4) as usize];
                let ndc = |i: u32| (i as f32 + 0.5) / size as f32 * 2.0 - 1.0;
                for (y, span) in b.spans(v, size, units).into_iter().enumerate() {
                    let y = y as u32;
                    for x in span {
                        let px = shader.pixel(ndc(x), -ndc(y));
                        let i = ((y * size + x) * 4) as usize;
                        out[i..i + 4]
                            .copy_from_slice(&px.map(|c| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8));
                    }
                }
                if let Some(hits) = shader.hits {
                    self.rays = hits.into_inner().rays;
                }
                out
            }};
        }
        let out = match self.style {
            GlassStyle::Glass { .. } => draw!(glass),
            GlassStyle::Metal => draw!(metal),
        };
        crate::Coat {
            rgba: out,
            size,
            cx: b.centre[0],
            cy: b.centre[1],
            radius: b.radius,
        }
    }
}
fn mips(mut data: Vec<u8>) -> Vec<(Vec<u8>, usize, usize)> {
    let (mut w, mut h) = (2 * PAINT_SIZE as usize, PAINT_SIZE as usize);
    let mut all = Vec::new();
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let at = |x: usize, y: usize, c: usize| {
            u32::from(data[(y.min(h - 1) * w + x.min(w - 1)) * 4 + c])
        };
        let mut next = Vec::with_capacity(nw * nh * 4);
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let (x, y) = (2 * x, 2 * y);
                    next.push(
                        ((at(x, y, c)
                            + at(x + 1, y, c)
                            + at(x, y + 1, c)
                            + at(x + 1, y + 1, c)
                            + 2)
                            / 4) as u8,
                    );
                }
            }
        }
        all.push((std::mem::replace(&mut data, next), w, h));
        (w, h) = (nw, nh);
    }
    all.push((data, w, h));
    all
}

fn from_f16(h: u16) -> f32 {
    let (sign, exp, frac) = (
        u32::from(h >> 15) << 31,
        u32::from(h >> 10) & 31,
        u32::from(h) & 1023,
    );
    if exp == 0 {
        return 0.0;
    }
    f32::from_bits(sign | ((exp + 112) << 23) | (frac << 13))
}
