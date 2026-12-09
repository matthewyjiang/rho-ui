//! The title bar's ⋯ menu: the surfaces the right panel doesn't list
//! for the session ([`Surface::in_menu`]), and below them its projects or
//! added directories, whose list ([`AddedDirs`]) opens under the button.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    Icon, IconName, Sizable as _,
};
use gpui_kit::{
    div, Anchor, AnyElement, App, ClickEvent, Context, IntoElement, ParentElement as _,
    Styled as _, WeakEntity, Window,
};

use rho_ui_core::Kind;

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
        let kind = self.own_kind().unwrap_or(Kind::Session);
        let surfaces: Vec<Surface> = Surface::in_menu(kind)
            .filter(|&surface| self.lacks(surface).is_none())
            .collect();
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
}

/// The menu's items: `surfaces`, each opening in the right panel, then
/// the added directories, named by their label, opening their list.
fn menu_items(
    mut menu: PopupMenu,
    view: &WeakEntity<SessionView>,
    surfaces: &[Surface],
    dirs: Option<(String, WeakEntity<AddedDirs>)>,
) -> PopupMenu {
    for &surface in surfaces {
        let view = view.clone();
        menu = menu.item(
            PopupMenuItem::new(surface.label())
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
