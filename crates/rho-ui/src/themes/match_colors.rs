//! The colors of find's matches, worked out from each theme: theme files
//! have no color for them, and a user's own theme needs them too.

use gpui_kit::component::Theme;
use gpui_kit::{hsla, Hsla, Rgba};

/// The least contrast of the theme's text on the current match: WCAG's 4.5
/// (success criterion 1.4.3), and a little for rounding to 8-bit colors.
const TEXT: f32 = 4.55;

/// How far the current match stands from the others: WCAG's 3 for parts of
/// an interface (success criterion 1.4.11), with the same margin. A theme
/// whose text is too close to its page for both gets less.
const APART: f32 = 3.05;

/// What a light theme's other matches keep from its page.
const OFF_PAGE: f32 = 1.15;

/// The darkest a dark theme's other matches get: past it their blue is
/// black.
const DARKEST: f32 = 0.012;

/// The backgrounds of find's matches, opaque. A match keeps its text's
/// color in Kit's text views, which take only a background, so the current
/// one is as strong as the theme's text can be read on.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MatchColors {
    /// The match the user is on: orange.
    pub(crate) current: Hsla,
    /// The rest: blue.
    pub(crate) other: Hsla,
}

impl MatchColors {
    pub(crate) fn of(theme: &Theme) -> Self {
        let text = luminance(theme.foreground) + 0.05;
        let (current, other) = if theme.is_dark() {
            let current = text / TEXT;
            (current, (current / APART).max(DARKEST + 0.05))
        } else {
            let current = text * TEXT;
            let page = luminance(theme.background) + 0.05;
            (current, (current * APART).min(page / OFF_PAGE))
        };
        Self {
            current: with_luminance(32. / 360., 1., current - 0.05),
            other: with_luminance(226. / 360., 0.85, other - 0.05),
        }
    }
}

/// The color of `hue` and `saturation` whose [`luminance`] is `wanted`,
/// found by halving: luminance rises with an HSL color's lightness.
fn with_luminance(hue: f32, saturation: f32, wanted: f32) -> Hsla {
    let (mut low, mut high) = (0., 1.);
    // To under a 16-bit step, finer than any screen's.
    for _ in 0..16 {
        let middle = f32::midpoint(low, high);
        if luminance(hsla(hue, saturation, middle, 1.)) < wanted {
            low = middle;
        } else {
            high = middle;
        }
    }
    hsla(hue, saturation, low, 1.)
}

/// An opaque color's relative luminance, as WCAG 2 defines it.
pub(crate) fn luminance(color: Hsla) -> f32 {
    let Rgba { r, g, b, .. } = color.to_rgb();
    let linear = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

/// The contrast of two opaque colors, as WCAG 2 defines it.
#[cfg(test)]
pub(super) fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
