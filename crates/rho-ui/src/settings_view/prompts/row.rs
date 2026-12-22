//! A row's controls on the Prompts page: how it stands, the button that
//! opens its dialog, and, for a file, its menu with Delete….

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    setting::RenderOptions,
    spinner::Spinner,
    ActiveTheme as _, Sizable as _,
};
use gpui_kit::{
    div, prelude::FluentBuilder as _, rems, Anchor, App, Div, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window,
};
use rho_ui_core::agent_settings::ConfigRevision;

use super::dialogs::Open;
use crate::{
    configured::{Configured, GlobalFile},
    confirm::{Confirmation, Stakes},
    design::space,
    machines::MachineId,
    settings_view::{status_mark, Mark, CONTROL_REMS},
    window_fit::Room,
};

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
    pub(super) deletion: Option<Deletion>,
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
        let menu = Button::new(self.id("menu"))
            .ghost()
            .with_size(options.size())
            .icon(Lucide::Ellipsis)
            .accessibility_label(format!("{} actions", self.name))
            .tooltip("More actions")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let deletion = deletion.clone();
                menu.item(
                    PopupMenuItem::new("Delete…")
                        .on_click(move |_, window, cx| deletion.confirm(window, cx)),
                )
            });
        Some(menu)
    }
}

/// Deleting one of the user's global files, as the page showed it.
#[derive(Clone)]
pub(super) struct Deletion {
    /// What the confirmation asks, and says it does.
    pub(super) title: String,
    pub(super) effect: String,
    pub(super) machine: MachineId,
    pub(super) file: GlobalFile,
    pub(super) revision: ConfigRevision,
    pub(super) configured: Entity<Configured>,
}

impl Deletion {
    /// Asks first; the daemon deletes the file only once the user confirms.
    fn confirm(&self, window: &mut Window, cx: &mut App) {
        let Self {
            title,
            effect,
            machine,
            file,
            revision,
            configured,
        } = self.clone();
        Confirmation {
            icon: Lucide::Trash,
            stakes: Stakes::Loss,
            title: title.into(),
            consequence: effect.into(),
            confirm: "Delete".into(),
        }
        .ask(window, cx, move |_, cx| {
            configured.update(cx, |configured, cx| {
                configured.delete_global_file(&machine, file, revision, cx);
            });
        });
    }
}
