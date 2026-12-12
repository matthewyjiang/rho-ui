//! Add server… and Paste config…, which open their dialogs on the page's
//! machine: in a row above the servers, or under the word on what a
//! server is for when there are none.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    setting::{SettingField, SettingItem},
    Sizable as _, Size,
};
use gpui_kit::{IntoElement, ParentElement as _, Styled as _};

use super::edit::{self, Opened, Where};
use super::paste;
use crate::design::space;
use rho_ui_core::McpServerDraft;

/// The two buttons, at `size`.
pub(super) fn buttons(target: &Where, size: Size) -> impl IntoElement {
    let (add, pasted) = (target.clone(), target.clone());
    h_flex()
        .gap(space::SIBLING)
        .child(
            Button::new("mcp-paste-open")
                .outline()
                .with_size(size)
                .icon(Lucide::ClipboardPaste)
                .label("Paste config…")
                .on_click(move |_, window, cx| paste::open(pasted.clone(), window, cx)),
        )
        .child(
            Button::new("mcp-add")
                .primary()
                .with_size(size)
                .icon(Lucide::Plus)
                .label("Add server…")
                .on_click(move |_, window, cx| {
                    let opened = Opened::Add(McpServerDraft::default());
                    edit::open(add.clone(), opened, window, cx);
                }),
        )
}

pub(super) const KEYWORDS: [&str; 5] =
    ["Add server", "Add a server", "Paste config", "JSON", "TOML"];

/// The row above the servers.
pub(super) fn item(target: Where) -> SettingItem {
    let field = SettingField::render(move |options, _, _| buttons(&target, options.size()));
    SettingItem::new("Your servers", field).keywords(KEYWORDS)
}
