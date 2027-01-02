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

mod large;
#[cfg(target_family = "wasm")]
pub(crate) use large::INPUT_PIXELS;
pub(crate) use large::{check_size, large, reduced, Tile, FULL_PIXELS};

use std::{collections::HashMap, future::Future, sync::Arc, time::Duration};

use base64::Engine as _;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::{h_flex, tooltip::Tooltip, Icon};
use gpui_kit::{
    canvas, div, img, AnyElement, App, AppContext as _, Asset, Bounds, Context, Corners, ElementId,
    Entity, Global, Image, ImageCacheError, ImageFormat, ImageSource, InteractiveElement as _,
    IntoElement, ObjectFit, ParentElement as _, Pixels, Render, RenderImage, SharedString,
    SharedUri, StatefulInteractiveElement as _, StyleRefinement, Styled as _, StyledImage as _,
    Subscription, SvgRenderer, Task, Window,
};
use image::ImageDecoder as _;
use resvg::usvg::roxmltree;
use web_time::Instant;

use crate::attachments::Preview;
use rho_ui_core::text_links::percent_decoded;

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
        let decode = original(Arc::clone(&image), cx);
        async move {
            if let Some(preview) = attempt(|| large::png_preview(&image)).ok_or_else(not_drawn)? {
                return preview;
            }
            large::preview(decode.await?)
        }
    }
}

pub(crate) fn tiles(image: Arc<Image>, cx: &mut App) -> Task<Option<Vec<Tile>>> {
    let decode = original(image, cx);
    cx.background_spawn(async move { large::tiles(decode.await.ok()?.as_ref()) })
}

fn original(
    image: Arc<Image>,
    cx: &mut App,
) -> impl Future<Output = Result<Arc<RenderImage>, ImageCacheError>> + Send + use<> {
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

fn decode(image: &Image, svg: SvgRenderer) -> Result<Arc<RenderImage>, ImageCacheError> {
    if image.format() == ImageFormat::Svg && !stands_alone(image.bytes()) {
        return Err(not_drawn());
    }
    let mut frames: Vec<_> = if image.format() == ImageFormat::Gif {
        let mut frames = gif_frames(image.bytes());
        match frames.next() {
            Some(first) if large(first.buffer().width(), first.buffer().height()) => vec![first],
            first => first.into_iter().chain(frames).collect(),
        }
    } else if image.format() == ImageFormat::Webp
        && crate::attachments::webp_dimensions(image.bytes()).is_some_and(|(w, h)| large(w, h))
    {
        let mut webp = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(image.bytes()))
            .map_err(|_| not_drawn())?;
        let orientation = webp.orientation().map_err(|_| not_drawn())?;
        let mut still = image::DynamicImage::from_decoder(webp).map_err(|_| not_drawn())?;
        still.apply_orientation(orientation);
        vec![image::Frame::new(still.into_rgba8())]
    } else {
        #[expect(
            clippy::disallowed_methods,
            reason = "this is where images are decoded"
        )]
        return Ok(image.to_image_data(svg)?);
    };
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
    limits.max_alloc = Some(3 * 4 * FULL_PIXELS);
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
    ours(TextView::new(state))
}

/// [`text_view`] of the Markdown `text`, whose view Kit keeps as `id`.
pub(crate) fn markdown(id: impl Into<ElementId>, text: impl Into<SharedString>) -> TextView {
    #[expect(clippy::disallowed_methods, reason = "it draws them from in_text")]
    ours(TextView::markdown(id, text))
}

