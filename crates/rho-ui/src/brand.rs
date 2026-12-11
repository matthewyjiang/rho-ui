//! Rho's artwork. Kit's icons take the text colour, so the full-colour
//! drawings use GPUI images instead.

use gpui_kit::component::{v_flex, ActiveTheme as _};
use gpui_kit::{img, rems, App, IntoElement, ParentElement as _, Rems, Styled as _};

const ICON: &str = "rho/icon.svg";
const TOOLBAR: &str = "rho/icon-toolbar.svg";
const DAY: &str = "rho/day.png";
const NIGHT: &str = "rho/night.png";

pub(crate) fn asset(path: &str) -> Option<&'static [u8]> {
    match path {
        ICON => Some(include_bytes!("../../../assets/icon.svg")),
        TOOLBAR => Some(include_bytes!("../../../assets/icon-toolbar.svg")),
        DAY => Some(include_bytes!("../../../assets/rho-light.png")),
        NIGHT => Some(include_bytes!("../../../assets/rho-dark.png")),
        _ => None,
    }
}

pub(crate) fn icon(size: Rems) -> impl IntoElement {
    img(ICON).size(size)
}

/// A separate 24-pixel drawing keeps the eyes and smile on whole pixels
/// at the default 16 px rem.
pub(crate) fn toolbar_icon() -> impl IntoElement {
    img(TOOLBAR).size(rems(1.5)).flex_none()
}

/// Share the spare space with an equal flexible spacer below the controls,
/// so the picture shrinks before it moves the controls. At the default scale
/// each pixel in the 270 by 90 drawing spans two screen pixels.
pub(crate) fn landscape(cx: &App) -> impl IntoElement {
    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .items_center()
        .justify_end()
        .child(
            img(if cx.theme().is_dark() { NIGHT } else { DAY })
                .w(rems(33.75))
                .h(rems(11.25))
                .max_w_full()
                .min_h_0(),
        )
}
