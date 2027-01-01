//! Menus and popovers that fit a phone's page. GPUI Kit 1.1.0 caps the
//! height of a menu only past 20 items, or where asked, and never a
//! popover's, so one runs off a phone held on its side, its last items out
//! of reach. The app's menus open through here: [`DropdownMenu`] stands in
//! for Kit's trait, and a context menu's builder calls [`fit`].
//! A popover goes through [`fit_popover`].

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::Button,
    menu::{self, PopupMenu, PopupMenuItem},
    popover::Popover,
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::{Anchor, Context, IntoElement, ParentElement as _, Rems, Styled as _, Window};

use crate::{
    design::space,
    window_fit::{popup_room, Room},
};

pub(crate) fn delete() -> PopupMenuItem {
    PopupMenuItem::new("Delete…").icon(Lucide::Trash)
}

pub(crate) fn remove() -> PopupMenuItem {
    PopupMenuItem::new("Remove…").icon(Lucide::Trash)
}

pub(crate) fn update() -> PopupMenuItem {
    PopupMenuItem::new("Update").icon(Lucide::CircleArrowUp)
}

pub(crate) fn rename() -> PopupMenuItem {
    PopupMenuItem::new("Rename…").icon(Lucide::Pencil)
}

pub(crate) fn edit() -> PopupMenuItem {
    PopupMenuItem::new("Edit…").icon(Lucide::Pencil)
}

pub(crate) fn bot_settings() -> PopupMenuItem {
    PopupMenuItem::new("Bot settings").icon(Lucide::Settings)
}

/// `menu`, no taller than a phone's page has room for: the rest scrolls.
#[expect(
    clippy::disallowed_methods,
    reason = "one of the two places that cap a menu"
)]
pub(crate) fn fit(menu: PopupMenu, window: &Window) -> PopupMenu {
    match Room::of(window) {
        Room::Page => menu.scrollable(true).max_h(popup_room(window).height),
        Room::Sides => menu,
    }
}

/// `menu`, no taller than `most`, nor than a phone's page has room for: the
/// rest scrolls.
#[expect(
    clippy::disallowed_methods,
    reason = "one of the two places that cap a menu"
)]
pub(crate) fn fit_within(menu: PopupMenu, most: Rems, window: &Window) -> PopupMenu {
    let most = most.to_pixels(window.rem_size());
    menu.scrollable(true).max_h(match Room::of(window) {
        Room::Page => most.min(popup_room(window).height),
        Room::Sides => most,
    })
}

/// `popover`, no larger than a phone's page has room for. Its content gives
/// way to that: a list in it that scrolls and may shrink, or all of it, in
/// [`scrolled`].
pub(crate) fn fit_popover(popover: Popover, window: &Window) -> Popover {
    match Room::of(window) {
        Room::Page => {
            let room = popup_room(window);
            popover.max_w(room.width).max_h(room.height)
        }
        Room::Sides => popover,
    }
}

/// The `content` of a popover that [`fit_popover`] keeps in the window, all
/// of which scrolls.
pub(crate) fn scrolled(content: impl IntoElement) -> impl IntoElement {
    // Room for a control's focus ring, which scrolling clips. The margin is on
    // a box of its own: Kit's scroll area leaves its content's inside it.
    v_flex().min_h_0().m(-space::PART).child(
        v_flex()
            .min_h_0()
            .p(space::PART)
            .overflow_y_scrollbar()
            .child(content),
    )
}

/// Kit's `DropdownMenu`, whose menus [`fit`].
#[expect(
    clippy::disallowed_methods,
    reason = "the one place that opens Kit's dropdown menus"
)]
pub(crate) trait DropdownMenu: menu::DropdownMenu {
    fn dropdown_menu(
        self,
        build: impl Fn(PopupMenu, &mut Window, &mut Context<'_, PopupMenu>) -> PopupMenu + 'static,
    ) -> impl IntoElement {
        DropdownMenu::dropdown_menu_with_anchor(self, Anchor::TopLeft, build)
    }

    fn dropdown_menu_with_anchor(
        self,
        anchor: Anchor,
        build: impl Fn(PopupMenu, &mut Window, &mut Context<'_, PopupMenu>) -> PopupMenu + 'static,
    ) -> impl IntoElement {
        let build = Rc::new(build);
        menu::DropdownMenu::dropdown_menu_with_anchor(self, anchor, move |menu, window, cx| {
            let (first, build) = (Rc::clone(&build), Rc::clone(&build));
            let mut height = window.viewport_size().height;
            // Kit makes a menu once, as it opens, for the page of then.
            cx.observe_window_bounds(window, move |menu, window, cx| {
                let now = window.viewport_size().height;
                if now < height && Room::of(window) == Room::Page {
                    height = now;
                    menu.rebuild(window, cx, |menu, window, cx| {
                        build(fit(menu, window), window, cx)
                    });
                }
            })
            .detach();
            first(fit(menu, window), window, cx)
        })
    }
}

impl DropdownMenu for Button {}
