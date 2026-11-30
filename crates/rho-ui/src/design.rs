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

/// Space by the relationship it expresses.
pub(crate) mod space {
    use gpui_kit::Rems;

    /// Between separate controls side by side, and from a control to the
    /// label beside it: 8 px.
    pub(crate) const SIBLING: Rems = Rems(0.5);
}
