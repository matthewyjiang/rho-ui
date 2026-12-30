//! Fluffy 3D triangle mesh builder (surface nets + vertex merging + area-weighted hair roots + socket refinement).
//! Matches Open Bot Avatar's dom/fluffy/mesh.ts.

use crate::shape::{Capsule, MaterialShape};
const SOCKET_PAD: f64 = 3.8;
use bot_mascot_core::distance::{EdgeIndex, SampleGrid};
use bot_mascot_core::path::EdgeBands;
use bot_mascot_core::validate::{
    EYE_H, EYE_W, GAZE_X, GAZE_Y, HAPPY_ARC_HALF_WIDTH, HAPPY_ARC_STROKE,
};
use bot_mascot_core::{PartKind, Volume, VolumePart};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

// Integer keys only and never iterated, so a non-DoS-resistant hash is safe and much faster than SipHash.
#[derive(Default)]
struct FxHasher(u64);

impl Hasher for FxHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(b as u64);
        }
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(n as u64);
    }
    fn write_i64(&mut self, n: i64) {
        self.write_u64(n as u64);
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;

pub const STEP: f64 = 1.05;
const PAD: f64 = 3.0 * STEP;
pub const ROOT_PASSES: usize = 8;
const ROOT_DENSITY: f64 = 3.3;
const SOCKET_LEVELS: usize = 2;

const SHELLS: usize = 5;
const FULL_DETAIL: f64 = 2.56;
pub const MESH_CELLS: &[(f64, f64)] = &[(1.2, 3.0), (3.4, 2.0)];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexRange {
    pub start: u32,
    pub count: u32,
}

#[derive(Debug, Clone)]
pub struct FluffyMesh {
    /// Position and outward normal per vertex (6 floats per vertex).
    pub vertices: Vec<f32>,
    /// Coarse indices followed by socket-refined indices.
    pub indices: Vec<u32>,
    pub coarse: IndexRange,
    pub fine: IndexRange,
    /// Hair roots: position (3), normal (3), seed (2) = 8 floats per root.
    pub roots: Vec<f32>,
}

#[derive(Debug, Clone, Copy)]
pub struct FluffyDetail {
    pub shells: usize,
    pub drawn_shells: usize,
    pub strand_passes: usize,
    pub fine_sockets: bool,
    pub cell: f64,
    pub fewer_reads: bool,
}

pub fn fluffy_detail(scale: f64) -> FluffyDetail {
    let detail = (scale / FULL_DETAIL).min(1.0);
    let shells = 2usize.max((SHELLS as f64 * detail).ceil() as usize);
    let cell = MESH_CELLS
        .iter()
        .find(|&&(up_to, _)| scale <= up_to)
        .map_or(STEP, |&(_, c)| c);
    FluffyDetail {
        shells,
        drawn_shells: if scale <= FULL_DETAIL {
            shells - 1
        } else {
            shells
        },
        strand_passes: (ROOT_PASSES / 4).max((ROOT_PASSES as f64 * detail.sqrt()).ceil() as usize),
        fine_sockets: detail > 0.75,
        cell,
        fewer_reads: detail <= 0.5,
    }
}

pub fn roots_in(total: usize, passes: usize) -> usize {
    let mut count = 0usize;
    for pass in 0..passes {
        if total > pass {
            count += (total - pass).div_ceil(ROOT_PASSES);
        }
    }
    count
}

struct Grid {
    x0: f64,
    y0: f64,
    z0: f64,
    nx: usize,
    ny: usize,
    nz: usize,
    field: Vec<f32>,
}

fn empty_grid(shape: &MaterialShape<'_>) -> Grid {
    let b = shape.bounds();
    let half = shape.half_depth();
    let nx = ((b.max_x - b.min_x + 2.0 * PAD) / STEP).ceil() as usize + 1;
    let ny = ((b.max_y - b.min_y + 2.0 * PAD) / STEP).ceil() as usize + 1;
    let nz = ((2.0 * half + 2.0 * PAD) / STEP).ceil() as usize + 1;
    Grid {
        x0: b.min_x - PAD,
        y0: b.min_y - PAD,
        z0: -half - PAD,
        nx,
        ny,
        nz,
        field: vec![-1000.0; nx * ny * nz],
    }
}

fn add_capsule(g: &mut Grid, c: &Capsule) {
    let half_stem = c.bounds.max_y - c.radius;
    let plane = g.nx * g.ny;
    for j in 0..g.ny {
        let dy = ((g.y0 + j as f64 * STEP).abs() - half_stem).max(0.0);
        for i in 0..g.nx {
            let radial = (g.x0 + i as f64 * STEP).powi(2) + dy * dy;
            for k in 0..g.nz {
                let z = g.z0 + k as f64 * STEP;
                g.field[i + j * g.nx + k * plane] = (c.radius - (radial + z * z).sqrt()) as f32;
            }
        }
    }
}

fn add_part(g: &mut Grid, part: &VolumePart) {
    let nx = g.nx;
    let plane = nx * g.ny;
    let rounded = part.kind == PartKind::Inflate && part.rxy > 0.0 && part.rz > 0.0;
    let distances = EdgeIndex::new(&part.polys, part.bounds).distances(SampleGrid {
        x0: g.x0,
        y0: g.y0,
        step: STEP,
        nx,
        ny: g.ny,
    });
    let outline = EdgeBands::new(&part.polys);
    let z_at: Vec<f64> = (0..g.nz).map(|k| (g.z0 + k as f64 * STEP).abs()).collect();
    let top_at: Option<Vec<f64>> = if rounded {
        Some(
            z_at.iter()
                .map(|&z| ((z - part.depth / 2.0 + part.rz) / part.rz).max(0.0))
                .collect(),
        )
    } else {
        None
    };
    let scale = part.rxy.min(part.rz);
    for j in 0..g.ny {
        let y = g.y0 + j as f64 * STEP;
        for i in 0..nx {
            let x = g.x0 + i as f64 * STEP;
            let inside = outline.winding(x, y) != 0;
            let sd = if inside {
                distances[i + j * nx]
            } else {
                -distances[i + j * nx]
            };
            let h = if part.kind == PartKind::Inflate || !inside {
                0.0
            } else {
                part.height(x, y)
            };
            let side = if rounded {
                ((part.rxy - sd) / part.rxy).max(0.0)
            } else {
                0.0
            };
            for k in 0..g.nz {
                let d = if let Some(ref ta) = top_at {
                    let top = ta[k];
                    let mag = if side == 0.0 {
                        top
                    } else if top == 0.0 {
                        side
                    } else {
                        (side * side + top * top).sqrt()
                    };
                    (1.0 - mag) * scale
                } else {
                    sd.min(0.55f64.max(h) - z_at[k])
                };
                let at = i + j * nx + k * plane;
                if (d as f32) > g.field[at] {
                    g.field[at] = d as f32;
                }
            }
        }
    }
}

fn surface_nets(g: &Grid) -> (Vec<f64>, Vec<u32>, Vec<usize>) {
    let nx = g.nx;
    let ny = g.ny;
    let nz = g.nz;
    let plane = nx * ny;
    let corners = [
        0,
        1,
        nx,
        nx + 1,
        plane,
        plane + 1,
        plane + nx,
        plane + nx + 1,
    ];
    let strides = [1, nx, plane];
    let mut ids = vec![-1i32; g.field.len()];
    let mut vertices: Vec<f64> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut turned: Vec<usize> = Vec::new();

    for k in 1..(nz - 2) {
        for j in 1..(ny - 2) {
            for i in 1..(nx - 2) {
                let cell = i + j * nx + k * plane;
                let inside = g.field[cell] > 0.0;
                let mut crossed = false;
                for &co in corners.iter().skip(1) {
                    if (g.field[cell + co] > 0.0) != inside {
                        crossed = true;
                        break;
                    }
                }
                if !crossed {
                    continue;
                }
                let (mut sx, mut sy, mut sz, mut count) = (0.0, 0.0, 0.0, 0.0);
                let (mut gx, mut gy, mut gz) = (0.0, 0.0, 0.0);
                for (c, &co) in corners.iter().enumerate() {
                    let a = cell + co;
                    for (axis, &stride) in strides.iter().enumerate() {
                        if (c & (1 << axis)) != 0 {
                            continue;
                        }
                        let other = a + stride;
                        let fa = g.field[a] as f64;
                        let fo = g.field[other] as f64;
                        if (fa > 0.0) == (fo > 0.0) {
                            continue;
                        }
                        let t = fa / (fa - fo);
                        sx += (c & 1) as f64 + if axis == 0 { t } else { 0.0 };
                        sy += ((c >> 1) & 1) as f64 + if axis == 1 { t } else { 0.0 };
                        sz += ((c >> 2) & 1) as f64 + if axis == 2 { t } else { 0.0 };
                        gx += (g.field[a - 1] as f64 - g.field[a + 1] as f64) * (1.0 - t)
                            + (g.field[other - 1] as f64 - g.field[other + 1] as f64) * t;
                        gy += (g.field[a - nx] as f64 - g.field[a + nx] as f64) * (1.0 - t)
                            + (g.field[other - nx] as f64 - g.field[other + nx] as f64) * t;
                        gz += (g.field[a - plane] as f64 - g.field[a + plane] as f64) * (1.0 - t)
                            + (g.field[other - plane] as f64 - g.field[other + plane] as f64) * t;
                        count += 1.0;
                    }
                }
                let norm = {
                    let h = (gx * gx + gy * gy + gz * gz).sqrt();
                    if h == 0.0 { 1.0 } else { h }
                };
                let id = (vertices.len() / 6) as u32;
                ids[cell] = id as i32;
                vertices.extend_from_slice(&[
                    g.x0 + (i as f64 + sx / count) * STEP,
                    g.y0 + (j as f64 + sy / count) * STEP,
                    g.z0 + (k as f64 + sz / count) * STEP,
                    gx / norm,
                    gy / norm,
                    gz / norm,
                ]);
                for axis in 0..3 {
                    if (g.field[cell + strides[axis]] > 0.0) == inside {
                        continue;
                    }
                    let u = strides[(axis + 1) % 3];
                    let v = strides[(axis + 2) % 3];
                    let p = ids[cell - u];
                    let q = ids[cell - u - v];
                    let r = ids[cell - v];
                    if p < 0 || q < 0 || r < 0 {
                        continue;
                    }
                    if !inside {
                        turned.push(indices.len());
                        turned.push(indices.len() + 3);
                    }
                    indices.extend_from_slice(&[id, p as u32, q as u32, id, q as u32, r as u32]);
                }
            }
        }
    }
    (vertices, indices, turned)
}

fn wind(indices: &mut [u32], turned: &[usize]) {
    for &t in turned {
        indices.swap(t + 1, t + 2);
    }
}

fn field_at(g: &Grid, x: f64, y: f64, z: f64) -> f64 {
    let fx = ((x - g.x0) / STEP).clamp(0.0, g.nx as f64 - 1.001);
    let fy = ((y - g.y0) / STEP).clamp(0.0, g.ny as f64 - 1.001);
    let fz = ((z - g.z0) / STEP).clamp(0.0, g.nz as f64 - 1.001);
    let i = fx.floor() as usize;
    let j = fy.floor() as usize;
    let k = fz.floor() as usize;
    let u = fx - i as f64;
    let v = fy - j as f64;
    let w = fz - k as f64;
    let plane = g.nx * g.ny;
    let at = i + j * g.nx + k * plane;
    let f = &g.field;
    let a = f[at] as f64 * (1.0 - u) + f[at + 1] as f64 * u;
    let b = f[at + g.nx] as f64 * (1.0 - u) + f[at + g.nx + 1] as f64 * u;
    let c = f[at + plane] as f64 * (1.0 - u) + f[at + plane + 1] as f64 * u;
    let d = f[at + plane + g.nx] as f64 * (1.0 - u) + f[at + plane + g.nx + 1] as f64 * u;
    (a * (1.0 - v) + b * v) * (1.0 - w) + (c * (1.0 - v) + d * v) * w
}

fn merge_mesh(g: &Grid, vertices: &[f64], indices: &[u32], cell: f64) -> (Vec<f64>, Vec<u32>) {
    let count = vertices.len() / 6;
    let across = ((g.nx as f64 * STEP) / cell).ceil() as i64 + 1;
    let down = ((g.ny as f64 * STEP) / cell).ceil() as i64 + 1;
    let mut ids = vec![0u32; count];
    let mut known: FastMap<i64, u32> = FastMap::default();
    let mut sums: Vec<f64> = Vec::new();

    for i in 0..count {
        let o = 6 * i;
        let (nx, ny, nz) = (vertices[o + 3], vertices[o + 4], vertices[o + 5]);
        let (ax, ay, az) = (nx.abs(), ny.abs(), nz.abs());
        let facing: i64 = if ax >= ay && ax >= az {
            if nx > 0.0 { 0 } else { 1 }
        } else if ay >= az {
            if ny > 0.0 { 2 } else { 3 }
        } else if nz > 0.0 {
            4
        } else {
            5
        };
        let gx = ((vertices[o] - g.x0) / cell).floor() as i64;
        let gy = ((vertices[o + 1] - g.y0) / cell).floor() as i64;
        let gz = ((vertices[o + 2] - g.z0) / cell).floor() as i64;
        let key = (gx + across * (gy + down * gz)) * 6 + facing;
        let id = *known.entry(key).or_insert_with(|| {
            let next = (sums.len() / 7) as u32;
            sums.extend_from_slice(&[0.0; 7]);
            next
        });
        ids[i] = id;
        let s = 7 * id as usize;
        for k in 0..6 {
            sums[s + k] += vertices[o + k];
        }
        sums[s + 6] += 1.0;
    }

    let total = sums.len() / 7;
    let half = STEP / 2.0;
    let mut merged = Vec::with_capacity(total * 6);
    for id in 0..total {
        let s = 7 * id;
        let n = sums[s + 6];
        let mut x = sums[s] / n;
        let mut y = sums[s + 1] / n;
        let mut z = sums[s + 2] / n;
        let mut nx = sums[s + 3];
        let mut ny = sums[s + 4];
        let mut nz = sums[s + 5];
        let len = {
            let h = (nx * nx + ny * ny + nz * nz).sqrt();
            if h == 0.0 { 1.0 } else { h }
        };
        nx /= len;
        ny /= len;
        nz /= len;
        for _ in 0..2 {
            let slope = (field_at(g, x - nx * half, y - ny * half, z - nz * half)
                - field_at(g, x + nx * half, y + ny * half, z + nz * half))
                / STEP;
            if slope < 0.3 {
                break;
            }
            let out = (field_at(g, x, y, z) / slope).clamp(-cell / 2.0, cell / 2.0);
            x += nx * out;
            y += ny * out;
            z += nz * out;
        }
        merged.extend_from_slice(&[x, y, z, nx, ny, nz]);
    }

    let mut triangles = Vec::new();
    for chunk in indices.chunks_exact(3) {
        let a = ids[chunk[0] as usize];
        let b = ids[chunk[1] as usize];
        let c = ids[chunk[2] as usize];
        if a == b || b == c || a == c {
            continue;
        }
        triangles.extend_from_slice(&[a, b, c]);
    }
    (merged, triangles)
}

/// Lift the front of a finished surface by the volume's raised features, tilting its normals to match.
fn raise_front(vertices: &mut [f64], vol: &Volume) {
    const REACH: f64 = 0.4;
    for v in vertices.as_chunks_mut::<6>().0 {
        let [x, y, z, nx, ny, nz] = *v;
        // Ease in from the side of the body, which has no front to lift.
        let front = (nz / 0.25).clamp(0.0, 1.0);
        if z <= 0.0 || front == 0.0 {
            continue;
        }
        let slope = |dx: f64, dy: f64| {
            (vol.relief(x + dx, y + dy) - vol.relief(x - dx, y - dy)) / (2.0 * REACH) * front
        };
        v[2] = z + front * vol.relief(x, y);
        let tilted = [nx - nz * slope(REACH, 0.0), ny - nz * slope(0.0, REACH), nz];
        let len = (tilted[0].powi(2) + tilted[1].powi(2) + tilted[2].powi(2)).sqrt();
        for (n, t) in v[3..].iter_mut().zip(tilted) {
            *n = t / len;
        }
    }
}

fn scatter_roots(vertices: &[f64], indices: &[u32]) -> Vec<f32> {
    let mut seed: u32 = 51821;
    let mut rand = || -> f64 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed as f64) / 4294967296.0
    };
    let per_pass = 256usize;
    let block_roots = ROOT_PASSES * per_pass;
    let mut blocks: Vec<Vec<f32>> = Vec::new();
    let mut total = 0usize;

    for chunk in indices.chunks_exact(3) {
        let a = chunk[0] as usize * 6;
        let b = chunk[1] as usize * 6;
        let c = chunk[2] as usize * 6;
        let abx = vertices[b] - vertices[a];
        let aby = vertices[b + 1] - vertices[a + 1];
        let abz = vertices[b + 2] - vertices[a + 2];
        let acx = vertices[c] - vertices[a];
        let acy = vertices[c + 1] - vertices[a + 1];
        let acz = vertices[c + 2] - vertices[a + 2];
        let cx = aby * acz - abz * acy;
        let cy = abz * acx - abx * acz;
        let cz = abx * acy - aby * acx;
        let area = 0.5 * (cx * cx + cy * cy + cz * cz).sqrt();
        let count = (area * ROOT_DENSITY + rand()).floor() as usize;
        for _ in 0..count {
            let u = rand().sqrt();
            let v = u * rand();
            let local = total % block_roots;
            total += 1;
            if local == 0 {
                blocks.push(vec![0.0; block_roots * 8]);
            }
            let block = blocks.last_mut().unwrap();
            let at = ((local % ROOT_PASSES) * per_pass + (local / ROOT_PASSES)) * 8;
            for k in 0..6 {
                block[at + k] = ((1.0 - u) * vertices[a + k]
                    + (u - v) * vertices[b + k]
                    + v * vertices[c + k]) as f32;
            }
            block[at + 6] = rand() as f32;
            block[at + 7] = rand() as f32;
        }
    }

    let mut passes = vec![0.0f32; total * 8];
    let mut at = 0usize;
    for pass in 0..ROOT_PASSES {
        let start = pass * per_pass * 8;
        for (i, block) in blocks.iter().enumerate() {
            let rem = total.saturating_sub(i * block_roots + pass);
            let count = per_pass.min(rem.div_ceil(ROOT_PASSES));
            if count > 0 {
                passes[at..(at + count * 8)].copy_from_slice(&block[start..(start + count * 8)]);
                at += count * 8;
            }
        }
    }
    passes
}

