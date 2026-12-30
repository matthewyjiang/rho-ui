//! 3D Signed Distance Field baking for the glass material (mirror-symmetric R16F).
//! Matches Open Bot Avatar's dom/glass/renderer.ts.

use bot_mascot_core::distance::{EdgeIndex, SampleGrid};
use bot_mascot_core::path::EdgeBands;
use bot_mascot_core::{PartKind, Volume, VolumePart};

pub const GRID_HI: (usize, usize) = (104, 36);
pub const GRID_LO: (usize, usize) = (48, 18);
const VOL_PAD: f64 = 4.5;

pub fn f32_to_f16(val: f32) -> u16 {
    let x = val.to_bits();
    let sign = ((x >> 16) & 0x8000) as u16;
    let exp = (((x >> 23) & 0xff) as i32) - 127 + 15;
    let mant = ((x >> 13) & 0x03ff) as u16;
    if exp <= 0 {
        return sign;
    }
    if exp >= 31 {
        return sign | 0x7c00;
    }
    sign | ((exp as u16) << 10) | mant
}

/// Tunables for the shared SDF baker. `Default` is the glass look; metal tightens fillets and
/// adds a shallow dome (port of open-bot-avatar#39 `SdfOptions`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SdfOptions {
    /// Smooth union fillet radius where separate parts meet, viewBox units.
    pub join_k: f64,
    /// Smoothness of the bevel-to-face transition on inflated parts.
    pub bevel_smooth: f64,
    /// Convex polish along the smoothed bevel depth on inflated parts.
    pub crown_slope: f64,
    /// Extra macro-dome height across inflated faces (fraction of half-depth, capped).
    pub dome_height: f64,
    /// Separable 3D Gaussian smoothing passes.
    pub smooth_passes: usize,
    /// Side tap weight of each Gaussian pass.
    pub smooth_weight: f64,
}

impl Default for SdfOptions {
    fn default() -> Self {
        Self {
            join_k: 1.1,
            bevel_smooth: 0.28,
            crown_slope: 0.055,
            dome_height: 0.0,
            smooth_passes: 3,
            smooth_weight: 0.13,
        }
    }
}

#[inline]
fn smax(a: f64, b: f64, k: f64) -> f64 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.max(b) + h * h * k * 0.25
}

