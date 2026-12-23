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
//! at all, and [`playing`] plays a GIF while it can be seen.
//!
//! [`text_view`] shows a Markdown text whose `data:` images draw this way
//! too.

use std::{collections::HashMap, future::Future, sync::Arc, time::Duration};

use base64::Engine as _;
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::{
    canvas, AnyElement, App, Asset, Bounds, Context, Corners, ElementId, Entity, Global, Image,
    ImageCacheError, ImageFormat, ImageSource, Img, IntoElement, ObjectFit, Pixels, RenderImage,
    SharedString, SharedUri, Styled, Subscription, SvgRenderer, Task, Window,
};
use image::ImageDecoder as _;
use resvg::usvg::roxmltree;
use web_time::Instant;

use crate::{
    attachments::Preview,
    pictures::{percent_decoded, MAX_SIDE},
};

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
        cx.remove_asset::<Decoder>(&picture.image);
    }
}

/// Decodes an image as GPUI does, off the UI thread where there is another,
/// but a GIF by [`gif_frames`], which knows where a damaged one ends, and in
/// a page, a WebP by the browser. Not GPUI's `AssetLogger`, as one refused
/// on purpose is no error.
enum Decoder {}

impl Asset for Decoder {
    type Source = Arc<Image>;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(
        image: Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let svg = cx.svg_renderer();
        #[cfg(target_family = "wasm")]
        let by_browser =
            (image.format() == ImageFormat::Webp).then(|| crate::web::webp::decode(image.bytes()));
        async move {
            #[cfg(target_family = "wasm")]
            if let Some(decoded) = by_browser {
                return decoded.await;
            }
            attempt(|| decode(&image, svg))
                .unwrap_or_else(|| Err(ImageCacheError::Asset("its data doesn't decode".into())))
        }
    }
}

fn decode(image: &Image, svg: SvgRenderer) -> Result<Arc<RenderImage>, ImageCacheError> {
    if image.format() == ImageFormat::Svg && !stands_alone(image.bytes()) {
        return Err(not_drawn());
    }
    if image.format() != ImageFormat::Gif {
        #[expect(
            clippy::disallowed_methods,
            reason = "this is where images are decoded"
        )]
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

/// What `decode` gives, or `None` if it panics.
pub(crate) fn attempt<T>(decode: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(decode)).ok()
}

