//! Add server… and Paste config…, which open their dialogs on the page's
//! machine: on the line of the group's title, or under the word on what a
//! server is for when there are none.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{button::Button, h_flex, Sizable as _, Size};
use gpui_kit::{App, Div, ParentElement as _, Styled as _, Window};

use super::edit::{self, Opened, Where};
use super::paste;
use crate::{design::space, settings_view::navigation::title_button};
use rho_ui_core::McpServerDraft;

/// The two buttons, for the line of the group's title.
pub(super) fn on_title(target: &Where, window: &Window, cx: &App) -> Div {
    pair(target, |id, icon, label| {
        title_button(id, icon, label, window, cx)
    })
}

/// The two buttons with their labels, at `size`, where they are all there is.
pub(super) fn buttons(target: &Where, size: Size) -> Div {
    let button = |id, icon, label| {
        let button = Button::new(id).outline().with_size(size);
        button.icon(icon).label(label)
    };
    pair(target, button)
        .max_w_full()
        .flex_wrap()
        .justify_center()
}

/// The two buttons, each as `button` draws its ID, icon and label.
fn pair(target: &Where, button: impl Fn(&'static str, Lucide, &'static str) -> Button) -> Div {
    let (pasted, added) = (target.clone(), target.clone());
    let paste = button("mcp-paste-open", Lucide::ClipboardPaste, "Paste config…");
    let add = button("mcp-add", Lucide::Plus, "Add server…");
    h_flex()
        .gap(space::SIBLING)
        .child(paste.on_click(move |_, window, cx| paste::open(pasted.clone(), window, cx)))
        .child(add.on_click(move |_, window, cx| {
            let opened = Opened::Add(McpServerDraft::default());
            edit::open(added.clone(), opened, window, cx);
        }))
}

pub(super) const KEYWORDS: &[&str] =
    &["Add server", "Add a server", "Paste config", "JSON", "TOML"];