#[allow(clippy::too_many_arguments)]
fn add_glass_part(
    field: &mut [f32],
    part: &VolumePart,
    x0: f64,
    y0: f64,
    z0: f64,
    step_xy: f64,
    step_z: f64,
    nxy: usize,
    nz: usize,
    first_part: bool,
    opts: &SdfOptions,
) {
    let plane = nxy * nxy;
    let index = EdgeIndex::new(&part.polys, part.bounds);
    let bands = EdgeBands::new(&part.polys);
    let dist2d = index.distances(SampleGrid {
        x0,
        y0,
        step: step_xy,
        nx: nxy,
        ny: nxy,
    });
    let xs: Vec<f64> = (0..nxy).map(|i| x0 + i as f64 * step_xy).collect();
    let mut row = vec![0u8; nxy];
    let mut sd2d = vec![0.0f32; plane];
    for j in 0..nxy {
        bands.inside_row(y0 + j as f64 * step_xy, &xs, &mut row);
        let off = j * nxy;
        for i in 0..nxy {
            sd2d[off + i] = if row[i] != 0 {
                dist2d[off + i] as f32
            } else {
                -(dist2d[off + i] as f32)
            };
        }
    }

    let join_k = opts.join_k;
    if let Some(axis) = part.axis
        && (part.kind == PartKind::RevolveX || part.kind == PartKind::RevolveY)
    {
        let around_y = part.kind == PartKind::RevolveY;
        let z_scale = if part.thickness > 0.01 {
            part.depth / part.thickness
        } else {
            1.0
        };
        let inv_z = if z_scale > 0.01 { 1.0 / z_scale } else { 1.0 };
        let scale = 1.0f64.min(z_scale);
        let mut columns = vec![0usize; nxy];
        let mut weights = vec![0.0f64; nxy];
        for k in 0..nz {
            let z = (z0 + k as f64 * step_z).abs() * inv_z;
            if around_y || k == 0 {
                for i in 0..nxy {
                    let px = if around_y {
                        {
                            let dx = xs[i] - axis;
                            axis + (dx * dx + z * z).sqrt()
                        }
                    } else {
                        xs[i]
                    };
                    let fx = (px - x0) / step_xy;
                    let ix = (fx.floor() as isize).clamp(0, (nxy - 2) as isize) as usize;
                    columns[i] = ix;
                    weights[i] = (fx - ix as f64).clamp(0.0, 1.0);
                }
            }
            for j in 0..nxy {
                let y = y0 + j as f64 * step_xy;
                let py = if around_y {
                    y
                } else {
                    {
                        let dy = y - axis;
                        axis + (dy * dy + z * z).sqrt()
                    }
                };
                let fy = (py - y0) / step_xy;
                let iy = (fy.floor() as isize).clamp(0, (nxy - 2) as isize) as usize;
                let ty = (fy - iy as f64).clamp(0.0, 1.0);
                let off = k * plane + j * nxy;
                for i in 0..nxy {
                    let o = iy * nxy + columns[i];
                    let tx = weights[i];
                    let a = sd2d[o] as f64 * (1.0 - tx) + sd2d[o + 1] as f64 * tx;
                    let b = sd2d[o + nxy] as f64 * (1.0 - tx) + sd2d[o + nxy + 1] as f64 * tx;
                    let d = (a * (1.0 - ty) + b * ty) * scale;
                    let at = off + i;
                    field[at] = if first_part {
                        d as f32
                    } else {
                        smax(field[at] as f64, d, join_k) as f32
                    };
                }
            }
        }
        return;
    }

    // Inflate part with screened Poisson interior bevel smoothing (16 Gauss-Seidel SOR passes)
    let half = part.depth / 2.0;
    let rxy = 1.2f64.max(part.rxy);
    let rz = 1.2f64.max(part.rz);
    let scale = rxy.min(rz);
    let flat_z = (half - rz).max(0.0);

    let r_cap = rxy * 1.08;
    let smooth_l = (step_xy * 1.4).max((rxy * 0.28).min(3.4));
    let c_lap = 2.0 * (smooth_l / step_xy) * (smooth_l / step_xy);

    let pb = part.bounds;
    let i_min =
        (((pb.min_x - x0) / step_xy).floor() as isize - 1).clamp(1, (nxy - 2) as isize) as usize;
    let i_max =
        (((pb.max_x - x0) / step_xy).ceil() as isize + 1).clamp(1, (nxy - 2) as isize) as usize;
    let j_min =
        (((pb.min_y - y0) / step_xy).floor() as isize - 1).clamp(1, (nxy - 2) as isize) as usize;
    let j_max =
        (((pb.max_y - y0) / step_xy).ceil() as isize + 1).clamp(1, (nxy - 2) as isize) as usize;

    let mut s_smooth = vec![0.0f32; plane];
    for j in j_min..=j_max {
        let off = j * nxy;
        for i in i_min..=i_max {
            let sd = sd2d[off + i] as f64;
            if sd > 0.0 {
                s_smooth[off + i] = sd.min(r_cap) as f32;
            }
        }
    }

    let omega = 1.25;
    for _ in 0..16 {
        for j in j_min..=j_max {
            let off = j * nxy;
            for i in i_min..=i_max {
                let idx = off + i;
                let sd = sd2d[idx] as f64;
                if sd <= 0.0 {
                    continue;
                }
                let sd_l = sd2d[idx - 1] as f64;
                let sd_r = sd2d[idx + 1] as f64;
                let sd_u = sd2d[idx - nxy] as f64;
                let sd_d = sd2d[idx + nxy] as f64;

                let t_l = if sd_l > 0.0 {
                    1.0
                } else {
                    (sd / (sd - sd_l)).max(0.15)
                };
                let t_r = if sd_r > 0.0 {
                    1.0
                } else {
                    (sd / (sd - sd_r)).max(0.15)
                };
                let t_u = if sd_u > 0.0 {
                    1.0
                } else {
                    (sd / (sd - sd_u)).max(0.15)
                };
                let t_d = if sd_d > 0.0 {
                    1.0
                } else {
                    (sd / (sd - sd_d)).max(0.15)
                };

                let v_l = if sd_l > 0.0 {
                    s_smooth[idx - 1] as f64
                } else {
                    0.0
                };
                let v_r = if sd_r > 0.0 {
                    s_smooth[idx + 1] as f64
                } else {
                    0.0
                };
                let v_u = if sd_u > 0.0 {
                    s_smooth[idx - nxy] as f64
                } else {
                    0.0
                };
                let v_d = if sd_d > 0.0 {
                    s_smooth[idx + nxy] as f64
                } else {
                    0.0
                };

                let denom = 1.0 + c_lap * (1.0 / (t_l * t_r) + 1.0 / (t_u * t_d));
                let numer = sd.min(r_cap)
                    + c_lap
                        * (v_l / (t_l * (t_l + t_r))
                            + v_r / (t_r * (t_l + t_r))
                            + v_u / (t_u * (t_u + t_d))
                            + v_d / (t_d * (t_u + t_d)));
                let next = numer / denom;
                let cur = s_smooth[idx] as f64;
                s_smooth[idx] = (cur + omega * (next - cur)) as f32;
            }
        }
    }

    let pcx = (pb.min_x + pb.max_x) / 2.0;
    let pcy = (pb.min_y + pb.max_y) / 2.0;
    let phx = 4.0f64.max((pb.max_x - pb.min_x) / 2.0);
    let phy = 4.0f64.max((pb.max_y - pb.min_y) / 2.0);
    let max_dome = if opts.dome_height > 0.0 {
        2.6f64.min(half * opts.dome_height)
    } else {
        0.0
    };

    // Per-column terms first, then z-major writes: contiguous stores instead of plane-strided ones.
    let mut sides = vec![0.0f64; plane];
    let mut lifts = vec![0.0f64; plane];
    for j in 0..nxy {
        let off = j * nxy;
        let dy = (y0 + j as f64 * step_xy - pcy) / phy;
        for i in 0..nxy {
            let sd = sd2d[off + i] as f64;
            let sd_eff = if sd > 0.0 {
                s_smooth[off + i] as f64
            } else {
                sd
            };
            let mut crown = if sd > 0.0 {
                opts.crown_slope * sd_eff
            } else {
                0.0
            };
            if max_dome > 0.0 && sd > 0.0 {
                let dx = (x0 + i as f64 * step_xy - pcx) / phx;
                let r2 = 1.0f64.min(0.82 * (dx * dx + dy * dy));
                let t_in = 1.0f64.min(sd_eff / rxy);
                let in_mask = t_in * t_in * (3.0 - 2.0 * t_in);
                crown += max_dome * (1.0 - r2) * in_mask;
            }
            sides[off + i] = smax((rxy - sd_eff) / rxy, 0.0, opts.bevel_smooth);
            lifts[off + i] = flat_z + crown;
        }
    }
    let inv_rz = 1.0 / rz;
    for k in 0..nz {
        let z = (z0 + k as f64 * step_z).abs();
        let layer = &mut field[k * plane..(k + 1) * plane];
        for ((cell, &side), &lift) in layer.iter_mut().zip(&sides).zip(&lifts) {
            let top = ((z - lift) * inv_rz).max(0.0);
            let d = (1.0 - (side * side + top * top).sqrt()) * scale;
            *cell = if first_part {
                d as f32
            } else {
                smax(*cell as f64, d, join_k) as f32
            };
        }
    }
}

