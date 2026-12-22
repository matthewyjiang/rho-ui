//! The pictures GPUI keeps decoded, held to [`BUDGET`].
//!
//! GPUI decodes an image the first time it draws it, four bytes a pixel and
//! every frame of an animation, and keeps that for good: a 12-megapixel
//! photo of 30 KB takes 48 MB until the app ends. So every picture from a
//! session or a pull request is drawn from [`source`], which counts where it
//! shows. One no longer drawn stays decoded while there is room, the one
//! left first going first, and decodes again when it is next drawn. One on
//! screen is never let go, so nothing drawn goes blank.
//!
//! [`near`] keeps a picture the user hasn't scrolled to from being decoded
//! at all.

use std::{collections::HashMap, future::Future, sync::Arc};

use gpui_kit::{
    canvas, AnyElement, App, Asset, AssetLogger, Bounds, Context, Entity, Global, Image,
    ImageCacheError, ImageFormat, ImageSource, IntoElement, Pixels, RenderImage, Subscription,
    Window,
};
use image::ImageDecoder as _;

use crate::pictures::MAX_SIDE;

/// The most bytes pictures may take decoded before those off screen go: five
/// photos of 4000 by 3000, at 48 MB each, or a dozen screenshots of a
/// 2880 by 1800 display. Going back to one that went costs decoding it
/// again, 0.4 to 0.8 s for such a photo in the web page.
const BUDGET: u64 = 256 << 20;

/// The decoded pictures, by their image's ID, which its bytes make: the
/// same picture in two places is one.
struct Decoded {
    pictures: HashMap<u64, Picture>,
    /// How many times a picture went off screen, to tell which did first.
    left: u64,
    /// [`BUDGET`], but in a UI test that sets its own.
    budget: u64,
}

impl Global for Decoded {}

impl Default for Decoded {
    fn default() -> Self {
        Self {
            pictures: HashMap::new(),
            left: 0,
            budget: BUDGET,
        }
    }
}

struct Picture {
    image: Arc<Image>,
    /// What it takes, once decoded.
    bytes: Option<u64>,
    /// How many places draw it.
    places: usize,
    /// [`Decoded::left`] when the last of them went.
    left: u64,
    /// Whether to let it go once they have ([`release`]).
    done: bool,
}

/// One place that draws a picture. GPUI keeps it as the state of the
/// element that does, for as long as that is drawn, also by a view that is
/// drawn again from its cache.
struct Place {
    image: u64,
    _released: Subscription,
}

impl Place {
    fn new(image: &Arc<Image>, cx: &mut Context<'_, Self>) -> Self {
        let picture = cx
            .default_global::<Decoded>()
            .pictures
            .entry(image.id())
            .or_insert_with(|| Picture {
                image: Arc::clone(image),
                bytes: None,
                places: 0,
                left: 0,
                done: false,
            });
        picture.places += 1;
        picture.done = false;
        Self {
            image: image.id(),
            _released: cx.on_release(|this, cx| this.leave(cx)),
        }
    }

    fn leave(&self, cx: &mut App) {
        let decoded = cx.default_global::<Decoded>();
        decoded.left += 1;
        if let Some(picture) = decoded.pictures.get_mut(&self.image) {
            picture.places -= 1;
            picture.left = decoded.left;
        }
        trim(cx);
    }
}

/// Lets go of the pictures off screen that are still being decoded, as
/// nobody waits for them, of those [`release`] named, and of those that
/// went off screen first until the rest fit in [`BUDGET`].
fn trim(cx: &mut App) {
    let decoded = cx.default_global::<Decoded>();
    let budget = decoded.budget;
    let mut taken: u64 = decoded.pictures.values().filter_map(|p| p.bytes).sum();
    let mut off_screen: Vec<(u64, u64, bool, Option<u64>)> = decoded
        .pictures
        .iter()
        .filter(|(_, picture)| picture.places == 0)
        .map(|(&id, picture)| (picture.left, id, picture.done, picture.bytes))
        .collect();
    off_screen.sort_unstable();
    let mut gone = Vec::new();
    for (_, id, done, bytes) in off_screen {
        if bytes.is_none() || done || taken > budget {
            taken -= bytes.unwrap_or_default();
            gone.extend(decoded.pictures.remove(&id));
        }
    }
    for picture in gone {
        cx.remove_asset::<AssetLogger<Decoder>>(&picture.image);
    }
}

