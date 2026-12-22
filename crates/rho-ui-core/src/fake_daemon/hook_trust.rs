//! Trust in projects' hooks, as rho keeps it: a session's is that of the
//! environment it opened in, and a prompt from another is refused.

use rho_protocol::{ClientEnvironment, ErrorCode, ProjectTrustMismatch, RpcError};

use super::{FakeDaemon, FakeSession};
use crate::daemon::hook_trust::TRUST_PROJECT_HOOKS;
use crate::HookTrust;

/// How a client in `environment` trusts projects' hooks.
pub(super) fn of(environment: &ClientEnvironment) -> HookTrust {
    HookTrust::of(environment).unwrap_or(HookTrust::Untrusted)
}

impl FakeSession {
    /// Refuses a prompt from `environment` if its trust isn't the
    /// session's, naming the variable as rho does; a session not open yet
    /// opens with it.
    pub(super) fn refuse_other_hook_trust(
        &mut self,
        environment: &ClientEnvironment,
    ) -> Result<(), RpcError> {
        let theirs = of(environment);
        let own = *self.hook_trust.get_or_insert(theirs);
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
}
