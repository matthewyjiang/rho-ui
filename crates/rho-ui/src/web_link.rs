//! Links in text that anyone may have written, a model's reply, a tool's
//! output or a pull request's description: only a web page opens, in the
//! system's browser. Kit opens any link a `TextView` has no handler for
//! with the system's opener, which would hand a `file:` link, or one of a
//! scheme some app registered, to that app.

use gpui_kit::{App, ClickEvent, MouseButton, SharedString, Window};
use rho_ui_core::text_links;

/// Whether `event` opens a link: a primary or middle click, a key, or a
/// tap; not a right click or a long press.
pub(crate) fn opens(event: &ClickEvent) -> bool {
    match event {
        ClickEvent::Mouse(click) => {
            matches!(click.up.button, MouseButton::Left | MouseButton::Middle)
        }
        ClickEvent::Keyboard(_) => true,
        ClickEvent::Touch(click) => !click.long_press,
    }
}

/// A `TextView`'s link handler: opens `url` in the system's browser if it
/// is a web page and `event` opens links.
pub(crate) fn open(url: &SharedString, event: &ClickEvent, _: &mut Window, cx: &mut App) {
    if let Some(url) = text_links::web_url(url).filter(|_| opens(event)) {
        crate::desktop::hand(crate::desktop::Handed::Page(url.to_owned()), cx);
    }
}
