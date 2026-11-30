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

use gpui_kit::component::Size;
use gpui_kit::Rems;

/// Space by the relationship it expresses.
pub(crate) mod space {
    use gpui_kit::Rems;

    /// Between the parts of one thing (the tools of one cluster, such as a
    /// row's actions), and a box's edge to the rows that fill it: 4 px.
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
/// their own, smaller size: they read as labels, not commands.
pub(crate) const CHROME: Size = Size::Medium;

/// Fields you type in, and the controls beside them.
pub(crate) const FIELD: Size = Size::Medium;

/// Controls inside the content: a surface's own header, a row's actions, a
/// control riding a line of text (the title's repo link).
pub(crate) const TOOL: Size = Size::Small;
