//! The picture a video shows before it is played: its first one, small.

use gpui_kit::{BackgroundExecutor, RenderImage};
#[cfg(not(target_family = "wasm"))]
use rho_ui_media::Clip;
use std::io::Cursor;
#[cfg(not(target_family = "wasm"))]
use std::sync::Arc;

/// The largest file read for one, as it is read whole, maybe from another
/// machine: of 76 clips shared in a chat, the largest had 2.3 MB. A larger one
/// shows no picture until it is played.
pub(super) const LIMIT: usize = 16 << 20;

/// The most pixels it has either way: a tile of the Shared tab at 150% on a
/// screen of twice the pixels is under 400 wide.
const SIDE: u16 = 512;

/// The first picture of the clip `bytes`, as a PNG; `None` if this computer
/// can't play it.
pub(super) async fn of(bytes: Vec<u8>, executor: &BackgroundExecutor) -> Option<Vec<u8>> {
    #[cfg(target_family = "wasm")]
    let image = crate::web::video::still(&bytes, SIDE).await.ok()?;
    #[cfg(not(target_family = "wasm"))]
    let image = {
        let clip = rho_ui_media::still(bytes).ok()?.await.ok()?;
        let first = clip.at(0, 0).ok()??;
        executor
            .spawn(async move { convert(&clip, &first.nv12, usize::from(SIDE)) })
            .await
    };
    executor.spawn(async move { png(&image) }).await
}

/// `image`, which GPUI draws, as a file.
fn png(image: &RenderImage) -> Option<Vec<u8>> {
    let size = image.size(0);
    let count = |pixels: gpui_kit::DevicePixels| u32::try_from(pixels.0).ok();
    let mut pixels = image.as_bytes(0)?.to_vec();
    // GPUI draws BGRA.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let image = image::RgbaImage::from_raw(count(size.width)?, count(size.height)?, pixels)?;
    let mut file = Cursor::new(Vec::new());
    image.write_to(&mut file, image::ImageFormat::Png).ok()?;
    Some(file.into_inner())
}

/// For each pixel shown along a `length` when the `longest` one gets at most
/// `side`, the two stored ones around its middle: the same one twice where
/// nothing is left out.
#[cfg(not(target_family = "wasm"))]
fn fit(length: usize, longest: usize, side: usize) -> Vec<(usize, usize)> {
    let shown = (length * side.min(longest)).div_ceil(longest);
    let around = |at: usize| {
        let middle = (2 * at + 1) * length - shown;
        (middle / (2 * shown), middle.div_ceil(2 * shown))
    };
    (0..shown).map(around).collect()
}

/// The picture `nv12` of `clip`, as GPUI draws it. It has at most `side`
/// pixels either way, as the screen has no more room: a whole 1080p picture
/// takes longer than there is at 60 a second.
///
/// A single interleaved UV pair colors a 2×2 block of luma samples.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn convert(clip: &Clip, nv12: &[u8], side: usize) -> Arc<RenderImage> {
    let (width, height) = clip.dimensions();
    let (width, height) = (usize::from(width), usize::from(height));
    let fit = |length| fit(length, width.max(height), side);
    let (columns, rows) = (fit(width), fit(height));
    let count = |line: &[_]| u32::try_from(line.len()).expect("no more than stored");
    let colors = clip.colors();
    let mut pixels = image::RgbaImage::new(count(&columns), count(&rows));
    let places = rows
        .iter()
        .flat_map(|row| columns.iter().map(move |column| (column, row)));
    for ((&(left, right), &(above, below)), pixel) in places.zip(pixels.pixels_mut()) {
        let (_, chroma) = clip.stored(right, below);
        let luma = |x, y| nv12[clip.stored(x, y).0];
        // Written out: `map` over the four places took a quarter longer.
        let around = [
            luma(left, above),
            luma(right, above),
            luma(left, below),
            luma(right, below),
        ];
        let [red, green, blue] = colors.rgb(around, [nv12[chroma], nv12[chroma + 1]]);
        pixel.0 = [blue, green, red, 255];
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::fit;

    /// Whichever side is longer, a clip isn't converted larger than shown, and
    /// a small one keeps each of its pixels.
    #[test]
    fn a_picture_fits_the_screen_both_ways() {
        let (across, down) = (fit(1080, 1920, 768), fit(1920, 1920, 768));
        assert_eq!((across.len(), down.len()), (432, 768));
        assert_eq!((down[0], down[767]), ((0, 1), (1918, 1919)));
        assert_eq!(fit(3, 4, 768), [(0, 0), (1, 1), (2, 2)]);
    }
}
