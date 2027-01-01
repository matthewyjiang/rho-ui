//! The sidebar’s New menu and the three choices it shares with the empty page.

use gpui_kit::assets::IconName;
use gpui_kit::base::actions::SelectDown;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    empty::Empty,
    h_flex,
    kbd::Kbd,
    menu::PopupMenuItem,
    scroll::ScrollableElement as _,
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, rems, Action, AnyElement, App, FocusHandle, Focusable as _, IntoElement,
    ParentElement as _, Rems, Styled as _, Window,
};
use rho_ui_core::BotFace;

use crate::{
    bot_face,
    design::{space, CHROME},
    menus::DropdownMenu as _,
    sidebar::LEAD_ICON,
    window_fit::{is_short, popup_room},
    NewBot, NewLead, NewSession,
};

struct Choice {
    name: &'static str,
    caption: &'static str,
    card: &'static str,
    icon: fn(Rems) -> AnyElement,
    action: Box<dyn Action>,
}

fn choices() -> [Choice; 3] {
    [
        Choice {
            name: "Session",
            caption: "Work on one task with an agent",
            card: "empty-new-session",
            icon: |size| {
                Icon::new(IconName::MessageSquare)
                    .size(size)
                    .into_any_element()
            },
            action: Box::new(NewSession),
        },
        Choice {
            name: "Lead",
            caption: "Runs a team of agents for you",
            card: "empty-new-lead",
            icon: |size| Icon::new(LEAD_ICON).size(size).into_any_element(),
            action: Box::new(NewLead),
        },
        Choice {
            name: "Bot",
            caption: "Your personal assistant",
            card: "empty-new-bot",
            icon: |size| {
                h_flex()
                    .size(size)
                    .flex_shrink_0()
                    .justify_center()
                    .child(bot_face::face(BotFace::Cat, rems(size.0 * 1.25)))
                    .into_any_element()
            },
            action: Box::new(NewBot),
        },
    ]
}

fn label(
    name: &'static str,
    caption: &'static str,
    shortcut: Option<Kbd>,
    cx: &App,
) -> impl IntoElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_0p5()
        .text_left()
        .whitespace_normal()
        .child(
            h_flex()
                .justify_between()
                .text_sm()
                .line_height(rems(1.))
                .child(name)
                .children(shortcut.map(|key| {
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(key.appearance(false))
                })),
        )
        .child(
            div()
                .text_xs()
                .line_height(rems(0.875))
                .text_color(cx.theme().muted_foreground)
                .child(caption),
        )
}

pub(crate) fn button() -> impl IntoElement {
    Button::new("new")
        .ghost()
        .with_size(CHROME)
        .icon(IconName::Plus)
        .accessibility_label("New")
        .dropdown_menu(|menu, window, cx| {
            // Kit starts with no selection. Target this menu once its focus path exists.
            let focus = menu.focus_handle(cx);
            window.defer(cx, move |window, cx| {
                focus.dispatch_action(&SelectDown, window, cx);
            });
            let width = popup_room(window)
                .width
                .min(rems(20.).to_pixels(window.rem_size()));
            // Kit gives each custom item its intrinsic width. Bound it inside the
            // menu inset and row padding so the caption wraps before the edge.
            let inset = (space::PART + space::SIBLING).to_pixels(window.rem_size());
            let content = (width - inset * 2.).max(gpui_kit::Pixels::ZERO);
            let menu = menu.accessibility_label("New").min_w(width).max_w(width);
            let menu = choices().into_iter().fold(menu, |menu, choice| {
                menu.item(menu_item(
                    choice.name,
                    choice.caption,
                    choice.icon,
                    choice.action,
                    content,
                ))
            });
            menu.separator().item(menu_item(
                "Project",
                "Clone a repo or open a folder",
                |size| Icon::new(IconName::Folder).size(size).into_any_element(),
                Box::new(crate::keys::AddProject),
                content,
            ))
        })
}

#[expect(
    clippy::disallowed_methods,
    reason = "New requires an icon here and lays its shortcut above a wrapping caption"
)]
fn menu_item(
    name: &'static str,
    caption: &'static str,
    icon: fn(Rems) -> AnyElement,
    action: Box<dyn Action>,
    content: gpui_kit::Pixels,
) -> PopupMenuItem {
    // The key belongs on the title line so the caption can wrap across the full row.
    let binding = action.boxed_clone();
    PopupMenuItem::element(move |window, cx| {
        let shortcut = Kbd::binding_for_action(binding.as_ref(), Some("RhoApp"), window);
        h_flex()
            .gap(space::GROUP)
            .min_w_0()
            .w(content)
            .px(space::PART)
            .pt_1p5()
            .pb(space::SIBLING)
            .child(icon(rems(1.25)))
            .child(label(name, caption, shortcut, cx))
    })
    .accessibility_label(name)
    .on_click(move |_, window, cx| {
        window.dispatch_action(action.boxed_clone(), cx);
    })
}

pub(crate) fn empty(root: &FocusHandle, window: &Window, cx: &App) -> impl IntoElement {
    let rows = div()
        .grid()
        .grid_cols(1)
        .grid_rows_min_content(3)
        .w_full()
        .max_w(rems(23.75))
        .gap(space::SIBLING)
        .flex_shrink_0()
        .children(choices().into_iter().map(|choice| {
            let root = root.clone();
            Button::new(choice.card)
                .secondary()
                .accessibility_label(format!("{}: {}", choice.name, choice.caption))
                .w_full()
                .h_auto()
                .p(space::GROUP)
                .child(
                    h_flex()
                        .w_full()
                        .gap(space::GROUP)
                        .child((choice.icon)(rems(1.5)))
                        .child(label(choice.name, choice.caption, None, cx)),
                )
                .on_click(move |_, window, cx| {
                    root.dispatch_action(choice.action.as_ref(), window, cx);
                })
        }));
    let page = window.viewport_size();
    let picture = (!is_short(window) || page.height > page.width).then(|| {
        // Keep the landscape’s 270 × 90 aspect ratio when the column narrows.
        v_flex()
            .w_full()
            .max_w(rems(33.75))
            .aspect_ratio(3.)
            .child(crate::brand::landscape(cx))
    });
    v_flex().size_full().overflow_y_scrollbar().child(
        Empty::new()
            .min_h_full()
            .p(space::GROUP)
            .children(picture)
            .child(rows),
    )
}
