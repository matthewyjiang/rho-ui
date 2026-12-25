//! Whether a machine's sessions trust their projects' hooks: rho's own
//! setting, which it changes only through a request of its own, as a hook
//! runs commands as the user.

use gpui_kit::{Context, SharedString};
use rho_ui_core::{
    agent_settings::{SettingChange, SettingKey, SettingValue},
    HookTrust,
};

use super::{Loaded, RhoSettings, Write};
use crate::machines::MachineId;

/// What is known of a machine's switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HookSwitch {
    /// Its settings aren't read, or can't be.
    Unread,
    /// Its rho is from before the setting.
    TooOld,
    /// Nobody chose yet, so sessions don't trust them.
    Unset,
    /// As someone chose.
    Chosen(HookTrust),
    /// The environment the sessions rho-ui opens there run in says so, over
    /// the setting.
    ByEnvironment(HookTrust),
}

impl HookSwitch {
    /// How sessions opened now trust their projects' hooks, as far as is
    /// known.
    pub(crate) fn trust(self) -> Option<HookTrust> {
        match self {
            Self::Unread => None,
            Self::TooOld | Self::Unset => Some(HookTrust::Untrusted),
            Self::Chosen(trust) | Self::ByEnvironment(trust) => Some(trust),
        }
    }

    /// Whether sessions opened now trust their projects' hooks, for sure.
    pub(crate) fn is_trusted(self) -> bool {
        self.trust() == Some(HookTrust::Trusted)
    }
}

impl RhoSettings {
    /// `machine`'s switch.
    pub(crate) fn hook_switch(&self, machine: &MachineId) -> HookSwitch {
        let Some(entry) = self.entry(machine) else {
            return HookSwitch::Unread;
        };
        if let Some(trust) = entry.daemon.environment_hook_trust() {
            return HookSwitch::ByEnvironment(trust);
        }
        let Loaded::Ready(settings) = &entry.loaded else {
            return HookSwitch::Unread;
        };
        let key = SettingKey::new(HookTrust::SETTING);
        if settings.spec(&key).is_none() {
            return HookSwitch::TooOld;
        }
        match settings.value(&key) {
            None => HookSwitch::Unset,
            Some(value) => HookSwitch::Chosen((*value == SettingValue::Bool(true)).into()),
        }
    }

    /// Why the last [`Self::set_hook_trust`] on `machine` didn't land.
    pub(crate) fn hook_trust_problem(&self, machine: &MachineId) -> Option<SharedString> {
        let key = SettingKey::new(HookTrust::SETTING);
        let problem = self.problems.get(machine, &key)?;
        Some(problem.why.clone())
    }

    /// Has `machine`'s sessions, whoever opens them from now on, trust their
    /// projects' hooks or not. It shows once the daemon says it changed.
    pub(crate) fn set_hook_trust(
        &mut self,
        machine: &MachineId,
        trust: HookTrust,
        cx: &mut Context<'_, Self>,
    ) {
        let key = SettingKey::new(HookTrust::SETTING);
        self.problems.drop(machine, &key);
        cx.notify();
        let Some(daemon) = self.daemon(machine) else {
            return;
        };
        let machine = machine.clone();
        cx.spawn(async move |this, cx| {
            let Err(error) = daemon.set_hook_trust(trust).await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let change = SettingChange::Set {
                    key,
                    value: SettingValue::Bool(trust == HookTrust::Trusted),
                };
                let write = Write {
                    change,
                    answer: None,
                };
                this.refuse(&machine, vec![write], &error.to_string().into(), cx);
                // Another client may have set it so meanwhile.
                this.drop_moot(&machine);
            });
        })
        .detach();
    }
}