/// Decodes an image as GPUI does, off the UI thread where there is another,
/// but a GIF by [`gif_frames`], which knows where a damaged one ends. Kit
/// draws `data:` images in Markdown by itself.
enum Decoder {}

impl Asset for Decoder {
    type Source = Arc<Image>;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(
        image: Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let svg = cx.svg_renderer();
        async move {
            if image.format() != ImageFormat::Gif {
                return Ok(image.to_image_data(svg)?);
            }
            let mut frames: Vec<image::Frame> = gif_frames(image.bytes()).collect();
            if frames.is_empty() {
                return Err(ImageCacheError::Asset("no frame of the GIF decodes".into()));
            }
            // GPUI draws BGRA.
            for pixel in (frames.iter_mut()).flat_map(|frame| frame.buffer_mut().pixels_mut()) {
                pixel.0.swap(0, 2);
            }
            Ok(Arc::new(RenderImage::new(frames)))
        }
    }
}

/// Whether anything of the image `bytes` shows: not of a GIF none of whose
/// frames decode. Other formats aren't tried.
pub(crate) fn draws(bytes: &[u8]) -> bool {
    !bytes.starts_with(b"GIF8") || gif_frames(bytes).next().is_some()
}

/// The frames of the GIF `bytes`, decoded one at a time. Skips one that
/// doesn't decode, as GPUI does, but ends at two in a row: where the file
/// breaks off, each next one fails too. One frame may take the memory that
/// decoding the largest image shown does: itself, the one before and their
/// sum.
pub(crate) fn gif_frames(bytes: &[u8]) -> impl Iterator<Item = image::Frame> + '_ {
    let mut limits = image::Limits::no_limits();
    limits.max_alloc = Some(3 * 4 * u64::from(MAX_SIDE).pow(2));
    image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes))
        .and_then(|mut gif| gif.set_limits(limits).map(|()| gif))
        .into_iter()
        .flat_map(image::AnimationDecoder::into_frames)
        .scan(false, |failed, frame| {
            let ends = *failed && frame.is_err();
            *failed = frame.is_err();
            (!ends).then(|| frame.ok())
        })
        .flatten()
}

/// `image` for GPUI to draw, counted while it does.
pub(crate) fn source(image: &Arc<Image>) -> ImageSource {
    let image = Arc::clone(image);
    ImageSource::from(move |window: &mut Window, cx: &mut App| show(&image, window, cx))
}

/// Counts `image` as drawn by the element being laid out or painted, and
/// gives it decoded, once it is.
fn show(
    image: &Arc<Image>,
    window: &mut Window,
    cx: &mut App,
) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
    let _: Entity<Place> = window.use_keyed_state(("decoded-picture", image.id()), cx, |_, cx| {
        Place::new(image, cx)
    });
    let drawn = match window.use_asset::<AssetLogger<Decoder>>(image, cx)? {
        Ok(drawn) => drawn,
        Err(error) => return Some(Err(error)),
    };
    let picture = cx
        .default_global::<Decoded>()
        .pictures
        .get_mut(&image.id())
        .filter(|picture| picture.bytes.is_none());
    if let Some(picture) = picture {
        picture.bytes = Some(size_of(&drawn));
        trim(cx);
    }
    Some(Ok(drawn))
}

/// Lets go of `image`, as what held it is gone: at once, or once it is off
/// screen.
pub(crate) fn release(image: &Arc<Image>, cx: &mut App) {
    let decoded = cx.default_global::<Decoded>();
    if let Some(picture) = decoded.pictures.get_mut(&image.id()) {
        picture.done = true;
    }
    trim(cx);
}

/// What `image` takes, with every frame of an animation.
fn size_of(image: &RenderImage) -> u64 {
    (0..image.frame_count())
        .filter_map(|frame| image.as_bytes(frame))
        .map(|bytes| u64::try_from(bytes.len()).unwrap_or(u64::MAX))
        .sum()
}

