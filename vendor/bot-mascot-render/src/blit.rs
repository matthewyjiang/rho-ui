use tiny_skia::{Pixmap, Transform};

/// Bilinear, pad-edged, source-over blit of a square premultiplied RGBA image under an affine
/// transform, matching tiny-skia's `draw_pixmap` (non-AA rect, pixel-centre sampling).
pub fn blit_bilinear(dst: &mut Pixmap, src: &[u8], size: u32, tf: Transform) {
    let n = size as usize;
    if n == 0 || src.len() < n * n * 4 {
        return;
    }
    let Some(inv) = tf.invert() else {
        return;
    };
    let (dw, dh) = (dst.width() as i64, dst.height() as i64);
    let s = size as f32;
    let corners = [(0.0, 0.0), (s, 0.0), (0.0, s), (s, s)]
        .map(|(x, y)| (tf.sx * x + tf.kx * y + tf.tx, tf.ky * x + tf.sy * y + tf.ty));
    let min_x = corners.iter().map(|c| c.0).fold(f32::INFINITY, f32::min);
    let max_x = corners
        .iter()
        .map(|c| c.0)
        .fold(f32::NEG_INFINITY, f32::max);
    let min_y = corners.iter().map(|c| c.1).fold(f32::INFINITY, f32::min);
    let max_y = corners
        .iter()
        .map(|c| c.1)
        .fold(f32::NEG_INFINITY, f32::max);
    if !(min_x.is_finite() && max_x.is_finite() && min_y.is_finite() && max_y.is_finite()) {
        return;
    }
    let x0 = (min_x.floor() as i64).clamp(0, dw);
    let x1 = (max_x.ceil() as i64).clamp(0, dw);
    let y0 = (min_y.floor() as i64).clamp(0, dh);
    let y1 = (max_y.ceil() as i64).clamp(0, dh);
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    let max_i = n as i32 - 1;
    let stride = dw as usize * 4;
    let out = dst.data_mut();
    for py in y0..y1 {
        let cy = py as f32 + 0.5;
        let cx = x0 as f32 + 0.5;
        let mut u = inv.sx * cx + inv.kx * cy + inv.tx;
        let mut v = inv.ky * cx + inv.sy * cy + inv.ty;
        let row = &mut out[py as usize * stride..(py as usize + 1) * stride];
        for px in x0..x1 {
            if u >= 0.0 && u < s && v >= 0.0 && v < s {
                let fx = u - 0.5;
                let fy = v - 0.5;
                let ix = fx.floor();
                let iy = fy.floor();
                let tx = fx - ix;
                let ty = fy - iy;
                let ix = ix as i32;
                let iy = iy as i32;
                let xa = ix.clamp(0, max_i) as usize;
                let xb = (ix + 1).clamp(0, max_i) as usize;
                let ya = iy.clamp(0, max_i) as usize * n;
                let yb = (iy + 1).clamp(0, max_i) as usize * n;
                let (a, b, c, d) = ((ya + xa) * 4, (ya + xb) * 4, (yb + xa) * 4, (yb + xb) * 4);
                if (src[a + 3] | src[b + 3] | src[c + 3] | src[d + 3]) != 0 {
                    let wa = (1.0 - tx) * (1.0 - ty);
                    let wb = tx * (1.0 - ty);
                    let wc = (1.0 - tx) * ty;
                    let wd = tx * ty;
                    let mut px_rgba = [0.0f32; 4];
                    for (k, out) in px_rgba.iter_mut().enumerate() {
                        *out = src[a + k] as f32 * wa
                            + src[b + k] as f32 * wb
                            + src[c + k] as f32 * wc
                            + src[d + k] as f32 * wd;
                    }
                    let sa = px_rgba[3] * (1.0 / 255.0);
                    let o = px as usize * 4;
                    let dp = &mut row[o..o + 4];
                    if sa >= 1.0 - 0.5 / 255.0 {
                        for k in 0..4 {
                            dp[k] = (px_rgba[k] + 0.5).min(255.0) as u8;
                        }
                    } else {
                        let keep = 1.0 - sa;
                        for k in 0..4 {
                            dp[k] = (px_rgba[k] + dp[k] as f32 * keep + 0.5).min(255.0) as u8;
                        }
                    }
                }
            }
            u += inv.sx;
            v += inv.ky;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::{FilterQuality, PixmapPaint, PixmapRef};

    fn sample_src(n: u32) -> Vec<u8> {
        let mut v = vec![0u8; (n * n * 4) as usize];
        let c = n as f32 / 2.0;
        for y in 0..n {
            for x in 0..n {
                let d = ((x as f32 - c).hypot(y as f32 - c) / c).min(1.0);
                let a = ((1.0 - d) * 1.6).min(1.0);
                let i = ((y * n + x) * 4) as usize;
                let a8 = (a * 255.0).round();
                v[i] = (a8 * (x as f32 / n as f32)).round() as u8;
                v[i + 1] = (a8 * 0.5).round() as u8;
                v[i + 2] = (a8 * (y as f32 / n as f32)).round() as u8;
                v[i + 3] = a8 as u8;
            }
        }
        v
    }

    #[test]
    fn matches_tiny_skia_draw_pixmap() {
        let n = 97;
        let src = sample_src(n);
        let tfs = [
            Transform::from_row(1.0, 0.0, 0.0, 1.0, 10.3, 7.8),
            Transform::from_row(2.31, 0.0, 0.0, 2.31, -12.0, 4.4),
            Transform::from_row(0.6, 0.0, 0.0, 0.6, 40.0, 33.0),
            Transform::from_row(1.9, 0.21, -0.21, 1.9, 30.0, -8.0),
        ];
        for tf in tfs {
            let mut reference = Pixmap::new(200, 200).unwrap();
            reference.fill(tiny_skia::Color::from_rgba8(30, 60, 90, 128));
            let mut ours = reference.clone();
            reference.draw_pixmap(
                0,
                0,
                PixmapRef::from_bytes(&src, n, n).unwrap(),
                &PixmapPaint {
                    quality: FilterQuality::Bilinear,
                    ..Default::default()
                },
                tf,
                None,
            );
            blit_bilinear(&mut ours, &src, n, tf);
            let mut worst = 0;
            let mut off = 0;
            for (a, b) in reference
                .data()
                .chunks_exact(4)
                .zip(ours.data().chunks_exact(4))
            {
                let d = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
                worst = worst.max(d);
                if d > 2 {
                    off += 1;
                }
            }
            // Only rect-edge pixels may disagree (sub-pixel inclusion rule).
            assert!(
                worst <= 3 && off <= n as usize * 2,
                "{tf:?}: {off} pixels differ by >2 (worst {worst})"
            );
        }
    }
}
