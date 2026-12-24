//! Trust in projects' hooks, as rho keeps it: a session's is what the
//! environment it opened in says, else the daemon's setting, and a prompt
//! whose environment says otherwise than its session is refused.

use rho_protocol::{ClientEnvironment, ErrorCode, ProjectTrustMismatch, RpcError};

use super::{FakeDaemon, FakeSession};
use crate::{agent_settings::SettingValue, daemon::hook_trust::TRUST_PROJECT_HOOKS, HookTrust};

/// How a session a client in `environment` opens trusts its project's hooks,
/// while the setting says `setting`: a client that doesn't know that trusts
/// none.
pub(super) fn of(environment: &ClientEnvironment, setting: HookTrust) -> HookTrust {
    HookTrust::of(environment).unwrap_or(if environment.knows_hooks_setting() {
        setting
    } else {
        HookTrust::Untrusted
    })
}

impl FakeSession {
    /// Refuses a prompt from `environment` if its trust isn't the
    /// session's, naming the variable as rho does.
    pub(super) fn refuse_other_hook_trust(
        &self,
        environment: &ClientEnvironment,
    ) -> Result<(), RpcError> {
        let own = self.hook_trust.unwrap_or_default();
        let theirs = of(environment, own);
        if own == theirs {
            return Ok(());
        }
        let only = |trust| {
            (trust == HookTrust::Trusted)
                .then(|| TRUST_PROJECT_HOOKS.to_owned())
                .into_iter()
                .collect()
        };
        let mismatch = ProjectTrustMismatch {
            session_only: only(own),
            client_only: only(theirs),
        };
        let data = serde_json::to_value(mismatch).expect("a mismatch is plain JSON");
        let message = "the client's project trust is not the session's";
        Err(RpcError::new(ErrorCode::ProjectTrustMismatch, message).with_data(data))
    }
}

impl FakeDaemon {
    /// How session `id` trusts its project's hooks, once it is open.
    pub fn session_hook_trust(&self, id: &str) -> Option<HookTrust> {
        self.service.lock().sessions.get(id)?.hook_trust
    }

    /// Has the daemon trust projects' hooks or not, as another client does.
    pub fn trust_hooks(&self, trust: HookTrust) {
        let value = SettingValue::Bool(trust == HookTrust::Trusted);
        self.edit_agent_setting(HookTrust::SETTING, value);
    }
}
