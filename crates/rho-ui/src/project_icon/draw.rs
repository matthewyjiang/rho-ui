//! A project's icon drawn for its badge: off the UI thread, as a GPUI
//! [`Asset`], at the badge's size in device pixels. An SVG reaches no file
//! or URL, and a PNG or ICO is decoded only up to [`MAX_SIDE`] pixels a
//! side.

use std::{
    future::Future,
    hash::{Hash, Hasher},
    io::Cursor,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, LazyLock, Mutex, PoisonError,
    },
};

use gpui_kit::{swap_rgba_pa_to_bgra, App, Asset, RenderImage, SharedString};
use image::{imageops::FilterType, ImageFormat, ImageReader, RgbaImage};
use regex::{Captures, Regex};
use resvg::{tiny_skia, usvg};

use super::{Format, IconFile};

/// The widest and tallest image decoded, in pixels: four times the largest
/// app icon (1024 px, Apple's). A PNG of that side decoded in 117 ms to
/// 64 MiB and shrank to a badge in 67 ms, off the UI thread. A PNG under
/// [`super::MAX_BYTES`] can say it is far larger, as one of a single color.
const MAX_SIDE: u32 = 4096;

/// The theme an icon is drawn for, which an SVG may draw differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Scheme {
    Light,
    Dark,
}

impl Scheme {
    /// As `prefers-color-scheme` names it.
    fn name(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

/// An icon drawn `side` device pixels square at most. Keyed by the file's
/// bytes, so the same icon in many badges is drawn once, and by the theme
/// only for an icon drawn differently for each.
#[derive(Clone)]
pub(crate) struct Drawing {
    file: Arc<IconFile>,
    side: u32,
    scheme: Option<Scheme>,
}

impl Drawing {
    pub(crate) fn new(file: Arc<IconFile>, side: u32, scheme: Scheme) -> Self {
        let scheme = file.themed.then_some(scheme);
        Self { file, side, scheme }
    }

    fn draw(&self) -> Result<Arc<RenderImage>, Undrawn> {
        let bytes = &self.file.bytes;
        let image = match self.file.format {
            Format::Svg => draw_svg(bytes, self.side, self.scheme),
            Format::Ico => decode_ico(bytes, self.side).map(|image| fit(&image, self.side)),
            Format::Png => decode(bytes, ImageFormat::Png).map(|image| fit(&image, self.side)),
        };
        let file = self.file.file;
        let mut pixels = image.map_err(|error| match error {
            Decode::TooLarge(width, height) => Undrawn::TooLarge(
                format!("{file} is {width}×{height} px; project icons are drawn from up to {MAX_SIDE} px a side")
                    .into(),
            ),
            Decode::Embeds(pixels) => Undrawn::TooLarge(
                format!("{file} holds images of {pixels} px in all; project icons are drawn from up to {MAX_SIDE}×{MAX_SIDE}")
                    .into(),
            ),
            Decode::Broken => Undrawn::Broken,
        })?;
        if self.file.format != Format::Svg {
            // GPUI draws BGRA.
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        }
        Ok(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
    }
}

impl Hash for Drawing {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (self.file.hash, self.side, self.scheme).hash(state);
    }
}

/// Why an icon read doesn't draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Undrawn {
    /// An image over [`MAX_SIDE`] pixels a side: its badge says so.
    TooLarge(SharedString),
    /// Not an image of its kind: its badge shows the initials, as T3
    /// Code's does.
    Broken,
}

impl Asset for Drawing {
    type Source = Self;
    type Output = Result<Arc<RenderImage>, Undrawn>;

    #[expect(
        clippy::manual_async_fn,
        reason = "the future must be 'static, which an async fn holding the App isn't"
    )]
    fn load(drawing: Self, _: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        async move { drawing.draw() }
    }
}

/// `image` scaled to fit `side` pixels square, keeping its shape.
fn fit(image: &RgbaImage, side: u32) -> RgbaImage {
    let (width, height) = image.dimensions();
    let scale = f64::from(side) / f64::from(width.max(height));
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a side of at most `side` pixels, which has no From"
    )]
    let scaled = |length: u32| ((f64::from(length) * scale).round() as u32).max(1);
    image::imageops::resize(image, scaled(width), scaled(height), FilterType::CatmullRom)
}

