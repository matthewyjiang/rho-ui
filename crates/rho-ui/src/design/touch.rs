//! Sizes for a finger. On a phone's page ([`Room::Page`]) a control takes at
//! least [`FINGER`] each way; in a wider window it keeps its own size.

use gpui_kit::{px, Pixels, Rems, Styled, Window};

use crate::window_fit::Room;

/// The side of what a finger hits without hitting its neighbour, by Apple's
/// design guide.
#[expect(
    clippy::disallowed_methods,
    reason = "a finger's width doesn't follow the UI scale"
)]
pub(crate) const FINGER: Pixels = px(44.);

/// `drawn`, or on a phone's page [`FINGER`] where that is more: for what is
/// measured from the controls it holds.
pub(crate) fn touch_size(drawn: Rems, window: &Window) -> Pixels {
    let drawn = drawn.to_pixels(window.rem_size());
    match Room::of(window) {
        Room::Sides => drawn,
        Room::Page => drawn.max(FINGER),
    }
}

/// The padding above and below a `line` of text that makes it [`FINGER`]
/// tall on a phone's page: for a control that keeps its text at its top,
/// however tall it is.
pub(crate) fn touch_pad(line: Pixels, window: &Window) -> Option<Pixels> {
    match Room::of(window) {
        Room::Sides => None,
        Room::Page => Some((FINGER - line).max(Pixels::ZERO) / 2.),
    }
}

/// Makes a control big enough for a finger on a phone's page. Its own size
/// may be set before or after.
pub(crate) trait Touch: Styled + Sized {
    /// At least [`FINGER`] each way: a button.
    fn touch_area(self, window: &Window) -> Self {
        match Room::of(window) {
            Room::Sides => self,
            Room::Page => self.min_w(FINGER).min_h(FINGER),
        }
    }

    /// At least [`FINGER`] tall: a field, as wide as its row leaves it.
    fn touch_row(self, window: &Window) -> Self {
        match Room::of(window) {
            Room::Sides => self,
            Room::Page => self.min_h(FINGER),
        }
    }
}

impl<E: Styled> Touch for E {}
