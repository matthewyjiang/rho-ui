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

use rho_ui_core::{BackgroundKind, BackgroundStatus, BackgroundWork, Kind};

use super::{listed_background, SessionEvent, SessionView};
use crate::{
    added_dirs::AddedDirs,
    design::{Touch as _, CHROME},
    menus::DropdownMenu as _,
    right_panel::{PanelRequest, Surface},
};

impl SessionView {
    /// The ⋯ button at the header's right, the menu it opens, and the
    /// added directories' list, which hangs from its corner.
    pub(super) fn render_header_menu(&self, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        let surfaces = self.menu_surfaces();
        let dirs = self
            .added_dirs
            .read(cx)
            .menu_label()
            .map(|label| (label, self.added_dirs.downgrade()));
        let view = cx.entity().downgrade();
        let button = Button::new("session-menu")
            .ghost()
            .with_size(CHROME)
            .touch_area(window)
            .icon(IconName::Ellipsis)
            .accessibility_label("More");
        let button = button.tooltip("More");
        let button = button.dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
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

    /// Whether all the ended background work shows elsewhere too: its
    /// subagents in Agents, which a lead has in its panel and not in the
    /// menu, and the rest in the menu's Background work.
    pub(super) fn ended_shows_elsewhere(&self) -> bool {
        let ended = self.session.ended_background();
        let is_subagent = |work: &BackgroundWork| work.kind() == BackgroundKind::Subagent;
        let agents = self.menu_offers(Surface::Agents)
            || self.own_kind() == Some(Kind::Lead) && self.listed.has_children;
        (agents || !ended.iter().any(is_subagent))
            && (self.menu_offers(Surface::Background) || ended.iter().all(is_subagent))
    }

    /// Whether the menu has `surface` to open.
    fn menu_offers(&self, surface: Surface) -> bool {
        self.menu_surfaces()
            .iter()
            .any(|(offered, _)| *offered == surface)
    }

    /// The menu's surfaces that the session's runtime serves, each with
    /// what its item says ([`Self::menu_label`]).
    fn menu_surfaces(&self) -> Vec<(Surface, SharedString)> {
        let kind = self.own_kind().unwrap_or(Kind::Session);
        Surface::in_menu(kind)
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
            Surface::Agents if !self.listed.has_children => None,
            Surface::Background => {
                // What the surface lists: the work that runs, and what
                // ended, which holds all that stopped running.
                let running = listed_background(self.session.background())
                    .filter(|work| work.status() == BackgroundStatus::Running)
                    .count();
                if running == 0 {
                    listed_background(self.session.ended_background()).next()?;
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