/// Why an image doesn't decode.
#[derive(Debug)]
enum Decode {
    /// Its width and height, over [`MAX_SIDE`].
    TooLarge(u32, u32),
    /// An SVG's images, over [`MAX_SIDE`] squared pixels in all.
    Embeds(u64),
    Broken,
}

fn decode(bytes: &[u8], format: ImageFormat) -> Result<RgbaImage, Decode> {
    // The header says the size before anything is decoded.
    let decoder = ImageReader::with_format(Cursor::new(bytes), format)
        .into_decoder()
        .map_err(|_| Decode::Broken)?;
    let (width, height) = image::ImageDecoder::dimensions(&decoder);
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(Decode::TooLarge(width, height));
    }
    image::DynamicImage::from_decoder(decoder)
        .map(image::DynamicImage::into_rgba8)
        .map_err(|_| Decode::Broken)
}

/// The length of an ICO's header, which its directory follows.
const ICO_HEADER: usize = 6;
/// The length of an entry in an ICO's directory, whose last four bytes say
/// where its image starts.
const ICO_ENTRY: usize = 16;

/// The image of the ICO `bytes` closest to `side` pixels, the larger of
/// two as close.
fn decode_ico(bytes: &[u8], side: u32) -> Result<RgbaImage, Decode> {
    let entry = closest_ico_entry(bytes, side).ok_or(Decode::Broken)?;
    // An ICO of that entry alone, which the decoder reads whatever it holds:
    // a PNG or a bitmap.
    let (directory, data) = entry;
    let mut single = vec![0, 0, 1, 0, 1, 0];
    single.extend_from_slice(&directory[..ICO_ENTRY - 4]);
    let data_at = u32::try_from(ICO_HEADER + ICO_ENTRY).unwrap_or(u32::MAX);
    single.extend_from_slice(&data_at.to_le_bytes());
    single.extend_from_slice(data);
    decode(&single, ImageFormat::Ico)
}

/// The directory entry and data of the image in ICO `bytes` closest to
/// `side` pixels.
fn closest_ico_entry(bytes: &[u8], side: u32) -> Option<(&[u8], &[u8])> {
    let u16_at = |at: usize| Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    if u16_at(0)? != 0 || u16_at(2)? != 1 {
        return None;
    }
    (0..usize::from(u16_at(4)?))
        .filter_map(|ix| {
            let at = ICO_HEADER + ICO_ENTRY * ix;
            let directory = bytes.get(at..at + ICO_ENTRY)?;
            // A side of 0 is 256 pixels or more.
            let entry_side = |byte: u8| if byte == 0 { 256 } else { u32::from(byte) };
            let entry = entry_side(directory[0]).max(entry_side(directory[1]));
            let length = usize::try_from(u32_at(at + 8)?).ok()?;
            let offset = usize::try_from(u32_at(at + 12)?).ok()?;
            let data = bytes.get(offset..offset.checked_add(length)?)?;
            Some((entry, directory, data))
        })
        .min_by_key(|&(entry, _, _)| (entry.abs_diff(side), std::cmp::Reverse(entry)))
        .map(|(_, directory, data)| (directory, data))
}

/// The fonts an SVG's text may use: this machine's, loaded once, in 9 ms
/// for 455 faces.
static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
    let mut fonts = usvg::fontdb::Database::new();
    fonts.load_system_fonts();
    Arc::new(fonts)
});

/// Held while an SVG is parsed and drawn, so only one is at a time: usvg
/// stops a document at a million elements, which a 2 KB file of nested
/// `<use>`s reaches after 99 ms and 177 MB.
static ONE_SVG: Mutex<()> = Mutex::new(());

