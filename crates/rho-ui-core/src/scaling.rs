//! Area-averaged picture previews, with a streaming path for non-interlaced PNGs.

use std::io::Cursor;

use image::{ImageBuffer, Rgba, RgbaImage};

/// The smallest texture limit we support, on phone GPUs.
pub const TEXTURE: u32 = 4096;
/// 64 MiB of BGRA. A 2400 × 6435 screenshot takes 59 MiB, peaking at
/// 101 MiB with the decoder's RGB copy, before splitting it for upload.
pub const FULL_PIXELS: u64 = 16_777_216;
/// Maximum pixels to inflate per streamed PNG.
pub const STREAM_PIXELS: u64 = 16 * FULL_PIXELS;
/// One 16-bit RGBA row must fit in 64 MiB.
pub const ROW_PIXELS: u64 = FULL_PIXELS / 2;

/// Whether the image exceeds a single texture on either axis.
pub fn large(width: u32, height: u32) -> bool {
    width.max(height) > TEXTURE
}

/// Whether the image exceeds the full-resolution pixel budget.
pub fn reduced(width: u32, height: u32) -> bool {
    u64::from(width) * u64::from(height) > FULL_PIXELS
}

/// Only non-interlaced PNGs can be read one row at a time.
pub fn streaming_png(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    let info = decoder.read_header_info().ok()?;
    (!info.interlaced).then_some((info.width, info.height))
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
pub fn png_preview(bytes: &[u8]) -> Option<RgbaImage> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    let info = decoder.read_header_info().ok()?;
    let (width, height) = (info.width, info.height);
    if info.interlaced
        || !large(width, height)
        || u64::from(width) > ROW_PIXELS
        || u64::from(width) * u64::from(height) > STREAM_PIXELS
    {
        return None;
    }
    decoder.set_transformations(
        png::Transformations::ALPHA | png::Transformations::normalize_to_color8(),
    );
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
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
            4 => add_row(sums, row.data().as_chunks::<4>().0.iter().copied()),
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

/// Average a decoded four-channel image without changing its channel order.
pub fn preview(pixels: &ImageBuffer<Rgba<u8>, &[u8]>) -> Option<RgbaImage> {
    let (width, height) = pixels.dimensions();
    if !large(width, height) || width == 0 || height == 0 {
        return None;
    }
    let mut rows = pixels.rows();
    average(width, height, |sums| {
        add_row(sums, rows.next()?.map(|pixel| pixel.0));
        Some(())
    })
}

#[derive(Default)]
struct Sum {
    width: usize,
    red: u64,
    green: u64,
    blue: u64,
    alpha: u64,
}

fn add_row(sums: &mut [Sum], mut pixels: impl Iterator<Item = [u8; 4]>) {
    for sum in sums {
        for [red, green, blue, alpha] in pixels.by_ref().take(sum.width) {
            let alpha = u64::from(alpha);
            sum.red += u64::from(red) * alpha;
            sum.green += u64::from(green) * alpha;
            sum.blue += u64::from(blue) * alpha;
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
                color(sum.red),
                color(sum.green),
                color(sum.blue),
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