/// Draws `picture` over the room its parent gives, once that is within half
/// a window of the window: a message is laid out whole, with the pictures
/// far above and below what shows of it.
pub(crate) fn near(
    picture: impl FnOnce() -> AnyElement + 'static,
) -> impl IntoElement + gpui_kit::Styled {
    canvas(
        move |bounds: Bounds<Pixels>, window, cx| {
            let window_size = window.viewport_size();
            let seen = Bounds {
                origin: gpui_kit::Point::default(),
                size: window_size,
            };
            if !seen.dilate(window_size.height / 2.).intersects(&bounds) {
                return None;
            }
            let mut picture = picture();
            picture.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
            Some(picture)
        },
        |_, picture, window, cx| {
            if let Some(mut picture) = picture {
                picture.paint(window, cx);
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use gpui_kit::{AppContext as _, TestAppContext};

    use super::*;

    /// A GIF gives its frames up to where it breaks, and then ends: cut by
    /// its last byte or within its second frame, or with a code in its
    /// pixels that none can have. A frame with too few pixels is skipped.
    #[test]
    fn a_broken_gif_gives_the_frames_that_decode() {
        let whole = crate::attachments::gif(2);
        let in_the_second = usize::midpoint(crate::attachments::gif(1).len(), whole.len());
        let bad_code = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff\
            \x2c\0\0\0\0\x01\0\x01\0\0\x02\x01\x3c\0\x3b";
        // Two frames of 2 × 1, the first with one pixel.
        let short_first = b"GIF89a\x02\0\x01\0\x80\0\0\0\0\0\xff\xff\xff\
            \x2c\0\0\0\0\x02\0\x01\0\0\x02\x02\x44\x01\0\
            \x2c\0\0\0\0\x02\0\x01\0\0\x02\x02\x04\x0a\0\x3b";
        let count = |bytes: &[u8]| gif_frames(bytes).count();
        assert_eq!(
            [
                count(&whole),
                count(&whole[..whole.len() - 1]),
                count(&whole[..in_the_second]),
                count(bad_code),
                count(short_first),
            ],
            [2, 2, 1, 0, 1]
        );
    }

    /// Past the budget, the picture that left the screen first goes, not
    /// the first one shown, and none on screen.
    #[test]
    fn the_picture_out_of_sight_longest_goes_first() {
        let cx = TestAppContext::single();
        let [a, b, c, d] =
            [1, 2, 3, 4].map(|n| Arc::new(Image::from_bytes(ImageFormat::Png, vec![n])));
        // Shows `image`, which takes one byte decoded.
        let show = |image: &Arc<Image>| {
            cx.update(|cx| {
                let place = cx.new(|cx| Place::new(image, cx));
                let pictures = &mut cx.default_global::<Decoded>().pictures;
                pictures.get_mut(&image.id()).expect("it shows").bytes = Some(1);
                trim(cx);
                place
            })
        };
        let kept = |image: &Arc<Image>| {
            cx.update(|cx| {
                let pictures = &cx.default_global::<Decoded>().pictures;
                pictures.contains_key(&image.id())
            })
        };
        cx.update(|cx| test::set_budget(3, cx));
        let (first, _on_screen, third) = (show(&a), show(&b), show(&c));
        cx.update(|_| drop(third));
        cx.update(|_| drop(first));
        assert!(kept(&a) && kept(&c), "both off screen fit");
        let _fourth = show(&d);
        assert_eq!([&a, &b, &c, &d].map(kept), [true, true, false, true]);
    }
}

#[cfg(test)]
pub(crate) mod test {
    use super::*;

    /// Lets pictures take `bytes` decoded.
    pub(crate) fn set_budget(bytes: u64, cx: &mut App) {
        cx.default_global::<Decoded>().budget = bytes;
    }

    /// What the pictures decoded take, on screen or not.
    pub(crate) fn taken(cx: &mut App) -> u64 {
        let pictures = cx.default_global::<Decoded>().pictures.values();
        pictures.filter_map(|picture| picture.bytes).sum()
    }

    /// One of the pictures counted.
    pub(crate) fn one(cx: &mut App) -> Option<Arc<Image>> {
        let pictures = cx.default_global::<Decoded>().pictures.values();
        pictures.map(|picture| Arc::clone(&picture.image)).next()
    }

    /// Whether GPUI has `image` decoded.
    pub(crate) fn is_kept(image: &Arc<Image>, cx: &App) -> bool {
        cx.has_asset::<AssetLogger<Decoder>>(image)
    }

    /// How many pictures are decoded, on screen or not.
    pub(crate) fn count(cx: &mut App) -> usize {
        let pictures = cx.default_global::<Decoded>().pictures.values();
        pictures.filter(|picture| picture.bytes.is_some()).count()
    }
}