/// `view` with what every text of ours sets.
fn ours(view: TextView) -> TextView {
    // Kit fits the box behind inline code to the font's capital height, which
    // `DejaVu Sans Mono` doesn't give: its box was a strip along the bottom.
    // With a padding set, even none, Kit fits it to the ascent and descent.
    // This can go once Kit does so itself:
    // https://github.com/longbridge/gpui-kit/issues/5236
    view.image_source(in_text)
        .inline_code_style(StyleRefinement::default().py_0())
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
    picture: impl FnOnce(&mut Window, &mut App) -> AnyElement + 'static,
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
            let mut picture = picture(window, cx);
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

/// Whether `image` turned out not to decode, where the element being laid
/// out draws it.
pub(crate) fn fails(image: &Arc<Image>, window: &mut Window, cx: &mut App) -> bool {
    matches!(show(image, window, cx), Some(Err(_)))
}

/// Laid over a tile of `image`, which GPUI leaves blank if it doesn't
/// decode: says so then.
pub(crate) fn or_broken(image: &Arc<Image>) -> impl IntoElement {
    let image = Arc::clone(image);
    near(move |window, cx| {
        if fails(&image, window, cx) {
            broken()
        } else {
            div().into_any_element()
        }
    })
    .size_full()
}

/// What shows over the room of a picture that doesn't decode.
pub(crate) fn broken() -> AnyElement {
    h_flex()
        .id("picture-broken")
        .test_support()
        .size_full()
        .justify_center()
        .tooltip(|window, cx| Tooltip::new("Can’t be previewed").build(window, cx))
        .child(Icon::new(Lucide::ImageOff))
        .into_any_element()
}

/// A GIF that plays while it can be seen: a view of its own, so that its
/// next frame has the views around it drawn again, as GPUI does, but
/// nothing that only observes them, such as the right panel.
struct Playing {
    image: Arc<RenderImage>,
    shape: Shape,
    frame: usize,
    /// When `frame` was due, unless it rests.
    since: Option<Instant>,
    /// Draws it again once the next frame is due.
    next: Option<Task<()>>,
}

impl Playing {
    /// Goes on to the next frame if that is due by `now`, and gives how long
    /// the one it is at then still shows. Drawn late by more than a frame,
    /// it goes on from there, rather than race.
    fn step(&mut self, now: Instant) -> Duration {
        let since = *self.since.get_or_insert(now);
        let due = since + self.delay();
        if now < due {
            return due - now;
        }
        self.frame = (self.frame + 1) % self.image.frame_count();
        let lasts = self.delay();
        let since = if now < due + lasts { due } else { now };
        self.since = Some(since);
        since + lasts - now
    }

    /// How long the frame it is at shows. As in browsers, a delay of 10 ms
    /// or less, which many GIFs have, is 100 ms.
    fn delay(&self) -> Duration {
        let delay = Duration::from(self.image.delay(self.frame));
        if delay <= Duration::from_millis(10) {
            Duration::from_millis(100)
        } else {
            delay
        }
    }

    /// Paints the frame due now, fitted into `bounds`. It plays only where
    /// it shows, in an active window, and not with reduced motion.
    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<'_, Self>) {
        let seen = window.content_mask().bounds.intersects(&bounds);
        if seen && window.is_window_active() && !cx.reduce_motion() {
            let wait = self.step(cx.background_executor().now());
            self.next = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                // An error is a GIF no longer drawn.
                let _ = this.update(cx, |_, cx| cx.notify());
            }));
        } else {
            self.since = None;
            self.next = None;
            if cx.reduce_motion() {
                self.frame = 0;
            }
        }
        let (image, frame) = (Arc::clone(&self.image), self.frame);
        let fitted = self.shape.fit.get_bounds(bounds, image.size(frame));
        let corners = Corners::all(self.shape.radius);
        // It fails only where GPUI has no room for the picture, and then as
        // `img` does: it isn't there.
        let _ = window.paint_image(bounds, fitted, corners, image, frame, false);
    }
}

impl Render for Playing {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let this = cx.entity();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                this.update(cx, |this, cx| this.paint(bounds, window, cx));
            },
        )
        .size_full()
    }
}

/// How a picture takes the room it is given.
pub(crate) struct Shape {
    pub(crate) fit: ObjectFit,
    /// Of the corners.
    pub(crate) radius: Pixels,
}

impl Default for Shape {
    /// All of it, with its own corners.
    fn default() -> Self {
        Self {
            fit: ObjectFit::Contain,
            radius: Pixels::ZERO,
        }
    }
}

