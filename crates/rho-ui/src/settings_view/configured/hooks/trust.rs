//! The switch that has a machine's sessions trust their projects' hooks,
//! which rho skips otherwise. Turning it on asks first, as it lets every
//! project opened there run commands. Where the environment the sessions
//! run in says, the switch shows that and is held.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    setting::{SettingField, SettingItem},
    switch::Switch,
    Disableable as _, Sizable as _,
};
use gpui_kit::{App, Entity, SharedString};
use rho_ui_core::HookTrust;

use crate::{
    configured::Configured,
    confirm::{Confirmation, Stakes},
    machines::MachineId,
};

/// The row's ID, which Settings reveals it by.
pub(in crate::settings_view) const ROW: &str = "hook-trust";

/// `machine`'s switch, `place` naming it in a sentence, while it is
/// connected.
pub(in crate::settings_view) fn item(
    machine: &MachineId,
    place: &str,
    configured: &Entity<Configured>,
    cx: &App,
) -> Option<SettingItem> {
    let standing = configured.read(cx).hook_trust(machine)?;
    let held = standing.by_environment;
    let mut description =
        format!("Hooks in any project opened on {place} can run commands as you.");
    description.push_str(if held {
        " Set by RHO_TRUST_PROJECT_HOOKS in the environment."
    } else {
        " Applies to sessions opened from now on."
    });
    let machine = machine.clone();
    let place = SharedString::from(place.to_owned());
    let field = SettingField::<SharedString>::render(move |options, _, _| {
        let (machine, place) = (machine.clone(), place.clone());
        Switch::new("hook-trust-switch")
            .accessibility_label(TITLE)
            .checked(standing.trust == HookTrust::Trusted)
            .with_size(options.size())
            .disabled(held)
            .on_click(move |on: &bool, window, cx| {
                let choose = {
                    let machine = machine.clone();
                    move |trust, cx: &mut App| Configured::set_hook_trust(&machine, trust, cx)
                };
                if *on {
                    question(&place).ask(window, cx, move |_, cx| choose(HookTrust::Trusted, cx));
                } else {
                    choose(HookTrust::Untrusted, cx);
                }
            })
    });
    Some(
        SettingItem::new(TITLE, field)
            .id(ROW)
            .description(description)
            .keywords(["RHO_TRUST_PROJECT_HOOKS"]),
    )
}

const TITLE: &str = "Trust projects' hooks";

/// What turning the switch on asks.
fn question(place: &str) -> Confirmation {
    Confirmation {
        icon: Lucide::TriangleAlert,
        stakes: Stakes::Change,
        title: format!("Trust projects' hooks on {place}?").into(),
        consequence: "Any project you open there, including ones you clone or pull later, can \
                      then run its hooks' commands as you, without asking, some as soon as a \
                      session opens. Sessions already open keep the hooks they have until they \
                      reopen."
            .into(),
        confirm: "Trust hooks".into(),
    }
}