/// Whether anything of the image `bytes` shows: not of a GIF none of whose
/// frames decode. Other formats aren't tried.
pub(crate) fn draws(bytes: &[u8]) -> bool {
    !bytes.starts_with(b"GIF8")
        || attempt(|| gif_frames(bytes).next().is_some()).unwrap_or_default()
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

/// Kit's view of the Markdown text `state` holds. Every text goes through
/// here, as Kit would decode the `data:` images in one by itself.
pub(crate) fn text_view(state: &Entity<TextViewState>) -> TextView {
    #[expect(clippy::disallowed_methods, reason = "it draws them from in_text")]
    TextView::new(state).image_source(in_text)
}

/// [`text_view`] of the Markdown `text`, whose view Kit keeps as `id`.
pub(crate) fn markdown(id: impl Into<ElementId>, text: impl Into<SharedString>) -> TextView {
    #[expect(clippy::disallowed_methods, reason = "it draws them from in_text")]
    TextView::markdown(id, text).image_source(in_text)
}

/// An image that a text holds in the `data:` URL `url`: `None` if this app
/// doesn't draw it.
struct InText {
    /// Kept, so that no other URL is at its address meanwhile.
    _url: SharedUri,
    image: Option<Arc<Image>>,
}

/// The image at `url` in a text, for Kit to draw. One that `url` doesn't
/// hold itself fails, as GPUI has no way to fetch it here: a text's plugin
/// draws those ([`crate::pictures`]).
fn in_text(url: &SharedUri) -> ImageSource {
    let url = url.clone();
    ImageSource::from(move |window: &mut Window, cx: &mut App| {
        // Not by its content, which may be megabytes, on every frame.
        let key = ("image-in-text", url.as_ptr().addr());
        let held = window.use_keyed_state(key, cx, |_, _| InText {
            image: rho_ui_core::Image::from_data_url(&url)
                .and_then(|image| Some(Preview::of_image(&image)?.image()?.image()))
                .or_else(|| svg_in(&url)),
            _url: url.clone(),
        });
        match held.read(cx).image.clone() {
            Some(image) => show(&image, window, cx),
            None => Some(Err(not_drawn())),
        }
    })
}

/// The SVG that a `data:` URL holds, in base64 or percent-encoded.
fn svg_in(url: &str) -> Option<Arc<Image>> {
    let (header, data) = url.strip_prefix("data:image/svg+xml")?.split_once(',')?;
    let svg = if header.ends_with(";base64") {
        base64::engine::general_purpose::STANDARD
            .decode(data)
            .ok()?
    } else {
        percent_decoded(data)?.into_bytes()
    };
    Some(Arc::new(Image::from_bytes(ImageFormat::Svg, svg)))
}

/// Whether GPUI can be left to draw `svg`, as it reads any file an image in
/// one names: each must be a PNG, JPEG or GIF that `svg` holds itself. Looks
/// at the elements, as which of them GPUI draws depends on its fonts.
fn stands_alone(svg: &[u8]) -> bool {
    let Ok(svg) = std::str::from_utf8(svg) else {
        return false;
    };
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let draws = |url: &str| {
        let Some((header, data)) = url.split_once(',') else {
            return false;
        };
        // Its base64 may be broken into lines.
        let data: String = data.split_ascii_whitespace().collect();
        rho_ui_core::Image::from_data_url(&format!("{header},{data}")).is_some_and(|image| {
            image.format() != rho_ui_core::ImageFormat::Webp
                && Preview::of_image(&image).is_some_and(|preview| preview.image().is_some())
        })
    };
    roxmltree::Document::parse_with_options(svg, options).is_ok_and(|document| {
        document
            .descendants()
            .filter(|node| matches!(node.tag_name().name(), "image" | "feImage"))
            .flat_map(|node| node.attributes())
            .filter(|attribute| attribute.name() == "href")
            .all(|attribute| draws(attribute.value()))
    })
}

/// No image in a text, whatever its URL: Kit shows its alt text instead.
pub(crate) fn none_in_text(_: &SharedUri) -> ImageSource {
    ImageSource::from(|_: &mut Window, _: &mut App| Some(Err(not_drawn())))
}

fn not_drawn() -> ImageCacheError {
    ImageCacheError::Asset("not an image to draw".into())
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
    let drawn = match window.use_asset::<Decoder>(image, cx)? {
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

/// Where a GIF is as it plays, kept while its element is drawn.
#[derive(Default)]
struct Playing {
    frame: usize,
    /// When `frame` was due, unless the GIF rests.
    since: Option<Instant>,
    /// Draws it again once the next frame is due.
    next: Option<Task<()>>,
}

impl Playing {
    /// Goes on to the next frame of `image` if that is due by `now`, and
    /// gives how long the one it is at then still shows. A GIF drawn late
    /// by more than a frame goes on from there, rather than race.
    fn step(&mut self, image: &RenderImage, now: Instant) -> Duration {
        let since = *self.since.get_or_insert(now);
        let due = since + delay(image, self.frame);
        if now < due {
            return due - now;
        }
        self.frame = (self.frame + 1) % image.frame_count();
        let lasts = delay(image, self.frame);
        let since = if now < due + lasts { due } else { now };
        self.since = Some(since);
        since + lasts - now
    }

    fn rest(&mut self) {
        self.since = None;
        self.next = None;
    }
}

/// How long `frame` of `image` shows. As in browsers, a delay of 10 ms or
/// less, which many GIFs have, is 100 ms.
fn delay(image: &RenderImage, frame: usize) -> Duration {
    let delay = Duration::from(image.delay(frame));
    if delay <= Duration::from_millis(10) {
        Duration::from_millis(100)
    } else {
        delay
    }
}

/// `still`, which draws `image` from its [`source`], over the room its
/// parent gives; an animated `image` plays there instead, fitted into it.
///
/// It plays only while it shows in an active window, and not with reduced
/// motion. GPUI's `img` would draw its view at every frame of the display,
/// also while it is out of sight; this draws it when a frame is due. That
/// takes the views around it along, as GPUI draws those with any in them.
pub(crate) fn playing(image: &Arc<Image>, still: Img) -> impl IntoElement + Styled {
    let image = Arc::clone(image);
    canvas(
        move |bounds, window, cx| match show(&image, window, cx) {
            Some(Ok(drawn)) if drawn.frame_count() > 1 => {
                let key = ("playing-picture", image.id());
                let playing = window.use_keyed_state(key, cx, |_, _| Playing::default());
                Err((drawn, playing))
            }
            _ => {
                let mut still = still.size_full().into_any_element();
                still.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
                Ok(still)
            }
        },
        |bounds, picture, window, cx| match picture {
            Ok(mut still) => still.paint(window, cx),
            Err((drawn, playing)) => {
                let frame = play(&drawn, &playing, bounds, window, cx);
                let fitted = ObjectFit::Contain.get_bounds(bounds, drawn.size(frame));
                // It fails only where GPUI has no room for the picture, and
                // then as `img` does: it isn't there.
                let _ = window.paint_image(bounds, fitted, Corners::default(), drawn, frame, false);
            }
        },
    )
    .size_full()
}

/// The frame of `image` to paint at `bounds` now. Has the view drawn again
/// when the next is due, if it plays.
fn play(
    image: &RenderImage,
    playing: &Entity<Playing>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> usize {
    let reduced = cx.reduce_motion();
    let seen = window.content_mask().bounds.intersects(&bounds);
    let plays = seen && window.is_window_active() && !reduced;
    let view = window.current_view();
    let now = cx.background_executor().now();
    playing.update(cx, |playing, cx| {
        if plays {
            let wait = playing.step(image, now);
            playing.next = Some(window.spawn(cx, async move |cx| {
                cx.background_executor().timer(wait).await;
                // An error is a window that closed.
                let _ = cx.update(|_, cx| cx.notify(view));
            }));
        } else {
            playing.rest();
            if reduced {
                playing.frame = 0;
            }
        }
        playing.frame
    })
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

    /// An SVG is drawn with the PNGs it holds, and not at all with a WebP, a
    /// file or an SVG in it: in a mask, by an entity, or whatever type its
    /// URL says.
    #[test]
    fn an_svg_is_drawn_with_no_more_than_it_holds() {
        use base64::Engine as _;
        let encoded = |format: image::ImageFormat| {
            let mut bytes = std::io::Cursor::new(Vec::new());
            let image = image::RgbaImage::new(4, 4);
            image.write_to(&mut bytes, format).unwrap();
            base64::engine::general_purpose::STANDARD.encode(bytes.into_inner())
        };
        let png = format!("data:image/png;base64,{}", encoded(image::ImageFormat::Png));
        let webp = encoded(image::ImageFormat::WebP);
        let [webp, mislabelled] =
            ["webp", "png"].map(|kind| format!("data:image/{kind};base64,{webp}"));
        let svg = |inside: &str| {
            format!("<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'>{inside}</svg>")
        };
        let image = |url: &str| svg(&format!("<image href='{url}'/>"));
        for (svg, drawn) in [
            (svg("<rect width='4' height='4'/>"), true),
            (image(&png), true),
            (image(&png.replace(',', ",\n")), true),
            (image(&webp), false),
            (image(&mislabelled), false),
            (image("a.png"), false),
            (image("data:image/svg+xml,%3Csvg/%3E"), false),
            (
                svg(&format!(
                    "<mask id='m'><image href='{webp}'/></mask><text mask='url(#m)'>x</text>"
                )),
                false,
            ),
            (
                svg(&format!("<filter><feImage href='{webp}'/></filter>")),
                false,
            ),
            (
                format!(
                    "<!DOCTYPE svg [<!ENTITY i \"<image href='{webp}'/>\">]>{}",
                    svg("&i;")
                ),
                false,
            ),
        ] {
            assert_eq!(stands_alone(svg.as_bytes()), drawn, "{svg}");
        }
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

    /// Whether a picture of these `bytes` is drawn, or was.
    pub(crate) fn holds(bytes: &[u8], cx: &mut App) -> bool {
        let mut pictures = cx.default_global::<Decoded>().pictures.values();
        pictures.any(|picture| picture.image.bytes() == bytes)
    }

    /// One of the pictures counted.
    pub(crate) fn one(cx: &mut App) -> Option<Arc<Image>> {
        let pictures = cx.default_global::<Decoded>().pictures.values();
        pictures.map(|picture| Arc::clone(&picture.image)).next()
    }

    /// Whether GPUI has `image` decoded.
    pub(crate) fn is_kept(image: &Arc<Image>, cx: &App) -> bool {
        cx.has_asset::<Decoder>(image)
    }

    /// How many pictures are decoded, on screen or not.
    pub(crate) fn count(cx: &mut App) -> usize {
        let pictures = cx.default_global::<Decoded>().pictures.values();
        pictures.filter(|picture| picture.bytes.is_some()).count()
    }
}
