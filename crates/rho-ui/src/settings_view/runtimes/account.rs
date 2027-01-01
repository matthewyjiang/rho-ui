//! The account belongs to the program on the selected machine, not to Rho.
use super::{runtime_id, Agent, MachineId, SettingsView};
use crate::{
    auths::agents::Status,
    confirm::{Confirmation, Stakes},
    machines::place,
};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::Button,
    h_flex,
    setting::{SettingField, SettingItem},
    Disableable as _, Sizable as _,
};
use gpui_kit::{App, ParentElement as _, SharedString, Styled as _};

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
            Status::Known(_) => return None,
            Status::Account { label,can_logout:false,.. } => {
                return Some(super::super::nothing("Account").description(label.clone()));
            }
            Status::Account { label,.. } | Status::SigningOut(label) => {
                let busy=matches!(state,Status::SigningOut(_));
                let daemon = self.rho_settings(cx).daemon(&machine)?;
                let account = label.clone();
                let title:SharedString=format!("Sign out of {name}?").into();
                let consequence:SharedString = format!(
                    "This signs {account} out of {name} on {place_name}, including outside Rho. \
                     Existing sessions stay, and you can sign in again anytime."
                ).into();
                let field=SettingField::<SharedString>::render(move |options,_,_|{
                    let (auths,daemon)=(auths.clone(),daemon.clone());
                    let (machine,account)=(machine.clone(),account.clone());
                    let (title,consequence)=(title.clone(),consequence.clone());
                    let button = Button::new(format!("runtime-logout-{id}"))
                        .outline().with_size(options.size()).label("Sign out…")
                        .loading(busy).disabled(busy)
                        .on_click(move |_,window,cx|{
                            let (auths,daemon)=(auths.clone(),daemon.clone());
                            let (machine,account)=(machine.clone(),account.clone());
                            Confirmation {
                                icon:Lucide::KeyRound,
                                stakes:Stakes::Loss,
                                title:title.clone(),
                                consequence:consequence.clone(),
                                confirm:"Sign out".into(),
                            }.ask(window,cx,move |_,cx|{
                                auths.update(cx,|auths,cx|auths.logout_agent(machine,daemon,runtime,account,cx));
                            });
                        });
                    h_flex().w_full().justify_end().child(button)
                });
                return Some(SettingItem::new("Account",field).description(label.clone()));
            }
            Status::Changed=>format!(
                "The {name} account on {place_name} changed, so nothing was signed out. \
                 Review the current account before trying again."
            ),
            Status::StillSignedIn=>format!(
                "{name} is still signed in on {place_name}. Try again, or sign out in {name} directly."
            ),
            Status::Unconfirmed=>format!(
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