fn refine_sockets(vertices: &mut Vec<f64>, indices: &[u32], vol: &Volume, cell: f64) -> Vec<u32> {
    let pad = SOCKET_PAD + 2.0 * cell;
    let reach_x =
        vol.eye_scale * (EYE_W * (HAPPY_ARC_HALF_WIDTH + HAPPY_ARC_STROKE / 2.0) + GAZE_X) + pad;
    let reach_y = vol.eye_scale * (EYE_H / 2.0 + GAZE_Y) + pad;
    let mut refined = Vec::new();
    let mut midpoints: FastMap<(u32, u32), u32> = FastMap::default();

    fn midpoint(
        vertices: &mut Vec<f64>,
        midpoints: &mut FastMap<(u32, u32), u32>,
        a: u32,
        b: u32,
    ) -> u32 {
        let key = (a.min(b), a.max(b));
        if let Some(&id) = midpoints.get(&key) {
            return id;
        }
        let id = (vertices.len() / 6) as u32;
        let au = a as usize * 6;
        let bu = b as usize * 6;
        for k in 0..6 {
            let v = (vertices[au + k] + vertices[bu + k]) / 2.0;
            vertices.push(v);
        }
        midpoints.insert(key, id);
        id
    }

    fn split(
        vertices: &mut Vec<f64>,
        midpoints: &mut FastMap<(u32, u32), u32>,
        refined: &mut Vec<u32>,
        a: u32,
        b: u32,
        c: u32,
        level: usize,
    ) {
        if level == 0 {
            refined.extend_from_slice(&[a, b, c]);
            return;
        }
        let ab = midpoint(vertices, midpoints, a, b);
        let bc = midpoint(vertices, midpoints, b, c);
        let ca = midpoint(vertices, midpoints, c, a);
        split(vertices, midpoints, refined, a, ab, ca, level - 1);
        split(vertices, midpoints, refined, ab, b, bc, level - 1);
        split(vertices, midpoints, refined, ca, bc, c, level - 1);
        split(vertices, midpoints, refined, ab, bc, ca, level - 1);
    }

    for chunk in indices.chunks_exact(3) {
        let a = chunk[0];
        let x = vertices[6 * a as usize];
        let y = vertices[6 * a as usize + 1];
        let z = vertices[6 * a as usize + 2];
        let near = z >= -2.0 * STEP
            && vol
                .eye_planes
                .iter()
                .any(|eye| (eye.x - x).abs() <= reach_x && (eye.y - y).abs() <= reach_y);
        split(
            vertices,
            &mut midpoints,
            &mut refined,
            a,
            chunk[1],
            chunk[2],
            if near { SOCKET_LEVELS } else { 0 },
        );
    }
    refined
}

