//! Whether sessions load their project's hooks file. rho keeps the setting
//! for its machine (`behavior.trust_project_hooks`), which
//! [`Daemon::agent_settings`] reads, and a session keeps the trust it opened
//! with until the daemon unloads it. `RHO_TRUST_PROJECT_HOOKS` in the
//! environment of the request that opens it wins over the setting. A prompt
//! that says otherwise than its session is refused.

use rho_protocol::{methods, ClientEnvironment, HooksTrustSetParams};

use super::{reports::at_least, Daemon, DaemonError};

/// The first rho, as major and minor, that keeps the setting.
const SETTING_SINCE: (u64, u64) = (3, 33);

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

/// What carries requests to the daemon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    /// Its bridge, which runs in an environment of its own.
    #[cfg_attr(
        target_family = "wasm",
        expect(dead_code, reason = "a browser reaches daemons through `rho-ui serve`")
    )]
    Bridge,
    /// A socket, or ssh to one.
    Direct,
}

impl Reach {
    #[cfg(not(target_family = "wasm"))]
    fn of(daemon: &Daemon) -> Self {
        match daemon.wire {
            Some(_) => Self::Bridge,
            None => Self::Direct,
        }
    }

    #[cfg(target_family = "wasm")]
    fn of(_: &Daemon) -> Self {
        Self::Direct
    }
}

impl Daemon {
    /// Saves whether sessions on the daemon's machine trust their projects'
    /// hooks, whoever opens them from now on. The settings' changes say when
    /// it is so.
    ///
    /// # Errors
    ///
    /// Fails if the daemon can't save it, is too old to keep it, or the
    /// connection is gone.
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

    /// The environment of a request that opens a session, or asks what one
    /// would load.
    pub(super) fn session_environment(&self) -> ClientEnvironment {
        opening_environment(&self.environment, self.info.version(), Reach::of(self))
    }

    /// The environment of a prompt.
    pub(super) fn prompt_environment(&self) -> ClientEnvironment {
        prompt_environment(&self.environment, self.info.version(), Reach::of(self))
    }
}

/// `environment` for a request to rho `version` that opens a session or asks
/// what one would load. A bridge from before the setting fills in what a
/// client leaves out from its own process's environment, which may trust
/// where nobody chose to: there, silence is said as no trust.
fn opening_environment(
    environment: &ClientEnvironment,
    version: &str,
    reach: Reach,
) -> ClientEnvironment {
    let environment = environment.clone();
    if reach == Reach::Direct
        || at_least(version, SETTING_SINCE)
        || HookTrust::of(&environment).is_some()
    {
        return environment;
    }
    let untrusted = (TRUST_PROJECT_HOOKS.to_owned(), "0".to_owned());
    environment.into_iter().chain([untrusted]).collect()
}

/// `environment` for a prompt to rho `version`. It makes no claim about the
/// trust its session opened with, which another client may have opened, except
/// to a rho from before the setting: that one takes silence for no trust.
fn prompt_environment(
    environment: &ClientEnvironment,
    version: &str,
    reach: Reach,
) -> ClientEnvironment {
    if !at_least(version, SETTING_SINCE) {
        return opening_environment(environment, version, reach);
    }
    environment
        .clone()
        .into_iter()
        .filter(|(name, _)| name != TRUST_PROJECT_HOOKS)
        .collect()
}

#[cfg(test)]
mod tests {
    use rho_protocol::ClientEnvironment;

    use super::{opening_environment, prompt_environment, HookTrust, Reach, TRUST_PROJECT_HOOKS};

    /// Only a rho with the setting is sent prompts that leave out the trust,
    /// as an older one refuses them in a session that opened with it; and
    /// silence goes unsaid only where no older bridge would fill it in.
    #[test]
    fn a_rho_from_before_the_setting_is_told_the_trust() {
        const OLD: &str = "3.32.4";
        const NEW: &str = "3.33.0";
        let trusts = [(TRUST_PROJECT_HOOKS.to_owned(), "1".to_owned())];
        let trusting = trusts.into_iter().collect();
        let silent = ClientEnvironment::default();
        let prompt = |environment, version, reach| {
            HookTrust::of(&prompt_environment(environment, version, reach))
        };
        assert_eq!(
            prompt(&trusting, OLD, Reach::Direct),
            Some(HookTrust::Trusted)
        );
        assert_eq!(prompt(&trusting, NEW, Reach::Direct), None);
        for (version, reach, said) in [
            (OLD, Reach::Direct, None),
            (OLD, Reach::Bridge, Some(HookTrust::Untrusted)),
            (NEW, Reach::Bridge, None),
        ] {
            assert_eq!(prompt(&silent, version, reach), said);
            let opening = opening_environment(&silent, version, reach);
            assert_eq!(HookTrust::of(&opening), said);
        }
    }
}
