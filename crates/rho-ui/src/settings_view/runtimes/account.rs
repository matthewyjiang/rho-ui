//! The account belongs to the program on the selected machine, not to Rho.
use super::{runtime_id, space, Agent, MachineId, SettingsView};
use crate::{
    auths::{agents::Status, Auths},
    confirm::{Confirmation, Stakes},
    machines::place,
};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::Button,
    h_flex,
    setting::{SettingField, SettingItem},
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::{div, App, Entity, ParentElement as _, SharedString, Styled as _, Window};
use rho_ui_core::{Daemon, Runtime};

#[derive(Clone)]
struct SignOut {
    auths: Entity<Auths>,
    daemon: Daemon,
    machine: MachineId,
    runtime: Runtime,
    account: SharedString,
}

impl SignOut {
    fn ask(&self, name: &str, place: &str, window: &mut Window, cx: &mut App) {
        let Self {
            auths,
            daemon,
            machine,
            runtime,
            account,
        } = self.clone();
        Confirmation {
            icon: Lucide::KeyRound,
            stakes: Stakes::Loss,
            title: format!("Sign out of {name}?").into(),
            consequence: format!(
                "This signs {account} out of {name} on {place}, including outside Rho. \
                 Existing sessions stay, and you can sign in again anytime."
            )
            .into(),
            confirm: "Sign out".into(),
        }
        .ask(window, cx, move |_, cx| {
            auths.update(cx, |auths, cx| {
                auths.logout_agent(machine, daemon, runtime, account, cx);
            });
        });
    }
}

impl SettingsView {
    pub(super) fn runtime_account(
        &self,
        machine: &MachineId,
        agent: &Agent,
        cx: &App,
    ) -> Option<SettingItem> {
        let auths = self.providers.auths.clone();
        let runtime = agent.runtime;
        let state = auths.read(cx).agent_status(machine, runtime)?;
        let name = agent.name.clone();
        let place_name = place(machine, &self.machine_list.read(cx).spoken_label(machine));
        let machine = machine.clone();
        let id = runtime_id(runtime);
        let why = match state {
            Status::Known(_) | Status::Expired(_) => return None,
            Status::Account {
                label,
                can_logout: false,
            } => {
                return Some(super::super::nothing("Account").description(label.clone()));
            }
            Status::Account { label, .. } | Status::SigningOut(label) => {
                let busy = matches!(state, Status::SigningOut(_));
                let sign_out = SignOut {
                    auths: auths.clone(),
                    daemon: self.rho_settings(cx).daemon(&machine)?,
                    machine,
                    runtime,
                    account: label.clone(),
                };
                let row = SettingItem::render(move |options, _, cx| {
                    let address = div()
                        .truncate()
                        .text_color(cx.theme().muted_foreground)
                        .child(sign_out.account.clone());
                    let sign_out = sign_out.clone();
                    let (name, place) = (name.clone(), place_name.clone());
                    let button = Button::new(format!("runtime-logout-{id}"))
                        .outline()
                        .with_size(options.size())
                        .label("Sign out…")
                        .loading(busy)
                        .disabled(busy)
                        .on_click(move |_, window, cx| sign_out.ask(&name, &place, window, cx));
                    h_flex()
                        .w_full()
                        .gap(space::GROUP)
                        .text_sm()
                        .child(v_flex().flex_1().min_w_0().child("Account").child(address))
                        .child(button.flex_shrink_0())
                });
                return Some(row.keywords(["Account", "Sign out"]));
            }
            Status::Changed => format!(
                "The {name} account on {place_name} changed, so nothing was signed out. \
                 Review the current account before trying again."
            ),
            Status::StillSignedIn => format!(
                "{name} is still signed in on {place_name}. \
                 Try again, or sign out in {name} directly."
            ),
            Status::Unconfirmed => format!(
                "Couldn't confirm whether {name} signed out on {place_name}. \
                 Check its status before trying again."
            ),
        };
        let checking = auths.read(cx).is_checking(&machine, runtime);
        let field = SettingField::<SharedString>::render(move |options, _, _| {
            let (auths, machine) = (auths.clone(), machine.clone());
            Button::new(format!("runtime-account-refresh-{id}"))
                .outline()
                .with_size(options.size())
                .label("Refresh")
                .loading(checking)
                .disabled(checking)
                .on_click(move |_, _, cx| {
                    auths.update(cx, |auths, cx| auths.check_agent(&machine, runtime, cx));
                })
        });
        Some(SettingItem::new("Account", field).description(why))
    }
}
