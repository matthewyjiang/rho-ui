//! Emoji, drawn as images on Linux, in a terminal's cells and as a bot's
//! reaction. GPUI's Linux text system draws a glyph
//! from its COLR v0 layers, a bitmap or its outline (swash, in
//! `gpui_renderer_wgpu`'s `cosmic_text_system.rs`), and a COLR v1 emoji font has
//! none of them: Fedora's only emoji font, Noto Color Emoji in COLR v1,
//! draws every emoji blank. GPUI's SVG renderer (usvg) draws COLR v0 and
//! v1, and bitmap fonts too, so an emoji cell is drawn from an SVG `<text>`
//! of its grapheme, in the emoji font the renderer picks.

use std::{cell::RefCell, collections::HashMap, mem, sync::Arc};

use gpui_kit::{px, App, Bounds, Corners, Hsla, Pixels, RenderImage, Size, SvgSize, Window};

/// Whether emoji draw as images here: elsewhere the platform's text
/// system draws them in color itself.
pub(crate) const AS_IMAGES: bool = cfg!(any(target_os = "linux", target_os = "freebsd"));

/// Whether `grapheme` is an emoji, drawn apart from the row's text: a
/// character shown as emoji by default or asked to be with a variation
/// selector, or one with a skin tone; not one asked to be text.
pub(crate) fn is_emoji(grapheme: &str) -> bool {
    static PRESENTATION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^\p{Emoji_Presentation}").expect("a valid pattern")
    });
    let skin_tone = |c: char| ('\u{1f3fb}'..='\u{1f3ff}').contains(&c);
    !grapheme.is_ascii()
        && !grapheme.contains('\u{fe0e}')
        && (grapheme.contains('\u{fe0f}')
            || grapheme.chars().any(skin_tone)
            || PRESENTATION.is_match(grapheme))
}

/// The emoji fonts an image takes its emoji from, the first installed:
/// those GPUI's SVG renderer falls back to on Linux (`EMOJI_FONT_FAMILIES`
/// in `svg_renderer.rs`). Named, as the default font may have its own
/// black-and-white emoji: `DejaVu Sans` has U+2705, a check mark.
const EMOJI_FONTS: &str = "'Noto Color Emoji', 'Emoji One', 'Twitter Color Emoji', JoyPixels";

/// An emoji's grapheme, its width in cells, and its color as `0xRRGGBBAA`,
/// which a black-and-white font draws it in.
type Key = (String, u8, u32);

/// The images of the emoji on screen, at one cell size, kept from frame to
/// frame while they stay on screen. Each frame asks for its emoji between
/// [`Self::begin`] and [`Self::finish`].
#[derive(Default)]
pub(crate) struct EmojiImages {
    /// The cell size and scale factor the images are drawn at.
    drawn_at: Option<(Size<Pixels>, f32)>,
    /// The last frame's images; `None` where no font has the emoji.
    shown: HashMap<Key, Option<Arc<RenderImage>>>,
    /// This frame's, so far.
    showing: HashMap<Key, Option<Arc<RenderImage>>>,
}

impl EmojiImages {
    /// Starts a frame in cells of `cell`; the images of another size leave
    /// the window's atlas.
    pub(crate) fn begin(&mut self, cell: Size<Pixels>, window: &Window, cx: &mut App) {
        let at = (cell, window.scale_factor());
        if self.drawn_at.replace(at) != Some(at) {
            self.clear(cx);
        }
    }

    /// The image of `grapheme`, `cells` wide, in `color`: `None` where the
    /// text system draws emoji, or when nothing drew, and it draws as text.
    pub(crate) fn image(
        &mut self,
        grapheme: &str,
        cells: u8,
        color: Hsla,
        window: &Window,
        cx: &App,
    ) -> Option<Arc<RenderImage>> {
        if !AS_IMAGES {
            return None;
        }
        let cell = self.drawn_at?.0;
        let key = (grapheme.to_owned(), cells, u32::from(color.to_rgb()));
        if let Some(image) = self.showing.get(&key) {
            return image.clone();
        }
        let image = self
            .shown
            .remove(&key)
            .unwrap_or_else(|| draw(&key, cell, window, cx));
        self.showing.insert(key, image.clone());
        image
    }

    /// Ends the frame: the images it didn't ask for leave the atlas.
    pub(crate) fn finish(&mut self, cx: &mut App) {
        let gone = mem::replace(&mut self.shown, mem::take(&mut self.showing));
        for image in gone.into_values().flatten() {
            cx.drop_image(image, None);
        }
    }