pub struct BakedVolume3D {
    pub data_f16: Vec<u16>,
    pub box_min: [f32; 3],
    pub box_span: [f32; 3],
    pub voxel_step: [f32; 2],
    pub half_depth: f64,
    pub bottom_y: f64,
    /// Layers along z.
    pub nz: usize,
    /// The field spans both sides of the body instead of mirroring the front.
    pub two_sided: bool,
}

pub fn bake_volume_3d(vol: &Volume, nxy: usize, nz: usize) -> BakedVolume3D {
    bake_volume_3d_with(vol, nxy, nz, &SdfOptions::default())
}

/// [`bake_volume_3d`] with explicit [`SdfOptions`] (glass uses the defaults, metal its own).
pub fn bake_volume_3d_with(
    vol: &Volume,
    nxy: usize,
    nz: usize,
    opts: &SdfOptions,
) -> BakedVolume3D {
    let b = vol.bounds;
    let max_part_half = vol
        .parts
        .iter()
        .map(|p| p.depth / 2.0)
        .fold(0.0f64, f64::max);
    let dome_pad = if opts.dome_height > 0.0 {
        2.6f64.min(max_part_half * opts.dome_height)
    } else {
        0.0
    };
    let max_half_z = max_part_half.max(2.0) + 1.0 + dome_pad;
    let span_x = b.max_x - b.min_x + 2.0 * VOL_PAD;
    let span_y = b.max_y - b.min_y + 2.0 * VOL_PAD;
    let span_xy = span_x.max(span_y);
    let cx = (b.min_x + b.max_x) / 2.0;
    let cy = (b.min_y + b.max_y) / 2.0;
    let x0 = cx - span_xy / 2.0;
    let y0 = cy - span_xy / 2.0;
    let step_xy = span_xy / (nxy - 1) as f64;

    let z_max = max_half_z + VOL_PAD;
    let step_z = z_max / (nz - 2) as f64;
    let z0 = -step_z;

    let plane = nxy * nxy;
    let mut field = vec![-1000.0f32; plane * nz];
    for (idx, part) in vol.parts.iter().enumerate() {
        add_glass_part(
            &mut field,
            part,
            x0,
            y0,
            z0,
            step_xy,
            step_z,
            nxy,
            nz,
            idx == 0,
            opts,
        );
    }

    let mut tmp = vec![0.0f32; field.len()];
    let side_w = opts.smooth_weight as f32;
    let center_w = 1.0 - 2.0 * side_w;
    for _ in 0..opts.smooth_passes {
        // X pass
        for (src, dst) in field.chunks_exact(nxy).zip(tmp.chunks_exact_mut(nxy)) {
            let last = nxy - 1;
            dst[0] = side_w * src[0] + center_w * src[0] + side_w * src[1.min(last)];
            for i in 1..last {
                dst[i] = side_w * src[i - 1] + center_w * src[i] + side_w * src[i + 1];
            }
            if last > 0 {
                dst[last] = side_w * src[last - 1] + center_w * src[last] + side_w * src[last];
            }
        }
        // Y pass
        for k in 0..nz {
            let layer = &tmp[k * plane..(k + 1) * plane];
            let out = &mut field[k * plane..(k + 1) * plane];
            for j in 0..nxy {
                let rm = &layer[j.saturating_sub(1) * nxy..][..nxy];
                let r0 = &layer[j * nxy..][..nxy];
                let rp = &layer[(j + 1).min(nxy - 1) * nxy..][..nxy];
                let o = &mut out[j * nxy..][..nxy];
                for i in 0..nxy {
                    o[i] = side_w * rm[i] + center_w * r0[i] + side_w * rp[i];
                }
            }
        }
        // Z pass with symmetry at k = 1 -> k = 0 mirrors k = 2
        for k in 1..nz {
            let km = &field[(if k == 1 { 2 } else { k - 1 }) * plane..][..plane];
            let k0 = &field[k * plane..][..plane];
            let kp = &field[(k + 1).min(nz - 1) * plane..][..plane];
            let o = &mut tmp[k * plane..][..plane];
            for p in 0..plane {
                o[p] = side_w * km[p] + center_w * k0[p] + side_w * kp[p];
            }
        }
        let (first, rest) = tmp.split_at_mut(2 * plane);
        first[..plane].copy_from_slice(&rest[..plane]);
        std::mem::swap(&mut field, &mut tmp);
    }

    let raise = vol.max_relief();
    let two_sided = raise > 0.0;
    let (field, nz, z0) = if two_sided {
        raise_front(&field, vol, nxy, nz, [x0, y0], step_xy, step_z, z_max)
    } else {
        (field, nz, z0)
    };
    let span_z = step_z * (nz - 1) as f64;
    let data_f16: Vec<u16> = field.into_iter().map(f32_to_f16).collect();
    BakedVolume3D {
        data_f16,
        box_min: [x0 as f32, y0 as f32, z0 as f32],
        box_span: [span_xy as f32, span_xy as f32, span_z as f32],
        voxel_step: [step_xy as f32, step_z as f32],
        half_depth: max_half_z + raise,
        bottom_y: b.max_y,
        nz,
        two_sided,
    }
}

