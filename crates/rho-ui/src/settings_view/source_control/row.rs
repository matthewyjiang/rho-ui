//! What a forge's row lets a person change of it: to turn off the built-in
//! extension that connects it.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    setting::RenderOptions,
    Sizable as _,
};
use gpui_kit::{Anchor, App, Entity, IntoElement, SharedString, Styled as _, Window};
use rho_ui_core::{ExtensionEntry, ExtensionOrigin};

use crate::menus::DropdownMenu as _;
use crate::{
    forge::{self, Forges},
    machines::MachineId,
};

/// The machine whose forges the page shows.
#[derive(Clone)]
pub(super) struct Where {
    pub(super) machine: MachineId,
    /// What the page calls it.
    pub(super) place: String,
    pub(super) forges: Entity<Forges>,
}

impl Where {
    /// Turns the built-in `extension` on or off, whichever it isn't.
    pub(super) fn switch(&self, extension: &ExtensionEntry, window: &mut Window, cx: &mut App) {
        forge::switch(&self.forges, &self.machine, extension, |_| (), window, cx);
    }
}

/// The menu at the end of `host`'s row, if a built-in `extension` connects
/// it.
pub(super) fn menu(
    host: &str,
    extension: Option<&ExtensionEntry>,
    target: &Where,
    options: &RenderOptions,
) -> Option<impl IntoElement> {
    let extension = extension.filter(|it| it.origin == ExtensionOrigin::BuiltIn)?;
    let (extension, target) = (extension.clone(), target.clone());
    Some(
        Button::new(SharedString::from(format!("source-control-{host}-menu")))
            .ghost()
            .with_size(options.size())
            .icon(Lucide::Ellipsis)
            .mr(-crate::settings_view::controls::DOTS_INSET)
            .accessibility_label(format!("{host} actions"))
            .tooltip("More actions")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let (target, extension) = (target.clone(), extension.clone());
                let label = format!("Turn off {}", extension.display_name);
                menu.item(
                    crate::menus::action(label, Lucide::Power)
                        .on_click(move |_, window, cx| target.switch(&extension, window, cx)),
                )
            }),
    )
}