    /// Takes every image out of the atlas.
    pub(crate) fn clear(&mut self, cx: &mut App) {
        let shown = self.shown.drain().chain(self.showing.drain());
        for image in shown.filter_map(|(_, image)| image) {
            cx.drop_image(image, None);
        }
    }
}

/// An emoji's image and what it was drawn for: the emoji, its side and scale
/// factor as bits, and its color.
type Kept = HashMap<(String, u32, u32, u32), Option<Arc<RenderImage>>>;

thread_local! {
    /// The images [`image`] drew. They stay, as those of the few emoji that
    /// are reacted with, at 1 rem and twice the scale, are 4 KiB each.
    static KEPT: RefCell<Kept> = RefCell::default();
}

/// The image of `emoji`, `side` wide and high: `None` when no font has it.
pub(crate) fn image(
    emoji: &str,
    side: Pixels,
    color: Hsla,
    window: &Window,
    cx: &App,
) -> Option<Arc<RenderImage>> {
    let color = u32::from(color.to_rgb());
    let (side_bits, scale) = (f32::from(side).to_bits(), window.scale_factor().to_bits());
    KEPT.with_borrow_mut(|kept| {
        let drawn = kept.entry((emoji.to_owned(), side_bits, scale, color));
        let image = drawn.or_insert_with(|| {
            let key = (emoji.to_owned(), 1, color);
            draw(&key, gpui_kit::size(side, side), window, cx)
        });
        image.clone()
    })
}

/// Draws an emoji in the middle of its cells, as big as fits, a black and
/// white one in its color; `None` when nothing drew.
#[expect(
    clippy::disallowed_methods,
    reason = "an emoji is rasterized in its cells' pixels"
)]
fn draw(
    (grapheme, cells, color): &Key,
    cell: Size<Pixels>,
    window: &Window,
    cx: &App,
) -> Option<Arc<RenderImage>> {
    let width = cell.width * f32::from(*cells) / px(1.);
    let height = cell.height / px(1.);
    // Noto Color Emoji's are 1.245 em wide (an advance of 1275 of its 1024
    // units) and its line 1.17 em tall (1200 units): 1.25 em fits both.
    let font_size = width.min(height) / 1.25;
    let (x, y) = (width / 2., height / 2.);
    let (fill, opacity) = (color >> 8, f64::from(color & 0xff) / 255.);
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}"><text x="{x}" y="{y}" font-family="{EMOJI_FONTS}" font-size="{font_size}" fill="#{fill:06x}" fill-opacity="{opacity}" text-anchor="middle" dominant-baseline="central">"##
    );
    for c in grapheme.chars() {
        match c {
            '&' => svg.push_str("&amp;"),
            '<' => svg.push_str("&lt;"),
            '>' => svg.push_str("&gt;"),
            c => svg.push(c),
        }
    }
    svg.push_str("</text></svg>");
    let renderer = cx.svg_renderer();
    let parsed = renderer.parse_svg(svg.as_bytes()).ok()?;
    let scale = SvgSize::ScaleFactor(window.scale_factor());
    let image = renderer.render_parsed(&parsed, scale).ok()?;
    let inked = image
        .as_bytes(0)
        .is_some_and(|pixels| pixels.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0));
    inked.then_some(image)
}

/// Draws `image`, from [`EmojiImages::image`], over `bounds`.
pub(crate) fn paint(image: &Arc<RenderImage>, bounds: Bounds<Pixels>, window: &mut Window) {
    let image = Arc::clone(image);
    let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
}

#[cfg(test)]
mod tests {
    use super::is_emoji;

    /// What draws as an emoji image, and what stays text.
    #[test]
    fn emoji_are_those_shown_as_emoji() {
        for emoji in [
            "\u{1f310}",                  // globe, emoji by default
            "\u{1f44d}\u{1f3fd}",         // thumbs up, a skin tone
            "\u{270c}\u{1f3fd}",          // victory hand, text by default, a skin tone
            "\u{1f469}\u{200d}\u{1f4bb}", // woman technologist, a ZWJ sequence
            "\u{1f1ef}\u{1f1f5}",         // Japan's flag
            "\u{2764}\u{fe0f}",           // heart, asked for as emoji
            "1\u{fe0f}\u{20e3}",          // keycap one
        ] {
            assert!(is_emoji(emoji), "{emoji:?} is an emoji");
        }
        for text in [
            "a",
            "\u{2764}",         // heart, text by default
            "1\u{20e3}",        // keycap without its selector
            "\u{2614}\u{fe0e}", // umbrella with rain, asked for as text
            "\u{e0b0}",         // a powerline separator
            "\u{2588}",         // a block
        ] {
            assert!(!is_emoji(text), "{text:?} is text");
        }
    }
}