/// The SVG `bytes` drawn to fit `side` pixels square, in BGRA, as `scheme`
/// shows it if it has `prefers-color-scheme` styles, reaching no file or
/// URL: GPUI's own SVG renderer draws any image file an `<image>` names,
/// from this machine.
fn draw_svg(bytes: &[u8], side: u32, scheme: Option<Scheme>) -> Result<RgbaImage, Decode> {
    let svg = std::str::from_utf8(bytes).map_err(|_| Decode::Broken)?;
    let svg = match scheme {
        Some(scheme) => for_scheme(svg, scheme.name()),
        None => svg.to_owned(),
    };
    let _one = ONE_SVG.lock().unwrap_or_else(PoisonError::into_inner);
    let webp = Arc::default();
    let tree = usvg::Tree::from_str(&svg, &svg_options(&webp)).map_err(|_| Decode::Broken)?;
    if webp.load(Ordering::Relaxed) {
        return Err(Decode::Broken);
    }
    // resvg decodes each image as it draws it, at full size, however small
    // it is drawn and however many times a `<use>` repeats it.
    let pixels = embedded_pixels(tree.root()).ok_or(Decode::Broken)?;
    if pixels > u64::from(MAX_SIDE).pow(2) {
        return Err(Decode::Embeds(pixels));
    }
    let natural = tree.size();
    let scale = f64::from(side) / f64::from(natural.width().max(natural.height()));
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a side of at most `side` pixels, which has no From"
    )]
    let scaled = |length: f32| ((f64::from(length) * scale).round() as u32).max(1);
    let mut pixmap = tiny_skia::Pixmap::new(scaled(natural.width()), scaled(natural.height()))
        .ok_or(Decode::Broken)?;
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a scale of a few pixels per unit, which has no From"
    )]
    let scale = scale as f32;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let (width, height) = (pixmap.width(), pixmap.height());
    let mut pixels = pixmap.take();
    // As GPUI's own SVG renderer does: tiny-skia's alpha is premultiplied.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        swap_rgba_pa_to_bgra(pixel);
    }
    RgbaImage::from_raw(width, height, pixels).ok_or(Decode::Broken)
}

/// How an icon's SVG is parsed: with this machine's fonts, and only the
/// images it holds in `data:` URLs. `webp` becomes true if one is a WebP,
/// which is left out.
fn svg_options(webp: &Arc<AtomicBool>) -> usvg::Options<'static> {
    let webp = Arc::clone(webp);
    usvg::Options {
        fontdb: FONTS.clone(),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(move |_, data, _| embedded_raster(data, &webp)),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    }
}

/// The image a `data:` URL in an SVG holds, if a PNG, JPEG or GIF whatever
/// its MIME type says: never an SVG, whose parse would get a million
/// elements of its own.
#[expect(clippy::rc_buffer, reason = "usvg's ImageKind holds one")]
fn embedded_raster(data: Arc<Vec<u8>>, webp: &AtomicBool) -> Option<usvg::ImageKind> {
    match image::guess_format(&data).ok()? {
        ImageFormat::Png => Some(usvg::ImageKind::PNG(data)),
        ImageFormat::Jpeg => Some(usvg::ImageKind::JPEG(data)),
        ImageFormat::Gif => Some(usvg::ImageKind::GIF(data)),
        ImageFormat::WebP => {
            webp.store(true, Ordering::Relaxed);
            None
        }
        _ => None,
    }
}

/// The pixels of every image `group` draws, each `<use>` of one counted
/// again, by their headers; `None` if one has no header to read.
fn embedded_pixels(group: &usvg::Group) -> Option<u64> {
    let mut total = 0_u64;
    for node in group.children() {
        if let usvg::Node::Image(image) = node {
            let data = match image.kind() {
                usvg::ImageKind::PNG(data)
                | usvg::ImageKind::JPEG(data)
                | usvg::ImageKind::GIF(data) => data,
                usvg::ImageKind::WEBP(_) | usvg::ImageKind::SVG(_) => return None,
            };
            let (width, height) = ImageReader::new(Cursor::new(&data[..]))
                .with_guessed_format()
                .ok()?
                .into_dimensions()
                .ok()?;
            total = total.saturating_add(u64::from(width) * u64::from(height));
        }
        let mut within = Some(0_u64);
        node.subroots(|root| {
            within = within
                .zip(embedded_pixels(root))
                .map(|(sum, pixels)| sum.saturating_add(pixels));
        });
        total = total.saturating_add(within?);
        if let usvg::Node::Group(inner) = node {
            total = total.saturating_add(embedded_pixels(inner)?);
        }
    }
    Some(total)
}

