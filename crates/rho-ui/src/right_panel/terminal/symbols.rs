//! Nerd Font symbols, drawn whatever the code font, as Ghostty draws them.
//! An icon the code font lacks comes from [`SYMBOLS_FONT`], sized to its
//! cell; powerline separators are drawn as shapes that fill their cell, so
//! they meet the cells beside them in any font.
//!
//! Icons are drawn cell by cell rather than through GPUI's `Font::fallbacks`:
//! fallbacks would draw them at the code font's size, not fitted to the
//! cell, and would take every other glyph the code font lacks from
//! [`SYMBOLS_FONT`] too.

use gpui_kit::{
    point, px, App, Bounds, Font, GlyphId, Hsla, PathBuilder, Pixels, Point, SharedString,
    TextAlign, TextRun, Window,
};

/// The font icons the code font lacks come from: a patched mono font,
/// whose icons Nerd Fonts fitted to its cell. Not Symbols Nerd Font Mono,
/// which has every icon alone, as on Linux GPUI takes no font without an
/// `m`, where it measures a cell (`can_be_primary` in `gpui-fast-wgpu`'s
/// `cosmic_text_system.rs`).
pub(crate) const SYMBOLS_FONT: &str = "JetBrainsMono Nerd Font Mono";

/// [`SYMBOLS_FONT`]'s file, from Nerd Fonts v3.5.1 unchanged: every icon
/// Nerd Fonts has. Its README lists each icon set's license. A browser
/// does without: the page's default code font is a Nerd Font already.
#[cfg(not(target_family = "wasm"))]
const SYMBOLS_FONT_FILE: &[u8] =
    include_bytes!("../../../vendor/nerd-font/JetBrainsMonoNerdFontMono-Regular.ttf");

/// Gives GPUI [`SYMBOLS_FONT`], which no system has by default.
#[cfg(not(target_family = "wasm"))]
#[expect(clippy::print_stderr, reason = "the desktop app has no log")]
pub(crate) fn add_symbols_font(cx: &App) {
    let font = std::borrow::Cow::Borrowed(SYMBOLS_FONT_FILE);
    if let Err(error) = cx.text_system().add_fonts(vec![font]) {
        eprintln!("rho-ui: the terminal's Nerd Font symbols didn't load: {error}");
    }
}

/// A cell drawn apart from its row's text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Symbol {
    /// A Private Use Area character the code font has no glyph for, from
    /// [`SYMBOLS_FONT`].
    Icon(char),
    /// A powerline separator, U+E0B0 to U+E0BF, in any font.
    Separator(char, Shape),
}

impl Symbol {
    /// How `grapheme` draws, unless as text: `has_glyph` says whether the
    /// code font has a character, and is asked only of private ones.
    pub(super) fn of(grapheme: &str, has_glyph: impl FnOnce(char) -> bool) -> Option<Self> {
        let mut chars = grapheme.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return None;
        };
        if let Some(shape) = shape(c) {
            Some(Self::Separator(c, shape))
        } else if is_private_use(c) && !has_glyph(c) {
            Some(Self::Icon(c))
        } else {
            None
        }
    }

    #[cfg(test)]
    pub(super) fn char(self) -> char {
        match self {
            Self::Icon(c) | Self::Separator(c, _) => c,
        }
    }

    /// Draws the symbol in `cell`, an icon in `icons`.
    pub(super) fn paint(
        self,
        cell: Bounds<Pixels>,
        color: Hsla,
        icons: &IconFont,
        window: &mut Window,
        cx: &mut App,
    ) {
        match self {
            Self::Icon(icon) => icons.paint(icon, cell, color, window, cx),
            Self::Separator(_, shape) => shape.paint(cell, color, window),
        }
    }
}

/// Whether `font` draws `c` itself, for [`Symbol::of`]. One it can't measure
/// it lacks, and isn't shaped, as GPUI reports what shaping finds in no font
/// (`App::on_missing_glyphs`). Any other is shaped, to see that it stays in
/// `font` and has a glyph: Windows measures any character, with `.notdef`'s
/// width (`glyph_for_char` in `gpui-fast-windows`'s `direct_write.rs`).
pub(super) fn has_glyph(font: &Font, size: Pixels, c: char, window: &Window) -> bool {
    let text_system = window.text_system();
    let font_id = text_system.resolve_font(font);
    if text_system.advance(font_id, size, c).is_err() {
        return false;
    }
    let run = TextRun {
        len: c.len_utf8(),
        font: font.clone(),
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let layout = text_system.layout_line(c.encode_utf8(&mut [0; 4]), size, &[run], None);
    layout.runs.first().is_some_and(|run| {
        run.font_id == font_id
            && run
                .glyphs
                .first()
                .is_some_and(|glyph| glyph.id != GlyphId(0))
    })
}

/// Whether `c` is in one of Unicode's Private Use Areas, where Nerd Fonts
/// puts its icons.
fn is_private_use(c: char) -> bool {
    matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{ffffd}' | '\u{100000}'..='\u{10fffd}')
}

/// [`SYMBOLS_FONT`] at the size whose cell is as wide as the terminal's,
/// measured once a frame.
pub(super) struct IconFont {
    font: Font,
    size: Pixels,
}

impl IconFont {
    #[expect(
        clippy::disallowed_methods,
        reason = "a font is measured at 1 px to size it to the cell"
    )]
    pub(super) fn new(cell_width: Pixels, window: &Window) -> Self {
        let font = gpui_kit::font(SYMBOLS_FONT);
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&font);
        let size = text_system
            .advance(font_id, px(1.), 'm')
            .map_or(cell_width, |m| px(cell_width / m.width));
        Self { font, size }
    }

    /// Draws `icon` in the middle of `cell`.
    fn paint(
        &self,
        icon: char,
        cell: Bounds<Pixels>,
        color: Hsla,
        window: &mut Window,
        cx: &mut App,
    ) {
        let text = SharedString::from(icon.to_string());
        let run = TextRun {
            len: text.len(),
            font: self.font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window
            .text_system()
            .shape_line(text, self.size, &[run], None);
        let origin = point(
            cell.left() + (cell.size.width - shaped.width) / 2.,
            cell.top(),
        );
        let _ = shaped.paint(origin, cell.size.height, TextAlign::Left, None, window, cx);
    }
}

