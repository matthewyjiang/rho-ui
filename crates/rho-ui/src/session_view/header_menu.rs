//! The title bar's ⋯ menu: what to do with the session. Its projects or
//! added directories, whose list ([`AddedDirs`]) opens under the button,
//! then its conversation's export and share. A bot's has its own items.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    menu::PopupMenu,
    IconName, Sizable as _,
};
use gpui_kit::{
    div, Anchor, AnyElement, App, ClickEvent, Context, IntoElement, ParentElement as _,
    Styled as _, WeakEntity, Window,
};

use super::SessionView;
use crate::{
    added_dirs::AddedDirs,
    bot::{Bots, Details},
    design::{Touch as _, CHROME},
    menus::DropdownMenu as _,
    settings_view::edit_bot,
};

impl SessionView {
    /// The ⋯ button at the header's right, the menu it opens, and the
    /// added directories' list, which hangs from its corner.
    pub(super) fn render_header_menu(&self, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        let dirs = self
            .added_dirs
            .read(cx)
            .menu_label()
            .map(|label| (label, self.added_dirs.downgrade()));
        let view = cx.entity().downgrade();
        let details = self.bot_session().map(|bot| bot.details);
        let button = Button::new("session-menu")
            .ghost()
            .with_size(CHROME)
            .touch_area(window)
            .icon(IconName::Ellipsis)
            .accessibility_label("More");
        let button = button.tooltip("More");
        let button = button.dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
            if let Some(details) = details {
                return bot_items(menu, &view, details, cx);
            }
            let menu = match dirs.clone() {
                Some((label, dirs)) => menu
                    .item(crate::menus::action(label, Lucide::FolderPlus).on_click(
                        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                            let _ = dirs.update(cx, AddedDirs::show);
                        },
                    ))
                    .separator(),
                None => menu,
            };
            let menu = crate::app::export::menu_item(menu, &view, cx);
            let view = view.clone();
            menu.item(
                crate::menus::action("Share session…", Lucide::Share2).on_click(
                    move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                        let _ = view.update(cx, |this, cx| this.open_share(window, cx));
                    },
                ),
            )
        });
        div()
            .relative()
            .child(button)
            .child(
                div()
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .child(self.added_dirs.clone()),
            )
            .into_any_element()
    }
}

/// The menu of a bot's session: whether it shows `details`, the bot's name
/// and its page in Settings.
fn bot_items(
    menu: PopupMenu,
    view: &WeakEntity<SessionView>,
    details: Details,
    cx: &App,
) -> PopupMenu {
    let asked = view.upgrade().and_then(|view| {
        let view = view.read(cx);
        let bots = view.bot.bots.as_ref()?.0.clone();
        let owner = bots.read(cx).owner(&view.key())?;
        let revision = bots.read(cx).revision(&owner);
        Some((bots, owner, revision))
    });
    let label = asked.as_ref().map_or("Rename…", |(bots, owner, _)| {
        bots.read(cx).edit_label(owner)
    });
    let of = view.clone();
    menu.item(
        crate::menus::action("Show details", Lucide::Eye)
            .checked(details == Details::Shown)
            .on_click(move |_, _, cx| {
                let _ = of.update(cx, |this, cx| {
                    if let Some((bots, _)) = &this.bot.bots {
                        bots.update(cx, Bots::toggle_details);
                    }
                });
            }),
    )
    .item(crate::menus::action(label, Lucide::Pencil).on_click({
        move |_, window, cx| {
            if let Some((bots, owner, revision)) = &asked {
                if revision.upgrade().is_some() {
                    edit_bot(bots, owner, window, cx);
                }
            }
        }
    }))
    .item(crate::menus::bot_settings().on_click(|_, window, cx| {
        window.dispatch_action(Box::new(crate::OpenBotSettings), cx);
    }))
}
