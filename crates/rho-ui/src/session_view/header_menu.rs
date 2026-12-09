//! The title bar's ⋯ menu: the surfaces the right panel doesn't list
//! for the session ([`Surface::in_menu`]) while it has something in them,
//! and below them its projects or added directories, whose list
//! ([`AddedDirs`]) opens under the button.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    Icon, IconName, Sizable as _,
};
use gpui_kit::{
    div, Anchor, AnyElement, App, ClickEvent, Context, IntoElement, ParentElement as _,
    SharedString, Styled as _, WeakEntity, Window,
};

use rho_ui_core::{BackgroundKind, BackgroundStatus, Kind};

use super::{SessionEvent, SessionView};
use crate::{
    added_dirs::AddedDirs,
    design::CHROME,
    right_panel::{PanelRequest, Surface},
};

impl SessionView {
    /// The ⋯ button at the header's right, the menu it opens, and the
    /// added directories' list, which hangs from its corner.
    pub(super) fn render_header_menu(&self, cx: &Context<'_, Self>) -> AnyElement {
        let surfaces = self.menu_surfaces(cx);
        let dirs = self
            .added_dirs
            .read(cx)
            .menu_label()
            .map(|label| (label, self.added_dirs.downgrade()));
        let view = cx.entity().downgrade();
        let button = Button::new("session-menu")
            .ghost()
            .with_size(CHROME)
            .icon(IconName::Ellipsis)
            .accessibility_label("More")
            .tooltip("More")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                menu_items(menu, &view, &surfaces, dirs.clone())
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

    /// The menu's surfaces, each with what its item says: those the
    /// session's runtime serves, but Agents only once the session has
    /// children, as the sidebar lists them, and Background work only
    /// while a process or workflow runs or ended without the model given
    /// its result yet, saying how many run. Its subagents count as
    /// agents, not background work, as in the panel.
    fn menu_surfaces(&self, cx: &App) -> Vec<(Surface, SharedString)> {
        let kind = self.own_kind().unwrap_or(Kind::Session);
        let background: Vec<_> = self
            .session
            .background()
            .iter()
            .filter(|work| work.kind() != BackgroundKind::Subagent)
            .collect();
        let running = background
            .iter()
            .filter(|work| work.status() == BackgroundStatus::Running)
            .count();
        Surface::in_menu(kind)
            .filter(|&surface| self.lacks(surface).is_none())
            .filter(|&surface| match surface {
                Surface::Agents => self.has_children(cx),
                Surface::Background => !background.is_empty(),
                _ => true,
            })
            .map(|surface| {
                let label = match surface {
                    Surface::Background if running > 0 => {
                        format!("{} · {running} running", surface.label()).into()
                    }
                    _ => surface.label().into(),
                };
                (surface, label)
            })
            .collect()
    }

    /// Whether the sidebar lists a child of the session: a subagent it
    /// runs or a session it started.
    fn has_children(&self, cx: &App) -> bool {
        self.session_list.as_ref().is_some_and(|(sidebar, _)| {
            sidebar
                .read(cx)
                .list()
                .children_of(&self.key())
                .next()
                .is_some()
        })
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