/// A powerline separator's shape, filled or as a thin line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shape {
    outline: Outline,
    filled: bool,
}

/// A [`Shape`]'s outline, in a cell one unit square, `y` down.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Outline {
    /// Through these points, closed when filled.
    Polygon(&'static [(f32, f32)]),
    /// Half an ellipse, its flat side along this edge of the cell.
    Half(Edge),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    Left,
    Right,
}

const RIGHT_TRIANGLE: &[(f32, f32)] = &[(0., 0.), (1., 0.5), (0., 1.)];
const LEFT_TRIANGLE: &[(f32, f32)] = &[(1., 0.), (0., 0.5), (1., 1.)];
const BACKSLASH: &[(f32, f32)] = &[(0., 0.), (1., 1.)];
const SLASH: &[(f32, f32)] = &[(0., 1.), (1., 0.)];

/// The shape of powerline separator `c`, as Nerd Fonts names them.
fn shape(c: char) -> Option<Shape> {
    let (outline, filled) = match c {
        '\u{e0b0}' => (Outline::Polygon(RIGHT_TRIANGLE), true),
        '\u{e0b1}' => (Outline::Polygon(RIGHT_TRIANGLE), false),
        '\u{e0b2}' => (Outline::Polygon(LEFT_TRIANGLE), true),
        '\u{e0b3}' => (Outline::Polygon(LEFT_TRIANGLE), false),
        '\u{e0b4}' => (Outline::Half(Edge::Left), true),
        '\u{e0b5}' => (Outline::Half(Edge::Left), false),
        '\u{e0b6}' => (Outline::Half(Edge::Right), true),
        '\u{e0b7}' => (Outline::Half(Edge::Right), false),
        // Lower left, lower right, upper left and upper right triangles,
        // each followed by its diagonal alone.
        '\u{e0b8}' => (Outline::Polygon(&[(0., 0.), (1., 1.), (0., 1.)]), true),
        '\u{e0b9}' | '\u{e0bf}' => (Outline::Polygon(BACKSLASH), false),
        '\u{e0ba}' => (Outline::Polygon(&[(1., 0.), (1., 1.), (0., 1.)]), true),
        '\u{e0bb}' | '\u{e0bd}' => (Outline::Polygon(SLASH), false),
        '\u{e0bc}' => (Outline::Polygon(&[(0., 0.), (1., 0.), (0., 1.)]), true),
        '\u{e0be}' => (Outline::Polygon(&[(0., 0.), (1., 0.), (1., 1.)]), true),
        _ => return None,
    };
    Some(Shape { outline, filled })
}

impl Shape {
    /// Draws the shape over `cell`.
    #[expect(
        clippy::disallowed_methods,
        reason = "a symbol is drawn in its cell's pixels"
    )]
    fn paint(self, cell: Bounds<Pixels>, color: Hsla, window: &mut Window) {
        let at = |(x, y): (f32, f32)| -> Point<Pixels> {
            point(
                cell.left() + cell.size.width * x,
                cell.top() + cell.size.height * y,
            )
        };
        let mut path = if self.filled {
            PathBuilder::fill()
        } else {
            // As thin as the code font's strokes, near enough.
            PathBuilder::stroke((cell.size.height / 16.).max(px(1.)))
        };
        match self.outline {
            Outline::Polygon(points) => {
                let points: Vec<Point<Pixels>> = points.iter().copied().map(at).collect();
                path.add_polygon(&points, self.filled);
            }
            Outline::Half(flat) => {
                // From the top of the flat side round to its bottom:
                // clockwise, `y` down, from the left edge, and the other
                // way from the right.
                let (x, clockwise) = match flat {
                    Edge::Left => (0., true),
                    Edge::Right => (1., false),
                };
                path.move_to(at((x, 0.)));
                let radii = point(cell.size.width, cell.size.height / 2.);
                path.arc_to(radii, px(0.), false, clockwise, at((x, 1.)));
                if self.filled {
                    path.close();
                }
            }
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}
