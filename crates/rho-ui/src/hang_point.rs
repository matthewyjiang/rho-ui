//! The point a popup hangs from where nothing drawn opens it.

use gpui_kit::component::Selectable;
use gpui_kit::{div, App, IntoElement, RenderOnce, Window};

/// An empty trigger, as wide and tall as nothing. Kit's Popover takes only
/// a selectable trigger, and this one is never clicked: its owner opens it.
#[derive(IntoElement)]
pub(crate) struct HangPoint;

impl Selectable for HangPoint {
    fn selected(self, _: bool) -> Self {
        self
    }

    fn is_selected(&self) -> bool {
        false
    }
}

impl RenderOnce for HangPoint {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
    }
}
