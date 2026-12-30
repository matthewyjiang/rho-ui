//! GPUI uploads one texture per frame. Keep a single smaller picture in the
//! message cache and split the original into textures only in the lightbox.

use std::sync::Arc;

use gpui_kit::{Image, ImageCacheError, ImageFormat, RenderImage};
use image::{Frame, ImageBuffer, Rgba, RgbaImage};
use rho_ui_core::scaling::{self, TEXTURE};
pub(crate) use rho_ui_core::scaling::{large, reduced, FULL_PIXELS};

use super::not_drawn;

/// One temporary 256 MiB frame, as much as the whole off-screen cache.
pub(crate) const INPUT_PIXELS: u64 = 4 * FULL_PIXELS;

/// Only non-interlaced PNGs can be read a row at a time. Bound those too:
/// one row must fit in the full picture budget, and the work to inflate
/// one file must fit in a PR's worth of decoded pixels.
pub(crate) fn check_size(bytes: &[u8], width: u32, height: u32) -> Result<(), String> {
    let pixels = u64::from(width) * u64::from(height);
    let limit = if scaling::streaming_png(bytes).is_some() {
        if u64::from(width) > scaling::ROW_PIXELS {
            return Err(format!("{} pixels per row", scaling::ROW_PIXELS));
        }
        scaling::STREAM_PIXELS
    } else if bytes.starts_with(b"GIF8") {
        FULL_PIXELS
    } else {
        INPUT_PIXELS
    };
    if pixels > limit {
        return Err(format!("{limit} pixels"));
    }
    Ok(())
}

pub(super) fn png_preview(image: &Image) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
    if image.format() != ImageFormat::Png {
        return None;
    }
    let (width, height) = scaling::streaming_png(image.bytes())?;
    if !large(width, height) {
        return None;
    }
    Some(
        scaling::png_preview(image.bytes())
            .map(|mut pixels| {
                // GPUI uploads BGRA.
                for pixel in pixels.pixels_mut() {
                    pixel.0.swap(0, 2);
                }
                render(pixels)
            })
            .ok_or_else(not_drawn),
    )
}

fn render(pixels: RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![Frame::new(pixels)]))
}

fn pixels(image: &RenderImage) -> Option<ImageBuffer<Rgba<u8>, &[u8]>> {
    let size = image.size(0);
    ImageBuffer::from_raw(
        size.width.0.try_into().ok()?,
        size.height.0.try_into().ok()?,
        image.as_bytes(0)?,
    )
}

pub(super) fn preview(image: Arc<RenderImage>) -> Result<Arc<RenderImage>, ImageCacheError> {
    let pixels = pixels(&image).ok_or_else(not_drawn)?;
    let (width, height) = pixels.dimensions();
    if !large(width, height) {
        return Ok(image);
    }
    scaling::preview(&pixels).map(render).ok_or_else(not_drawn)
}

pub(crate) struct Tile {
    pub(crate) image: Arc<RenderImage>,
    pub(crate) bounds: gpui_kit::Bounds<f32>,
}

pub(super) fn tiles(image: &RenderImage) -> Option<Vec<Tile>> {
    let pixels = pixels(image)?;
    let (width, height) = pixels.dimensions();
    let (full_width, full_height) = crate::pictures::sides((width, height));
    let mut tiles = Vec::new();
    let step = usize::try_from(TEXTURE).ok()?;
    for y in (0..height).step_by(step) {
        for x in (0..width).step_by(step) {
            let tw = TEXTURE.min(width - x);
            let th = TEXTURE.min(height - y);
            let mut tile = RgbaImage::new(tw, th);
            let left = usize::try_from(x).ok()? * 4;
            let stride = usize::try_from(width).ok()? * 4;
            let rows = pixels
                .as_raw()
                .chunks_exact(stride)
                .skip(usize::try_from(y).ok()?);
            for (to, from) in tile
                .chunks_exact_mut(usize::try_from(tw).ok()? * 4)
                .zip(rows)
            {
                to.copy_from_slice(&from[left..left + to.len()]);
            }
            let (left, top) = crate::pictures::sides((x, y));
            let (tw, th) = crate::pictures::sides(tile.dimensions());
            tiles.push(Tile {
                image: render(tile),
                bounds: gpui_kit::Bounds::new(
                    gpui_kit::point(left / full_width, top / full_height),
                    gpui_kit::size(tw / full_width, th / full_height),
                ),
            });
        }
    }
    Some(tiles)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    /// Both sides of a texture boundary survive at full size, even for a
    /// picture that has to shrink to draw inline.
    #[test]
    fn a_screenshot_keeps_every_row_in_the_lightbox() {
        let mut original = RgbaImage::new(7, 5005);
        for (y, row) in original.rows_mut().enumerate() {
            let [lo, hi] = u16::try_from(y).expect("a row").to_le_bytes();
            for pixel in row {
                *pixel = Rgba([lo, hi, 0, 255]);
            }
        }
        // The first box covers three columns and two rows. Only its last pixel is opaque.
        for y in 0..2 {
            for x in 0..3 {
                original.put_pixel(x, y, Rgba([255, 0, 0, 0]));
            }
        }
        original.put_pixel(2, 1, Rgba([10, 20, 30, 255]));
        let mut bytes = Cursor::new(Vec::new());
        original
            .write_to(&mut bytes, image::ImageFormat::Png)
            .expect("a PNG");
        let png = Image::from_bytes(ImageFormat::Png, bytes.into_inner());
        let inline = png_preview(&png).expect("a large PNG").expect("a preview");
        let full = render(original);
        assert_eq!(
            pixels(&inline).expect("samples").get_pixel(0, 0).0,
            [30, 20, 10, 43]
        );
        let other = preview(Arc::clone(&full)).expect("a decoded preview");
        assert_eq!(
            pixels(&other).expect("samples").get_pixel(0, 0).0,
            [10, 20, 30, 43]
        );
        assert!(inline.size(0).height.0 <= 4096);
        let parts = tiles(&full).expect("the full image");
        let rows: Vec<_> = parts
            .iter()
            .flat_map(|tile| tile.image.as_bytes(0).expect("a tile"))
            .copied()
            .collect();
        assert_eq!(Some(rows.as_slice()), full.as_bytes(0));
    }
}
