//! The controls of a row that is a file, on the Prompts and Skills pages: how
//! it stands, the button that opens its dialog, and, for one the user can
//! delete, its menu with Delete….

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::PopupMenuItem,
    setting::RenderOptions,
    spinner::Spinner,
    ActiveTheme as _, Sizable as _,
};
use gpui_kit::{
    div, prelude::FluentBuilder as _, rems, Anchor, App, Div, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};

use super::{status_mark, Mark, CONTROL_REMS};
use crate::{design::space, menus::DropdownMenu as _, window_fit::Room};

/// Opens a dialog.
pub(super) type Open = Rc<dyn Fn(&mut Window, &mut App)>;

/// A row's button that opens a dialog.
#[derive(Clone)]
pub(super) struct Opens {
    pub(super) label: &'static str,
    pub(super) open: Open,
}

/// What a row's controls draw from.
pub(super) struct Controls {
    /// Its element IDs' start.
    pub(super) ids: SharedString,
    /// The row's title, which its controls' labels name.
    pub(super) name: String,
    pub(super) status: Option<(Mark, &'static str)>,
    pub(super) opens: Option<Opens>,
    /// Asks before deleting it, for one the user can delete.
    pub(super) deletion: Option<Open>,
    /// Whether its deletion is on its way.
    pub(super) deleting: bool,
}

impl Controls {
    fn id(&self, part: &str) -> SharedString {
        SharedString::from(format!("{}/{part}", self.ids))
    }

    pub(super) fn render(&self, options: &RenderOptions, window: &Window, cx: &App) -> Div {
        let controls = h_flex()
            .w(rems(CONTROL_REMS))
            .max_w_full()
            .gap(space::SIBLING)
            .map(|this| match Room::of(window) {
                Room::Sides => this.justify_end(),
                Room::Page => this,
            });
        let name = &self.name;
        if self.deleting {
            return controls.child(
                h_flex()
                    .id(self.id("status"))
                    .test_support()
                    .aria_label(format!("{name}: Deleting…"))
                    .gap(space::PART)
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(Spinner::new().small())
                    .child("Deleting…"),
            );
        }
        // The status stands at the start of the column, the buttons at its end.
        let status = self.status.map(|(mark, text)| {
            let label = format!("{name}: {text}");
            div()
                .flex_1()
                .min_w_0()
                .child(status_mark(self.id("status"), label, mark, text, cx))
        });
        let opener = self.opens.clone().map(|Opens { label, open }| {
            Button::new(self.id("open"))
                .outline()
                .with_size(options.size())
                .label(label)
                .accessibility_label(format!("{label} {name}"))
                .on_click(move |_, window, cx| open(window, cx))
        });
        controls
            .children(status)
            .children(opener)
            .children(self.menu(options))
    }

    fn menu(&self, options: &RenderOptions) -> Option<impl IntoElement> {
        let deletion = self.deletion.clone()?;
        Some(delete_menu(self.id("menu"), &self.name, deletion, options))
    }
}

/// The button of the menu of what is called `name`.
pub(super) fn more_button(id: SharedString, name: &str) -> Button {
    Button::new(id)
        .ghost()
        .icon(Lucide::Ellipsis)
        .accessibility_label(format!("{name} actions"))
        .tooltip("More actions")
}

/// The ⋯ menu of `name`'s row, whose Delete… does `deletion`.
pub(super) fn delete_menu(
    id: SharedString,
    name: &str,
    deletion: Open,
    options: &RenderOptions,
) -> impl IntoElement + use<> {
    more_button(id, name)
        .with_size(options.size())
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let deletion = Rc::clone(&deletion);
            menu.item(
                PopupMenuItem::new("Delete…").on_click(move |_, window, cx| deletion(window, cx)),
            )
        })
}
