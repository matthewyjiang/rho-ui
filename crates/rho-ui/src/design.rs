//! rho-ui's design tokens: GPUI Kit's spacing scale, named for what a space
//! means here, so the same relationship gets the same space everywhere.
//!
//! Every length is in rems, so Settings > UI scale moves it with the text.
//! Kit's own `Theme::spacing_tokens()` are fixed pixels that don't follow
//! the UI scale: use them only to match a Kit part built on them, as the
//! lightbox matches the dialog's margin. A pixel is for physical geometry
//! only (a stroke, the platform's window buttons, a picture's own size):
//! clippy refuses `px` elsewhere (`clippy.toml`), and each place that needs
//! one says why in an `expect`.
//!
//! The scale follows Kit's design guide ("Spatial grammar"); the pixels in
//! the comments are at the default 16 px rem.

use gpui_kit::component::{ActiveTheme as _, Size};
use gpui_kit::{font, App, Pixels, Rems, Styled, Window};

/// Space by the relationship it expresses.
pub(crate) mod space {
    use gpui_kit::Rems;

    /// Between the parts of one thing (the tools of one cluster, such as a
    /// row's actions or a band's icon buttons), and a box's edge to the
    /// rows that fill it: 4 px. An icon button's own frame already pads its
    /// glyph, so two side by side need no more than this.
    pub(crate) const PART: Rems = Rems(0.25);
    /// Between separate controls side by side, and from a control to the
    /// label beside it: 8 px.
    pub(crate) const SIBLING: Rems = Rems(0.5);
    /// Between a row's text and its trailing actions: 12 px.
    pub(crate) const GROUP: Rems = Rems(0.75);
}

/// A pane's edge to its first control's frame: the sidebar, its rail and
/// its header. With [`CHROME`] buttons this puts their glyphs on the rows'
/// text edge, 16 px in, and makes the rail 8 + 32 + 8 px wide.
pub(crate) const PANE_INSET: Rems = space::SIBLING;

/// The window's bands of controls: the sidebar's header, rail and footer,
/// the title bar, the panel's header, and the composer's controls. Status
/// marks among them (a pull request's pill, the MCP servers' mark) keep
/// their own, smaller size: they read as labels, not commands. In a band,
/// the ghost buttons of one cluster (icons, or an icon and a count) sit
/// [`space::PART`] apart, their frames padding them, and [`space::SIBLING`]
/// separates the clusters, the marks and the text; text beside the icons
/// sits [`OnIconLine::on_icon_line`].
pub(crate) const CHROME: Size = Size::Medium;

/// Fields you type in, and the controls beside them.
pub(crate) const FIELD: Size = Size::Medium;

/// Controls inside the content: a surface's own header, a row's actions, a
/// control riding a line of text (the title's repo link).
pub(crate) const TOOL: Size = Size::Small;

/// The line that icons in a row centre on, for text of one size beside
/// them: [`OnIconLine::on_icon_line`] raises the text so its capitals, not
/// its line box, centre on it.
///
/// GPUI centres a line by the font's ascent and descent, and the default
/// UI font, Noto Sans, has room for accents above (ascent 1.069 em,
/// descent 0.293 em, cap height 0.714 em), which sets capitals 0.031 em
/// below the line's centre: 0.5 px in 16 px text, where an icon's glyph
/// sits on the centre. The capitals, not the lowercase, are the mark: a
/// title such as "Rho" centred by its lowercase sat 1.5 px high. The lift
/// comes from the UI font in use, so another font gets its own.
#[derive(Clone, Copy, Debug)]
pub(crate) struct IconLine {
    size: Rems,
    lift: Pixels,
}

impl IconLine {
    /// The line for text `size` rems tall, as `text_xs` is 0.75:
    /// [`OnIconLine::on_icon_line`] gives the text that size too, so the two
    /// can't part. A font that names no cap height stays put.
    pub(crate) fn of(size: Rems, window: &Window, cx: &App) -> Self {
        let text = window.text_system();
        let id = text.resolve_font(&font(cx.theme().font_family.clone()));
        let px = size.to_pixels(window.rem_size());
        let cap_height = text.cap_height(id, px);
        // How far the middle of the capitals sits below the line box's. The
        // descent is negative on every platform GPUI draws on.
        let lift = if cap_height > Pixels::ZERO {
            (text.ascent(id, px) - text.descent(id, px).abs() - cap_height) / 2.
        } else {
            Pixels::ZERO
        };
        Self { size, lift }
    }
}

/// Text that shares a row with icons; see [`IconLine`].
pub(crate) trait OnIconLine: Styled + Sized {
    /// Sets this text at `line`'s size and raises it onto the line. Its
    /// box moves, hit area and all; its siblings don't.
    fn on_icon_line(self, line: IconLine) -> Self {
        self.text_size(line.size).relative().top(-line.lift)
    }
}

impl<E: Styled> OnIconLine for E {}