#[derive(Debug, Clone, Copy)]
pub struct MeshOptions {
    pub cell: f64,
    pub sockets: bool,
    pub roots: bool,
}

impl Default for MeshOptions {
    fn default() -> Self {
        Self {
            cell: STEP,
            sockets: true,
            roots: true,
        }
    }
}

pub fn build_mesh(shape: &MaterialShape<'_>, options: MeshOptions) -> FluffyMesh {
    let cell = STEP.max(options.cell);
    let mut grid = empty_grid(shape);
    match shape {
        MaterialShape::Capsule(c) => add_capsule(&mut grid, c),
        MaterialShape::Volume(vol) => {
            for part in &vol.parts {
                add_part(&mut grid, part);
            }
        }
    }
    let (full_verts, mut full_indices, turned) = surface_nets(&grid);
    let raise = |verts: &mut [f64]| {
        if let MaterialShape::Volume(vol) = shape
            && vol.max_relief() > 0.0
        {
            raise_front(verts, vol);
        }
    };
    let roots = if options.roots {
        let mut raised = full_verts.clone();
        raise(&mut raised);
        scatter_roots(&raised, &full_indices)
    } else {
        Vec::new()
    };
    wind(&mut full_indices, &turned);
    let (mut vertices, indices) = if cell > STEP {
        merge_mesh(&grid, &full_verts, &full_indices, cell)
    } else {
        (full_verts, full_indices)
    };
    raise(&mut vertices);
    let coarse = IndexRange {
        start: 0,
        count: indices.len() as u32,
    };
    let (all_indices, fine) = match shape {
        MaterialShape::Volume(vol) if options.sockets => {
            let refined = refine_sockets(&mut vertices, &indices, vol, cell);
            let fine = IndexRange {
                start: indices.len() as u32,
                count: refined.len() as u32,
            };
            let mut all = indices;
            all.extend_from_slice(&refined);
            (all, fine)
        }
        _ => (indices, coarse),
    };
    FluffyMesh {
        vertices: vertices.into_iter().map(|v| v as f32).collect(),
        indices: all_indices,
        coarse,
        fine,
        roots,
    }
}
