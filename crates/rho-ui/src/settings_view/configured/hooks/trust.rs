//! The switch that has a machine's sessions trust their projects' hooks,
//! which rho skips otherwise. Turning it on asks first, as it lets every
//! project on it run commands. Where the environment the sessions
//! run in says, the switch shows that and is held.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    setting::{SettingField, SettingItem},
    switch::Switch,
    v_flex, Disableable as _, Sizable as _,
};
use gpui_kit::{div, rems, App, Entity, ParentElement as _, SharedString, Styled as _, Window};
use rho_ui_core::HookTrust;

use super::super::Shown;
use crate::{
    confirm::{Confirmation, Stakes},
    design::problem_line,
    machines::MachineId,
    rho_settings::{HookSwitch, RhoSettings},
    settings_view::{outdated_item, space, CONTROL_REMS},
};

/// The row's ID, which Settings reveals it by.
pub(in crate::settings_view) const ROW: &str = "hook-trust";

/// The switch of the machine `shown`, once its rho's settings are read.
pub(in crate::settings_view) fn item(
    shown: &Shown<'_>,
    settings: &Entity<RhoSettings>,
    cx: &App,
) -> Option<SettingItem> {
    let machine = shown.machine;
    let place = shown.place();
    let (trust, held) = match settings.read(cx).hook_switch(machine) {
        HookSwitch::Unread => return None,
        HookSwitch::TooOld => {
            let text = format!("Update Rho on {place} to trust projects' hooks.");
            return Some(outdated_item("hook-trust-too-old", text, machine).id(ROW));
        }
        HookSwitch::Unset => (HookTrust::Untrusted, false),
        HookSwitch::Chosen(trust) => (trust, false),
        HookSwitch::ByEnvironment(trust) => (trust, true),
    };
    let does = match trust {
        HookTrust::Trusted => format!("Hooks in any project on {place} can run commands as you."),
        HookTrust::Untrusted => {
            format!("Projects' hooks don't run on {place}, including ones that block commands.")
        }
    };
    let from = if held {
        "Set by RHO_TRUST_PROJECT_HOOKS in the environment."
    } else {
        "Applies to sessions opened from now on."
    };
    let (machine, settings) = (machine.clone(), settings.clone());
    let place = SharedString::from(place);
    let field = SettingField::<SharedString>::render(move |options, _, cx| {
        let problem = settings.read(cx).hook_trust_problem(&machine);
        let (machine, settings, place) = (machine.clone(), settings.clone(), place.clone());
        let switch = Switch::new("hook-trust-switch")
            .accessibility_label(TITLE)
            .checked(trust == HookTrust::Trusted)
            .with_size(options.size())
            .disabled(held)
            .on_click(move |on: &bool, window, cx| {
                let (machine, settings) = (machine.clone(), settings.clone());
                if *on {
                    ask(&place, machine, settings, window, cx);
                } else {
                    settings.update(cx, |settings, cx| {
                        settings.set_hook_trust(&machine, HookTrust::Untrusted, cx);
                    });
                }
            });
        v_flex()
            .items_end()
            .gap(space::PART)
            .child(switch)
            .children(problem.map(|why| {
                div()
                    .max_w(rems(CONTROL_REMS))
                    .child(problem_line("hook-trust-problem", why, cx))
            }))
    });
    Some(
        SettingItem::new(TITLE, field)
            .id(ROW)
            .description(format!("{does} {from}"))
            .keywords(["RHO_TRUST_PROJECT_HOOKS", "behavior.trust_project_hooks"]),
    )
}

const TITLE: &str = "Trust projects' hooks";

/// Asks whether to trust projects' hooks on `machine`, which a sentence
/// names `place`, and trusts them if so.
pub(crate) fn ask(
    place: &str,
    machine: MachineId,
    settings: Entity<RhoSettings>,
    window: &mut Window,
    cx: &mut App,
) {
    question(place).ask(window, cx, move |_, cx| {
        settings.update(cx, |settings, cx| {
            settings.set_hook_trust(&machine, HookTrust::Trusted, cx);
        });
    });
}

fn question(place: &str) -> Confirmation {
    Confirmation {
        icon: Lucide::TriangleAlert,
        stakes: Stakes::Change,
        title: format!("Trust projects' hooks on {place}?").into(),
        consequence: format!(
            "Any project on {place}, including ones cloned later, can then run its hooks' \
             commands as you, without asking. This covers every session on {place}, also from \
             the terminal and linked machines. Sessions open now run without them until they reopen."
        )
        .into(),
        confirm: "Trust hooks".into(),
    }
}
