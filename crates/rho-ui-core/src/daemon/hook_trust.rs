//! Whether sessions load their project's hooks file. rho keeps the setting
//! for its machine (`behavior.trust_project_hooks`), which
//! [`Daemon::agent_settings`] reads, and a session keeps the trust it opened
//! with until the daemon unloads it. `RHO_TRUST_PROJECT_HOOKS` in the
//! environment of the request that opens it wins over the setting. A prompt
//! that says otherwise than its session is refused.

use rho_protocol::{methods, ClientEnvironment, HooksTrustSetParams};

use super::{Daemon, DaemonError};

/// Why a prompt to a session whose trust an earlier client gave is refused.
pub(super) const OTHER_TRUST: &str =
    "the session opened with other trust in its project; restart Rho to go on with it";

/// The variable whose value `1`, and no other, trusts projects' hooks.
pub(crate) const TRUST_PROJECT_HOOKS: &str = "RHO_TRUST_PROJECT_HOOKS";

/// Whether sessions load their project's hooks file, whose commands run as
/// the user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HookTrust {
    /// They load it.
    Trusted,
    /// They skip it.
    #[default]
    Untrusted,
}

impl HookTrust {
    /// The key of rho's setting that says so for a machine.
    pub const SETTING: &'static str = "behavior.trust_project_hooks";

    /// What `environment` says, if it says: an empty value doesn't.
    pub(crate) fn of(environment: &ClientEnvironment) -> Option<Self> {
        let (_, value) = environment
            .iter()
            .find(|(name, value)| *name == TRUST_PROJECT_HOOKS && !value.is_empty())?;
        Some((value == "1").into())
    }
}

/// `true` trusts.
impl From<bool> for HookTrust {
    fn from(trusts: bool) -> Self {
        if trusts {
            Self::Trusted
        } else {
            Self::Untrusted
        }
    }
}

impl Daemon {
    /// Saves whether sessions on the daemon's machine trust their projects'
    /// hooks, whoever opens them from now on. The settings' changes say when
    /// it is so.
    ///
    /// # Errors
    ///
    /// Fails if the daemon can't save it, or the connection is gone.
    pub async fn set_hook_trust(&self, trust: HookTrust) -> Result<(), DaemonError> {
        let params = HooksTrustSetParams::new(trust == HookTrust::Trusted);
        self.client
            .request::<methods::HooksTrustSet>(&params)
            .await?;
        Ok(())
    }

    /// What the environment the sessions this client opens run in says
    /// itself, over the setting, with `RHO_TRUST_PROJECT_HOOKS`: on this
    /// machine this process's, on another its login one.
    pub fn environment_hook_trust(&self) -> Option<HookTrust> {
        HookTrust::of(&self.environment)
    }

    /// The environment of a prompt. It makes no claim about the trust its
    /// session opened with, which another client may have opened.
    pub(super) fn prompt_environment(&self) -> ClientEnvironment {
        let environment = ClientEnvironment::clone(&self.environment).into_iter();
        environment
            .filter(|(name, _)| name != TRUST_PROJECT_HOOKS)
            .collect()
    }
}
