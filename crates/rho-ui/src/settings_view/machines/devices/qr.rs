//! A pairing string as a QR code on screen, for a phone's camera: Kit has
//! no QR element, so [`code`] paints the modules [`Modules::of`] reads.

use std::rc::Rc;

use gpui_kit::{
    canvas, fill, point, px, size, App, Bounds, Hsla, IntoElement, Pixels, Rems, Styled as _,
    Window,
};
use qrcode::{Color, EcLevel, QrCode};

/// The light modules a decoder wants around the code, in modules: the
/// QR standard's quiet zone.
const QUIET: usize = 4;

/// A QR code's modules, row by row.
pub(super) struct Modules {
    /// Modules a side, the quiet zone left out.
    width: usize,
    dark: Vec<bool>,
}

impl Modules {
    /// `text` as a QR code, or `None` if it doesn't fit one, which a
    /// pairing string of about 150 bytes always does.
    pub(super) fn of(text: &str) -> Option<Self> {
        // A screen doesn't smudge, so the lowest error correction will do,
        // and keeps the modules largest, as `rho-ui serve`'s does.
        let code = QrCode::with_error_correction_level(text, EcLevel::L).ok()?;
        Some(Self {
            width: code.width(),
            dark: code
                .to_colors()
                .into_iter()
                .map(|color| color == Color::Dark)
                .collect(),
        })
    }

    /// Whether the module at `column`, `row` is dark.
    fn dark(&self, column: usize, row: usize) -> bool {
        self.dark[row * self.width + column]
    }
}

/// `modules` drawn black on white, quiet zone included, `side` a side.
/// Each module is a whole number of the screen's pixels, so no seam shows
/// between two and a camera reads it at any scale factor.
pub(super) fn code(modules: Rc<Modules>, side: Rems) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
            paint(&modules, bounds, window);
        },
    )
    .size(side)
    .flex_shrink_0()
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::disallowed_methods,
    reason = "physical geometry: whole screen pixels, a few hundred across"
)]
fn paint(modules: &Modules, bounds: Bounds<Pixels>, window: &mut Window) {
    window.paint_quad(fill(bounds, Hsla::white()));
    let scale = window.scale_factor();
    let across = (modules.width + 2 * QUIET) as f32;
    let side = f32::from(bounds.size.width.min(bounds.size.height)) * scale;
    // A module's side in screen pixels, and the code's top left corner on
    // a screen pixel, centred in `bounds`.
    let module = (side / across).floor().max(1.);
    let margin = (side - module * across) / 2.;
    let left = (f32::from(bounds.origin.x) * scale + margin).round();
    let top = (f32::from(bounds.origin.y) * scale + margin).round();
    let at = |modules: usize| (modules * module as usize) as f32;
    for row in 0..modules.width {
        // Each run of dark modules in a row as one quad.
        let mut column = 0;
        while column < modules.width {
            if !modules.dark(column, row) {
                column += 1;
                continue;
            }
            let start = column;
            while column < modules.width && modules.dark(column, row) {
                column += 1;
            }
            let run = Bounds::new(
                point(
                    px((left + at(QUIET + start)) / scale),
                    px((top + at(QUIET + row)) / scale),
                ),
                size(px(at(column - start) / scale), px(module / scale)),
            );
            window.paint_quad(fill(run, Hsla::black()));
        }
    }
}
