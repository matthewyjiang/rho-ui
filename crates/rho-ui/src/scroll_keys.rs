//! Scrolling what shows more than fits with the keyboard, where no text box
//! or list takes the keys: a session's transcript, and a card's long command
//! or plan.

use gpui_kit::{rems, Action, App, KeyBinding, ListOffset, ListState, NoAction, Pixels, Window};

/// A key that scrolls, and the action it is bound to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = rho_ui, no_json)]
pub(crate) enum ScrollKey {
    LineUp,
    LineDown,
    PageUp,
    PageDown,
}

/// The key context of what takes the arrows too, as nothing in it has the
/// keyboard.
pub(crate) const LINES_CONTEXT: &str = "ScrollLines";

/// The key context around a slider. Kit's takes Page Up and Page Down itself,
/// but only where no key binding above it does.
pub(crate) const SLIDER_CONTEXT: &str = "Slider";

/// How far an arrow scrolls, and how much of a screen stays as a page goes
/// by, which clears the transcript's faded bottom.
const LINES_REMS: f32 = 3.;

pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("pageup", ScrollKey::PageUp, Some("SessionView")),
        KeyBinding::new("pagedown", ScrollKey::PageDown, Some("SessionView")),
        KeyBinding::new("pageup", NoAction, Some(SLIDER_CONTEXT)),
        KeyBinding::new("pagedown", NoAction, Some(SLIDER_CONTEXT)),
        KeyBinding::new("up", ScrollKey::LineUp, Some(LINES_CONTEXT)),
        KeyBinding::new("down", ScrollKey::LineDown, Some(LINES_CONTEXT)),
    ]);
}

/// Scrolls `list` as `key` does: by a page, or to an end. Whether it did.
pub(crate) fn scroll_list(list: &ListState, key: &str, window: &Window) -> bool {
    let height = list.viewport_bounds().size.height;
    match key {
        "home" => list.scroll_to(ListOffset::default()),
        "end" => list.scroll_to_end(),
        "pageup" => list.scroll_by(ScrollKey::PageUp.distance(height, window)),
        "pagedown" => list.scroll_by(ScrollKey::PageDown.distance(height, window)),
        _ => return false,
    }
    true
}

impl ScrollKey {
    /// How far down it scrolls what shows `height` at once, negative for up.
    pub(crate) fn distance(self, height: Pixels, window: &Window) -> Pixels {
        let lines = rems(LINES_REMS).to_pixels(window.rem_size());
        let page = (height - lines).max(lines);
        match self {
            Self::LineUp => -lines,
            Self::LineDown => lines,
            Self::PageUp => -page,
            Self::PageDown => page,
        }
    }
}
