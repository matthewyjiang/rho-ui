//! The paint map: a v2 definition's features and mouth, drawn once from the front, which the 3D
//! materials project onto the body along z.

use crate::flat::paint_loops_on_pixmap;
use bot_mascot_core::SurfacePaint;
use tiny_skia::{Pixmap, Transform};

/// Edge in pixels of each half: the front on the left, the back on the right, both as seen from the
/// front and covering the `0 0 100 100` viewBox.
pub const PAINT_SIZE: u32 = 512;

/// Premultiplied RGBA8, `2 * PAINT_SIZE` wide, row-major from the top.
pub fn paint_map(paint: &SurfacePaint) -> Vec<u8> {
    let mut pixmap = Pixmap::new(2 * PAINT_SIZE, PAINT_SIZE).expect("valid pixmap size");
    let scale = PAINT_SIZE as f32 / 100.0;
    for (layers, x) in [(&paint.layers, 0.0), (&paint.back, PAINT_SIZE as f32)] {
        let tf = Transform::from_scale(scale, scale).post_translate(x, 0.0);
        for (fill, loops) in layers {
            paint_loops_on_pixmap(&mut pixmap, loops, fill, tf);
        }
    }
    pixmap.take()
}

/// Mip level of the paint map for a render at `units` viewBox units per pixel.
pub(crate) fn paint_lod(units: f64) -> f32 {
    (units * PAINT_SIZE as f64 / 100.0).log2().max(0.0) as f32
}
