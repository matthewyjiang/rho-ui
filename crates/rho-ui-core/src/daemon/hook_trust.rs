//! Whether the sessions this client opens load their project's hooks file.
//! rho decides by `RHO_TRUST_PROJECT_HOOKS` in the environment of the
//! request that opens a session, and the session keeps that trust until the
//! daemon unloads it: it refuses a prompt whose environment says otherwise
//! ([`ErrorCode::ProjectTrustMismatch`]). So the client's choice goes with
//! each such request, and a prompt refused for it goes again with the
//! session's own.

use std::sync::{Arc, Mutex};

use rho_protocol::{
    methods, ClientEnvironment, ClientError, ErrorCode, ProjectTrustMismatch, SessionPromptParams,
    SessionPromptResponse,
};

use super::Daemon;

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
    /// The value that says so. rho reads any but `1` as untrusted.
    fn value(self) -> &'static str {
        match self {
            Self::Trusted => "1",
            Self::Untrusted => "0",
        }
    }

    /// What `environment` says, if it says.
    pub(crate) fn of(environment: &ClientEnvironment) -> Option<Self> {
        let (_, value) = environment
            .iter()
            .find(|(name, _)| *name == TRUST_PROJECT_HOOKS)?;
        Some((value == "1").into())
    }

    /// `environment`, saying so.
    fn set_in(self, environment: &ClientEnvironment) -> ClientEnvironment {
        let variable = (TRUST_PROJECT_HOOKS.to_owned(), self.value().to_owned());
        environment.clone().into_iter().chain([variable]).collect()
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

/// Whether the user trusts projects' hooks now.
type Asks = Arc<dyn Fn() -> HookTrust + Send + Sync>;

/// What the user chose for a connection, which its [`Daemon`]s share; no
/// trust until set.
#[derive(Clone, Default)]
pub(super) struct Choice(Arc<Mutex<Option<Asks>>>);

impl Choice {
    fn set(&self, asks: Asks) {
        *self.0.lock().expect("the choice's lock") = Some(asks);
    }

    fn now(&self) -> HookTrust {
        let asks = self.0.lock().expect("the choice's lock").clone();
        asks.map_or(HookTrust::Untrusted, |asks| asks())
    }
}

impl Daemon {
    /// Has the sessions opened from now on trust their projects' hooks, or
    /// not, as `asks` answers before each request that says it, since
    /// another app may take a choice back; unless the environment they run
    /// in says ([`Self::environment_hook_trust`]). It runs where the request
    /// is made, so it should be quick. A connection starts without trust.
    /// A session already open keeps the trust it opened with, and still takes
    /// prompts.
    pub fn set_hook_trust(&self, asks: impl Fn() -> HookTrust + Send + Sync + 'static) {
        self.trusts_hooks.set(Arc::new(asks));
    }

    /// Whether a session opened now trusts its project's hooks.
    pub fn hook_trust(&self) -> HookTrust {
        self.environment_hook_trust()
            .unwrap_or_else(|| self.trusts_hooks.now())
    }

    /// What the environment sessions run in says itself, with
    /// `RHO_TRUST_PROJECT_HOOKS`: on this machine this process's, on
    /// another its login one. It wins over [`Self::set_hook_trust`].
    pub fn environment_hook_trust(&self) -> Option<HookTrust> {
        HookTrust::of(&self.environment)
    }

    /// The environment of a request that opens or prompts a session, or
    /// asks what one would load. The other requests, and terminals, have no
    /// use for the trust.
    ///
    /// Trust says so, and over a bridge so does no trust: the bridge fills
    /// in what a client leaves out from its own process's environment,
    /// which may trust. Elsewhere no trust is left unsaid, as a rho-ui
    /// started in the session would take it for the environment's word.
    pub(super) fn session_environment(&self) -> ClientEnvironment {
        #[cfg(not(target_family = "wasm"))]
        let over_bridge = self.wire.is_some();
        // A browser reaches a machine through `rho-ui serve`, over ssh.
        #[cfg(target_family = "wasm")]
        let over_bridge = false;
        let trust = self.hook_trust();
        if trust == HookTrust::Trusted || over_bridge {
            trust.set_in(&self.environment)
        } else {
            ClientEnvironment::clone(&self.environment)
        }
    }

    /// Sends the prompt `params`; again with the session's trust in its
    /// project's hooks, if the daemon refused it for that alone. A refused
    /// prompt changed nothing.
    pub(super) async fn send_prompt(
        &self,
        params: &SessionPromptParams,
    ) -> Result<SessionPromptResponse, ClientError> {
        let refused = match self.client.request::<methods::SessionPrompt>(params).await {
            Err(refused) => refused,
            Ok(began) => return Ok(began),
        };
        let Some(trust) = session_hook_trust(&refused) else {
            return Err(refused);
        };
        let params = SessionPromptParams {
            environment: trust.set_in(&params.environment),
            ..params.clone()
        };
        self.client.request::<methods::SessionPrompt>(&params).await
    }
}

/// The session's trust in its project's hooks, when a prompt was refused
/// because its client's differs in that and nothing else: trust in a
/// project's plugins or agents isn't this client's to take on.
fn session_hook_trust(refused: &ClientError) -> Option<HookTrust> {
    let ClientError::Rpc { error, .. } = refused else {
        return None;
    };
    if error.error_code() != Some(ErrorCode::ProjectTrustMismatch) {
        return None;
    }
    let ProjectTrustMismatch {
        session_only,
        client_only,
    } = serde_json::from_value(error.data.clone()?).ok()?;
    match (session_only.as_slice(), client_only.as_slice()) {
        ([only], []) if only == TRUST_PROJECT_HOOKS => Some(HookTrust::Trusted),
        ([], [only]) if only == TRUST_PROJECT_HOOKS => Some(HookTrust::Untrusted),
        _ => None,
    }
}