/// `image` over the room its parent gives, in `shape`; an animated one
/// plays. One that doesn't decode shows `fallback`.
///
/// An `img` with an ID would play too, but draws its view at every frame of
/// the display, also while it is out of sight.
pub(crate) fn playing(
    image: &Arc<Image>,
    shape: Shape,
    fallback: impl Fn() -> AnyElement + 'static,
) -> impl IntoElement {
    let image = Arc::clone(image);
    canvas(
        move |bounds, window, cx| {
            let mut picture = match show(&image, window, cx) {
                Some(Ok(drawn)) if drawn.frame_count() > 1 => {
                    let key = ("playing-picture", image.id()).into();
                    kept_playing(key, drawn, shape, window, cx).into_any_element()
                }
                _ => img(source(&image))
                    .with_fallback(fallback)
                    .object_fit(shape.fit)
                    .rounded(shape.radius)
                    .size_full()
                    .into_any_element(),
            };
            picture.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
            picture
        },
        |_, mut picture, window, cx| picture.paint(window, cx),
    )
    .size_full()
}

/// The view that plays `image`, kept as `key` while it is drawn. Not by
/// `use_keyed_state`, which notifies the view around it of each frame.
fn kept_playing(
    key: ElementId,
    image: Arc<RenderImage>,
    shape: Shape,
    window: &mut Window,
    cx: &mut App,
) -> Entity<Playing> {
    window.with_global_id(key, |id, window| {
        window.with_element_state(id, |kept: Option<Entity<Playing>>, _| {
            let playing = kept.unwrap_or_else(|| {
                cx.new(|_| Playing {
                    image,
                    shape: Shape::default(),
                    frame: 0,
                    since: None,
                    next: None,
                })
            });
            playing.update(cx, |playing, _| playing.shape = shape);
            (playing.clone(), playing)
        })
    })
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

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

    /// The box behind inline code covers its letters in a font that doesn't
    /// say how tall its capitals are, as Linux's usual code font doesn't.
    #[cfg(target_os = "linux")]
    #[test]
    #[expect(clippy::disallowed_methods, reason = "the test sizes its window")]
    fn inline_code_has_a_whole_box_in_a_font_without_a_capital_height() {
        use gpui_kit::component::{ActiveTheme as _, Theme};
        use gpui_kit::{px, size, HeadlessAppContext};

        const FONT: &str = "DejaVu Sans Mono";
        struct Page;
        impl Render for Page {
            fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
                // Dots, so that no letter is taken for the box's top.
                div().p_4().child(markdown("text", "`....`"))
            }
        }

        let mut cx = HeadlessAppContext::with_platform(
            crate::ui_tests::text_system(),
            Arc::new(crate::Assets),
            crate::ui_tests::headless_renderer,
        );
        let em = cx.update(|cx| {
            gpui_kit::init(cx);
            let font = cx.text_system().resolve_font(&gpui_kit::font(FONT));
            let capitals = cx.text_system().cap_height(font, px(16.));
            assert_eq!(capitals, px(0.), "{FONT} is installed, and gives none");
            Theme::update(cx, |theme| theme.mono_font_family = FONT.into());
            cx.theme().font_size
        });
        let window = cx
            .open_window(size(px(200.), px(100.)), |_, cx| cx.new(|_| Page))
            .expect("open a window");
        cx.run_until_parked();
        let shot = cx.capture_screenshot(window.into()).expect("draw it");
        let page = shot.get_pixel(0, 0);
        let rows = shot
            .rows()
            .filter(|row| row.clone().any(|pixel| pixel != page))
            .count();
        let scale = f64::from(shot.width()) / 200.;
        let tall = f64::from(u32::try_from(rows).unwrap()) / scale;
        assert!(tall >= f64::from(em) * 0.8, "the box is {tall} px tall");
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
    use std::{cell::Cell, rc::Rc};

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

    /// Counts how often the GIFs that show from now on ask to be drawn
    /// again.
    pub(crate) fn count_redraws(cx: &mut App) -> Rc<Cell<usize>> {
        let count = Rc::new(Cell::new(0));
        let counted = Rc::clone(&count);
        cx.observe_new(move |_: &mut Playing, _, cx| {
            let counted = Rc::clone(&counted);
            cx.observe_self(move |_, _| counted.set(counted.get() + 1))
                .detach();
        })
        .detach();
        count
    }

    /// How many pictures are decoded, on screen or not.
    pub(crate) fn count(cx: &mut App) -> usize {
        let pictures = cx.default_global::<Decoded>().pictures.values();
        pictures.filter(|picture| picture.bytes.is_some()).count()
    }
}