/// Unfold a mirrored field and push its front out by the volume's raised features.
/// Returns the field, its layer count and its first z.
#[allow(clippy::too_many_arguments)]
fn raise_front(
    field: &[f32],
    vol: &Volume,
    nxy: usize,
    nz: usize,
    [x0, y0]: [f64; 2],
    step_xy: f64,
    step_z: f64,
    z_max: f64,
) -> (Vec<f32>, usize, f64) {
    let layers = ((2.0 * z_max + vol.max_relief()) / step_z).ceil() as usize + 1;
    let plane = nxy * nxy;
    let lift: Vec<f64> = (0..plane)
        .map(|i| {
            vol.relief(
                x0 + (i % nxy) as f64 * step_xy,
                y0 + (i / nxy) as f64 * step_xy,
            )
        })
        .collect();
    let mut out = vec![0.0f32; plane * layers];
    for (i, &r) in lift.iter().enumerate() {
        let (x, y) = (i % nxy, i / nxy);
        let slope = |a: usize, b: usize| (lift[b] - lift[a]) / (2.0 * step_xy);
        let dx = slope(
            y * nxy + x.saturating_sub(1),
            y * nxy + (x + 1).min(nxy - 1),
        );
        let dy = slope(
            y.saturating_sub(1) * nxy + x,
            (y + 1).min(nxy - 1) * nxy + x,
        );
        // Shifting a distance field stretches it where the shift slopes; keep it a lower bound.
        let shrink = 1.0 / (1.0 + dx * dx + dy * dy).sqrt();
        for k in 0..layers {
            let z = k as f64 * step_z - z_max;
            let (from, by) = if z < 0.0 {
                (-z, 1.0)
            } else {
                ((z - r).max(0.0), shrink)
            };
            // Layer 1 of the mirrored field is z = 0.
            let at = (from / step_z + 1.0).min((nz - 1) as f64);
            let k0 = (at as usize).min(nz - 2);
            let t = at - k0 as f64;
            let a = field[k0 * plane + i] as f64;
            let b = field[(k0 + 1) * plane + i] as f64;
            out[k * plane + i] = ((a + (b - a) * t) * by) as f32;
        }
    }
    (out, layers, -z_max)
}
