//! GPUI uploads one texture per frame. Keep a single smaller picture in the
//! message cache and split the original into textures only in the lightbox.

use std::{io::Cursor, sync::Arc};

use gpui_kit::{Image, ImageCacheError, ImageFormat, RenderImage};
use image::{Frame, ImageBuffer, Rgba, RgbaImage};

use super::not_drawn;

/// The smallest texture limit we support, on phone GPUs.
const TEXTURE: u32 = 4096;
/// 64 MiB of BGRA. A 2400 × 6435 screenshot takes 59 MiB, peaking at
/// 101 MiB with the decoder's RGB copy, before splitting it for upload.
pub(crate) const FULL_PIXELS: u64 = 16_777_216;
/// One temporary 256 MiB frame, as much as the whole off-screen cache.
pub(crate) const INPUT_PIXELS: u64 = 4 * FULL_PIXELS;

pub(crate) fn large(width: u32, height: u32) -> bool {
    width.max(height) > TEXTURE
}

pub(crate) fn reduced(width: u32, height: u32) -> bool {
    u64::from(width) * u64::from(height) > FULL_PIXELS
}

/// Only non-interlaced PNGs can be read a row at a time. Bound those too:
/// one row must fit in the full picture budget, and the work to inflate
/// one file must fit in a PR's worth of decoded pixels.
pub(crate) fn check_size(bytes: &[u8], width: u32, height: u32) -> Result<(), String> {
    let pixels = u64::from(width) * u64::from(height);
    let limit = if streaming(bytes) {
        if u64::from(width) > FULL_PIXELS / 2 {
            return Err(format!("{} pixels per row", FULL_PIXELS / 2));
        }
        4 * INPUT_PIXELS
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

fn streaming(bytes: &[u8]) -> bool {
    png::Decoder::new(Cursor::new(bytes))
        .read_header_info()
        .is_ok_and(|info| !info.interlaced)
}

fn scaled(value: u32, from: u32, to: u32) -> u32 {
    u32::try_from(u64::from(value) * u64::from(to) / u64::from(from))
        .expect("no larger than the destination")
}

fn fitted(width: u32, height: u32) -> (u32, u32) {
    // At 384 logical pixels a tall preview has room for a 4× display.
    let side = if reduced(width, height) {
        TEXTURE
    } else {
        TEXTURE / 2
    };
    let scale = |n| scaled(n, width.max(height), side).max(1);
    (scale(width), scale(height))
}

/// Sample the rows as they arrive instead of allocating the original.
pub(super) fn png_preview(image: &Image) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
    if image.format() != ImageFormat::Png {
        return None;
    }
    let mut decoder = png::Decoder::new(Cursor::new(image.bytes()));
    let info = decoder.read_header_info().ok()?;
    let (width, height) = (info.width, info.height);
    if info.interlaced || !large(width, height) {
        return None;
    }
    decoder.set_transformations(
        png::Transformations::ALPHA | png::Transformations::normalize_to_color8(),
    );
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    Some(
        rows(decoder, width, height)
            .map(render)
            .ok_or_else(not_drawn),
    )
}

fn rows(decoder: png::Decoder<Cursor<&[u8]>>, width: u32, height: u32) -> Option<RgbaImage> {
    let mut reader = decoder.read_info().ok()?;
    let orientation = reader
        .info()
        .exif_metadata
        .as_deref()
        .and_then(image::metadata::Orientation::from_exif_chunk);
    let channels = reader.output_color_type().0.samples();
    let preview = average(width, height, |sums| {
        let row = reader.next_row().ok()??;
        match channels {
            4 => add_row(
                sums,
                row.data()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&[red, green, blue, alpha]| [blue, green, red, alpha]),
            ),
            2 => add_row(
                sums,
                row.data()
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&[gray, alpha]| [gray, gray, gray, alpha]),
            ),
            _ => return None,
        }
        Some(())
    })?;
    if let Some(orientation) = orientation {
        let mut image = image::DynamicImage::ImageRgba8(preview);
        image.apply_orientation(orientation);
        return Some(image.into_rgba8());
    }
    Some(preview)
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
    let mut rows = pixels.rows();
    average(width, height, |sums| {
        add_row(sums, rows.next()?.map(|pixel| pixel.0));
        Some(())
    })
    .map(render)
    .ok_or_else(not_drawn)
}

#[derive(Default)]
struct Sum {
    width: usize,
    blue: u64,
    green: u64,
    red: u64,
    alpha: u64,
}

fn add_row(sums: &mut [Sum], mut pixels: impl Iterator<Item = [u8; 4]>) {
    for sum in sums {
        for [blue, green, red, alpha] in pixels.by_ref().take(sum.width) {
            let alpha = u64::from(alpha);
            sum.blue += u64::from(blue) * alpha;
            sum.green += u64::from(green) * alpha;
            sum.red += u64::from(red) * alpha;
            sum.alpha += alpha;
        }
    }
}

/// Accumulate a strip of source rows into one output row. Colors are
/// weighted by coverage so a transparent pixel can't tint a thin line.
fn average(
    width: u32,
    height: u32,
    mut read: impl FnMut(&mut [Sum]) -> Option<()>,
) -> Option<RgbaImage> {
    let (w, h) = fitted(width, height);
    let extent = |i, from, to| scaled(i + 1, from, to) - scaled(i, from, to);
    let mut sums: Vec<_> = (0..w)
        .map(|x| Sum {
            width: usize::try_from(extent(x, w, width)).expect("an image row fits in memory"),
            ..Sum::default()
        })
        .collect();
    let mut preview = RgbaImage::new(w, h);
    for (y, row) in (0..h).zip(preview.rows_mut()) {
        let rows = extent(y, h, height);
        for _ in 0..rows {
            read(&mut sums)?;
        }
        for (pixel, sum) in row.zip(&mut sums) {
            let count = u64::try_from(sum.width).ok()? * u64::from(rows);
            let mean = |value: u64, weight: u64| {
                u8::try_from((value + weight / 2) / weight).expect("the mean of bytes is a byte")
            };
            let color = |value| mean(value, sum.alpha.max(1));
            *pixel = Rgba([
                color(sum.blue),
                color(sum.green),
                color(sum.red),
                mean(sum.alpha, count),
            ]);
            *sum = Sum {
                width: sum.width,
                ..Sum::default()
            };
        }
    }
    Some(preview)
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