/// `svg` with its `prefers-color-scheme` styles resolved for `scheme`,
/// `light` or `dark`, as T3 Code's mobile app does
/// (`projectFaviconColorScheme.ts`): usvg ignores `@media`, so it drew
/// neither theme's rules. A `<style>` for the other scheme goes, and one
/// for this scheme stays without its `media`; in each style, an `@media`
/// block for this scheme stays without its condition, and one for the
/// other goes.
fn for_scheme(svg: &str, scheme: &str) -> String {
    static STYLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)<!--.*?-->|(<style\b[^>]*>)(.*?)(</style>)").expect("a valid pattern")
    });
    static MEDIA_ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\s+media\s*=\s*(?:"([^"]*)"|'([^']*)')"#).expect("a valid pattern")
    });
    static SCHEME_CONDITION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^\(\s*prefers-color-scheme\s*:\s*(light|dark)\s*\)$")
            .expect("a valid pattern")
    });
    static CSS_COMMENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)/\*.*?\*/").expect("a valid pattern"));
    STYLE
        .replace_all(svg, |captures: &Captures<'_>| {
            let (Some(open), Some(css), Some(close)) =
                (captures.get(1), captures.get(2), captures.get(3))
            else {
                // A comment.
                return captures[0].to_owned();
            };
            let mut open = open.as_str().to_owned();
            if let Some(media) = MEDIA_ATTRIBUTE.captures(&open) {
                let condition = media
                    .get(1)
                    .or(media.get(2))
                    .map_or("", |m| m.as_str().trim());
                if !condition.is_empty() {
                    let Some(wanted) = SCHEME_CONDITION.captures(condition) else {
                        return captures[0].to_owned();
                    };
                    if !wanted[1].eq_ignore_ascii_case(scheme) {
                        return String::new();
                    }
                    open = MEDIA_ATTRIBUTE.replace(&open, "").into_owned();
                }
            }
            let css = scheme_blocks(&CSS_COMMENT.replace_all(css.as_str(), ""), scheme);
            format!("{open}{css}{}", close.as_str())
        })
        .into_owned()
}

/// `css` with each `@media (prefers-color-scheme: …) { … }` block
/// replaced by its body for `scheme`, and dropped for the other.
fn scheme_blocks(css: &str, scheme: &str) -> String {
    static OPENING: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)@media\s*\(\s*prefers-color-scheme\s*:\s*(light|dark)\s*\)\s*\{")
            .expect("a valid pattern")
    });
    let mut result = String::with_capacity(css.len());
    let mut cursor = 0;
    for opening in OPENING.captures_iter(css) {
        let whole = opening.get(0).expect("the whole match");
        if whole.start() < cursor {
            continue;
        }
        let Some(body_end) = matching_brace(css, whole.end()) else {
            break;
        };
        result.push_str(&css[cursor..whole.start()]);
        if opening[1].eq_ignore_ascii_case(scheme) {
            result.push_str(&css[whole.end()..body_end]);
        }
        cursor = body_end + 1;
    }
    result.push_str(&css[cursor..]);
    result
}

