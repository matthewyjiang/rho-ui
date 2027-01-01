//! The title bar's ⋯ menu: the surfaces the right panel doesn't list
//! for the session ([`Surface::in_menu`]), Agents and Background work only
//! while it has some, and below them its projects or added directories,
//! whose list ([`AddedDirs`]) opens under the button.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    menu::{PopupMenu, PopupMenuItem},
    Icon, IconName, Sizable as _,
};
use gpui_kit::{
    div, Anchor, AnyElement, App, ClickEvent, Context, IntoElement, ParentElement as _,
    SharedString, Styled as _, WeakEntity, Window,
};

use rho_ui_core::{BackgroundStatus, Kind};

use super::{SessionEvent, SessionView};
use crate::{
    added_dirs::AddedDirs,
    bot::{Bots, Details},
    design::{Touch as _, CHROME},
    menus::DropdownMenu as _,
    right_panel::{PanelRequest, Surface},
    settings_view::edit_bot,
};

impl SessionView {
    /// The ⋯ button at the header's right, the menu it opens, and the
    /// added directories' list, which hangs from its corner.
    pub(super) fn render_header_menu(&self, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        let surfaces = self.menu_surfaces(cx);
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
                return bot_items(menu, &view, &surfaces, details, cx);
            }
            let menu = menu_items(menu, &view, &surfaces, dirs.clone());
            let menu = crate::app::export::menu_item(menu, &view, cx);
            let view = view.clone();
            menu.item(
                PopupMenuItem::new("Share session…")
                    .icon(Icon::new(Lucide::Share2))
                    .on_click(move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                        let _ = view.update(cx, |this, cx| this.open_share(window, cx));
                    }),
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

    /// The menu's surfaces that the session's runtime serves, each with
    /// what its item says ([`Self::menu_label`]).
    fn menu_surfaces(&self, cx: &App) -> Vec<(Surface, SharedString)> {
        let kind = self.own_kind().unwrap_or(Kind::Session);
        Surface::in_menu(self.owner(kind, cx))
            .filter(|&surface| self.lacks(surface).is_none())
            .filter_map(|surface| Some((surface, self.menu_label(surface)?)))
            .collect()
    }

    /// What `surface`'s item says, or `None` while the session has none
    /// of it: Agents only once the sidebar lists a child of the session,
    /// and Background work only while the session has some, running or
    /// ended (so ended work's details stay in reach), counting what runs.
    fn menu_label(&self, surface: Surface) -> Option<SharedString> {
        match surface {
            Surface::Agents if self.listed.children.is_empty() => None,
            Surface::Background => {
                // What the surface lists: the work that runs, and what
                // ended, which holds all that stopped running.
                let running = self
                    .listed_background(self.session.background())
                    .filter(|work| work.status() == BackgroundStatus::Running)
                    .count();
                if running == 0 {
                    self.listed_background(self.session.ended_background())
                        .next()?;
                }
                Some(match running {
                    0 => surface.label().into(),
                    n => format!("{} · {n} running", surface.label()).into(),
                })
            }
            _ => Some(surface.label().into()),
        }
    }
}

/// The menu of a bot's session: whether it shows `details`, the bot's name
/// and its page in Settings, and the `surfaces` it has something in.
fn bot_items(
    menu: PopupMenu,
    view: &WeakEntity<SessionView>,
    surfaces: &[(Surface, SharedString)],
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
    let menu = menu
        .check_side(gpui_kit::component::Side::Right)
        .item(
            PopupMenuItem::new("Show details")
                .icon(Lucide::Eye)
                .checked(details == Details::Shown)
                .on_click(move |_, _, cx| {
                    let _ = of.update(cx, |this, cx| {
                        if let Some((bots, _)) = &this.bot.bots {
                            bots.update(cx, Bots::toggle_details);
                        }
                    });
                }),
        )
        .item(PopupMenuItem::new(label).icon(Lucide::Pencil).on_click({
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
        }));
    let menu = if surfaces.is_empty() {
        menu
    } else {
        menu.separator()
    };
    menu_items(menu, view, surfaces, None)
}

/// The menu's items: `surfaces`, each opening in the right panel, then
/// the added directories, named by their label, opening their list.
fn menu_items(
    mut menu: PopupMenu,
    view: &WeakEntity<SessionView>,
    surfaces: &[(Surface, SharedString)],
    dirs: Option<(String, WeakEntity<AddedDirs>)>,
) -> PopupMenu {
    for (surface, label) in surfaces {
        let (surface, view) = (*surface, view.clone());
        menu = menu.item(
            PopupMenuItem::new(label.clone())
                .icon(Icon::new(surface.icon()))
                .on_click(move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    let request = PanelRequest::Surface(surface);
                    let _ = view.update(cx, |_, cx| cx.emit(SessionEvent::Panel(request)));
                }),
        );
    }
    if let Some((label, dirs)) = dirs {
        menu = menu.separator().item(
            PopupMenuItem::new(label)
                .icon(Icon::new(Lucide::FolderPlus))
                .on_click(move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    let _ = dirs.update(cx, AddedDirs::show);
                }),
        );
    }
    menu
}