/// Where the `}` closing a block whose body starts at `from` is.
fn matching_brace(css: &str, from: usize) -> Option<usize> {
    let mut depth = 1_u32;
    for (at, byte) in css.bytes().enumerate().skip(from) {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;

    /// A `data:` URL of the PNG `bytes`.
    fn png_url(bytes: &[u8]) -> String {
        bytes
            .iter()
            .fold("data:image/png,".to_owned(), |mut url, byte| {
                let _ = write!(url, "%{byte:02X}");
                url
            })
    }

    /// An SVG's `prefers-color-scheme` styles, which usvg ignores, are
    /// resolved for the theme, in a `<style media>` and in `@media`
    /// blocks, nested rules and comments included; other styles stay.
    #[test]
    fn an_svgs_color_scheme_styles_follow_the_theme() {
        let svg = r#"<svg><!-- <style media="(prefers-color-scheme: dark)"> --><style>.a{fill:red} /* } */ @media (prefers-color-scheme: dark) { .a{fill:blue} @supports (x:y) { .b{} } } @media print { .c{} }</style><style media="(prefers-color-scheme: light)">.d{}</style><style media='print'>.e{}</style></svg>"#;
        assert_eq!(
            for_scheme(svg, "dark"),
            r#"<svg><!-- <style media="(prefers-color-scheme: dark)"> --><style>.a{fill:red}   .a{fill:blue} @supports (x:y) { .b{} }  @media print { .c{} }</style><style media='print'>.e{}</style></svg>"#
        );
        assert_eq!(
            for_scheme(svg, "light"),
            r#"<svg><!-- <style media="(prefers-color-scheme: dark)"> --><style>.a{fill:red}   @media print { .c{} }</style><style>.d{}</style><style media='print'>.e{}</style></svg>"#
        );
    }

    /// An SVG draws an image it holds, but not a file it names: GPUI's own
    /// SVG renderer reads one from this machine, whatever the repository.
    #[test]
    fn an_svg_draws_no_file_it_names() {
        let mut red = Vec::new();
        RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut Cursor::new(&mut red), ImageFormat::Png)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("red.png");
        std::fs::write(&path, &red).unwrap();
        let data = png_url(&red);
        for (href, drawn) in [(path.display().to_string(), false), (data, true)] {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="4" height="4"><image width="4" height="4" xlink:href="{href}"/></svg>"#
            );
            let image = draw_svg(svg.as_bytes(), 8, None).unwrap();
            assert_eq!(image.get_pixel(4, 4).0[3] > 0, drawn, "{href}");
        }
    }

    /// An SVG's images count every `<use>` of one, as resvg decodes each
    /// again, and an SVG in one isn't parsed, so its elements don't add to
    /// the million usvg allows.
    #[test]
    fn an_svgs_images_count_each_use_and_hold_no_svg() {
        let mut png = Vec::new();
        RgbaImage::new(16, 8)
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        let png = png_url(&png);
        let nested = "%3Csvg xmlns='http://www.w3.org/2000/svg' width='4' height='4'%3E%3Crect width='4' height='4'/%3E%3C/svg%3E";
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="4" height="4"><image id="png" width="4" height="4" xlink:href="{png}"/><use xlink:href="#png"/><use xlink:href="#png"/><image width="4" height="4" xlink:href="data:image/svg+xml,{nested}"/></svg>"##
        );
        let tree = usvg::Tree::from_str(&svg, &svg_options(&Arc::default())).unwrap();
        assert_eq!(embedded_pixels(tree.root()), Some(3 * 16 * 8));
    }

    /// An SVG with a WebP in it isn't drawn, whatever type its URL says and
    /// wherever in the SVG it is; one with a PNG there is.
    #[test]
    fn an_svg_with_a_webp_is_not_drawn() {
        for (format, drawn) in [(ImageFormat::Png, true), (ImageFormat::WebP, false)] {
            let mut image = Vec::new();
            RgbaImage::new(4, 4)
                .write_to(&mut Cursor::new(&mut image), format)
                .unwrap();
            let href = png_url(&image);
            let image = format!(r#"<image width="4" height="4" href="{href}"/>"#);
            for held in [
                image.clone(),
                format!(
                    r#"<pattern id="p" width="1" height="1">{image}</pattern><path fill="url(#p)" d="M0 0h4v4z"/>"#
                ),
                format!(
                    r#"<filter id="f"><feImage href="{href}"/></filter><path filter="url(#f)" d="M0 0h4v4z"/>"#
                ),
            ] {
                let svg = format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4">{held}</svg>"#
                );
                assert_eq!(draw_svg(svg.as_bytes(), 8, None).is_ok(), drawn, "{svg}");
            }
        }
    }

    /// An ICO draws its image closest to the badge's size, the larger of
    /// two as close; a side of 0 in its directory is 256.
    #[test]
    fn an_ico_draws_its_image_closest_to_the_badge() {
        let sides = [16_u8, 32, 0];
        let mut ico = vec![0, 0, 1, 0, 3, 0];
        let data_at = 6 + 16 * sides.len();
        for (ix, &side) in sides.iter().enumerate() {
            let offset = u32::try_from(data_at + ix).unwrap();
            ico.extend_from_slice(&[side, side, 0, 0, 1, 0, 32, 0]);
            ico.extend_from_slice(&1_u32.to_le_bytes());
            ico.extend_from_slice(&offset.to_le_bytes());
        }
        ico.extend_from_slice(&[16, 32, 0]);
        for (badge, chosen) in [(8, 16), (24, 32), (56, 32), (144, 0), (200, 0)] {
            let (_, data) = closest_ico_entry(&ico, badge).unwrap();
            assert_eq!(data, [chosen], "a badge of {badge} px");
        }
    }

    /// An image over the side it is decoded up to says so, for the badge's
    /// tooltip, rather than decoding.
    #[test]
    fn an_image_too_large_to_decode_says_so() {
        let mut png = Vec::new();
        RgbaImage::new(MAX_SIDE + 1, 1)
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        let file = Arc::new(IconFile::new(
            "favicon.png",
            crate::project_icon::Stamp::default(),
            png,
        ));
        let drawing = Drawing::new(file, 56, Scheme::Light);
        assert!(matches!(drawing.draw(), Err(Undrawn::TooLarge(_))));
    }
}
