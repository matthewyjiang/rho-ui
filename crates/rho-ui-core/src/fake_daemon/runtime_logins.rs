//! The fake daemon's sign-ins of Claude Code and Antigravity
//! ([`FakeDaemon::sign_in_agents`]): `rho/runtime/sign_in_status` says what
//! the test does, and `rho/runtime/login` gives [`AGENT_LOGIN_URL`], then
//! takes a code. [`AGENT_CODE`] signs the agent in, any other with its `#`
//! is refused, and one without is incomplete, so the agent asks again. A
//! turn on an agent signed out fails as rho fails it
//! ([`AGENT_SIGNED_OUT`]), and works in the same session once it is signed
//! in. A daemon the test doesn't have sign agents in names no
//! `runtime_sign_in`, as an older one.

use std::collections::BTreeMap;

use rho_protocol::{
    login_relay, AgentRuntime, ErrorCode, LoginId, LoginOutcome, LoginPrompt, LoginRelay,
    LoginStream, RpcError, RuntimeLoginCodeParams, RuntimeLoginCodeResponse, RuntimeLoginParams,
    RuntimeLoginResponse, RuntimeSignInState, RuntimeSignInStatusParams,
    RuntimeSignInStatusResponse, TurnError, TurnErrorKind, TurnOutcome,
};

use super::{FakeDaemon, State};
use crate::Runtime;

/// The page an agent's sign-in gives.
pub const AGENT_LOGIN_URL: &str = "https://claude.ai/oauth/authorize?code=true&state=fake";

/// The code that signs an agent in.
pub const AGENT_CODE: &str = "granted#fake";

/// What a person runs to sign an agent in by hand.
pub const AGENT_LOGIN_COMMAND: &str =
    "/home/ada/.rho/runtimes/claude-agent-acp/bin/claude-agent-acp --cli auth login --claudeai";

/// Why a turn on an agent signed out fails.
pub const AGENT_SIGNED_OUT: &str = "Claude Code is signed out. To sign in, run \
    `/home/ada/.rho/runtimes/claude-agent-acp/bin/claude-agent-acp --cli auth login --claudeai` \
    in a terminal on the machine this agent runs on, then try again.";

/// One agent, on the fake daemon's machine.
#[derive(Debug)]
struct FakeAgent {
    state: RuntimeSignInState,
    account: Option<String>,
    /// How often its status was asked for.
    asked: usize,
}

/// The agents that sign in, and the sign-in under way.
#[derive(Debug, Default)]
pub(super) struct FakeAgentLogins {
    agents: BTreeMap<&'static str, FakeAgent>,
    under_way: Option<(LoginId, AgentRuntime, LoginRelay)>,
    started: usize,
}

fn unknown_runtime() -> RpcError {
    RpcError::new(
        ErrorCode::InvalidParams,
        "this daemon can't sign that runtime in",
    )
}

impl FakeAgentLogins {
    /// Whether the daemon names `runtime_sign_in`.
    pub(super) fn served(&self) -> bool {
        !self.agents.is_empty()
    }

    fn agent(&mut self, runtime: AgentRuntime) -> Result<&mut FakeAgent, RpcError> {
        Runtime::from_wire(runtime)
            .and_then(|runtime| self.agents.get_mut(runtime.name()))
            .ok_or_else(unknown_runtime)
    }

    pub(super) fn status(
        &mut self,
        params: &RuntimeSignInStatusParams,
    ) -> Result<RuntimeSignInStatusResponse, RpcError> {
        let agent = self.agent(params.runtime)?;
        agent.asked += 1;
        let mut reply =
            RuntimeSignInStatusResponse::new(agent.state, Some(AGENT_LOGIN_COMMAND.to_owned()));
        reply.account_label.clone_from(&agent.account);
        reply.can_logout = reply.account_label.is_some();
        Ok(reply)
    }

    pub(super) fn logout(
        &mut self,
        params: &rho_protocol::RuntimeLogoutParams,
    ) -> Result<rho_protocol::RuntimeLogoutResponse, RpcError> {
        use rho_protocol::{RuntimeLogoutOutcome, RuntimeLogoutResponse};
        let agent = self.agent(params.runtime)?;
        let result = if agent.account.as_ref() == Some(&params.expected_account) {
            agent.account = None;
            agent.state = RuntimeSignInState::SignedOut;
            RuntimeLogoutOutcome::SignedOut
        } else {
            RuntimeLogoutOutcome::AccountChanged
        };
        Ok(RuntimeLogoutResponse::new(result))
    }

    /// Starts a sign-in, whose prompt follows at once.
    pub(super) fn login(
        &mut self,
        params: &RuntimeLoginParams,
    ) -> Result<(RuntimeLoginResponse, LoginStream), RpcError> {
        self.agent(params.runtime)?;
        if self.under_way.is_some() {
            return Err(RpcError::new(
                ErrorCode::LoginBusy,
                "the daemon is already signing in to Claude Code; wait for that login to finish",
            ));
        }
        self.started += 1;
        let id = LoginId::new(format!("agent-login-{}", self.started));
        let (relay, stream) = login_relay();
        prompt(
            &relay,
            "Sign in on this page, then paste the code it gives.",
        );
        self.under_way = Some((id.clone(), params.runtime, relay));
        Ok((RuntimeLoginResponse::new(id), stream))
    }

    /// Takes a code: see the module's own words.
    pub(super) fn code(
        &mut self,
        params: &RuntimeLoginCodeParams,
    ) -> Result<RuntimeLoginCodeResponse, RpcError> {
        if params.code.trim().is_empty() || params.code.contains(char::is_control) {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "the code must be one line, and not blank",
            ));
        }
        let (id, runtime, relay) = self
            .under_way
            .take_if(|(id, ..)| *id == params.login)
            .ok_or_else(|| RpcError::new(ErrorCode::LoginNotFound, "no such login"))?;
        if params.code == AGENT_CODE {
            self.agent(runtime)?.state = RuntimeSignInState::SignedIn;
            relay.finish(LoginOutcome::Succeeded);
        } else if params.code.contains('#') {
            relay.finish(LoginOutcome::Failed {
                message: format!(
                    "could not sign in to Claude Code: Claude Code did not accept the code, or \
                    could not check it with its service. Try again, or run \
                    `{AGENT_LOGIN_COMMAND}` in a terminal on the machine it runs on"
                ),
            });
        } else {
            prompt(
                &relay,
                "That was not the whole code. Copy all of it from the page, then paste it again.",
            );
            self.under_way = Some((id, runtime, relay));
        }
        Ok(RuntimeLoginCodeResponse::default())
    }

    /// Cancels sign-in `login`, if it is the one under way.
    pub(super) fn cancel(&mut self, login: &LoginId) -> bool {
        match self.under_way.take_if(|(id, ..)| id == login) {
            Some((_, _, relay)) => {
                relay.finish(LoginOutcome::Cancelled);
                true
            }
            None => false,
        }
    }

    /// The sign-in under way ends without a word.
    pub(super) fn end(&mut self) {
        self.under_way = None;
    }

    /// What a turn on `engine` fails with, while its agent is signed out.
    pub(super) fn fails_turn(&mut self, engine: AgentRuntime) -> Option<TurnOutcome> {
        let signed_out = self
            .agent(engine)
            .is_ok_and(|agent| agent.state == RuntimeSignInState::SignedOut);
        signed_out.then(|| TurnOutcome::Failed {
            error: TurnError {
                kind: TurnErrorKind::Authentication,
                message: AGENT_SIGNED_OUT.to_owned(),
            },
        })
    }
}

fn prompt(relay: &LoginRelay, instruction: &str) {
    relay.prompt(LoginPrompt {
        url: AGENT_LOGIN_URL.to_owned(),
        user_code: None,
        url_with_code: None,
        instruction: instruction.to_owned(),
    });
}

impl State {
    fn agent_mut(&mut self, runtime: Runtime) -> &mut FakeAgent {
        self.agent_logins
            .agents
            .get_mut(runtime.name())
            .expect("a daemon that signs the agent in")
    }
}

impl FakeDaemon {
    /// Has clients that connect from now on tell and change whether the
    /// agents are signed in: Claude Code is as `claude_code` says,
    /// Antigravity as `antigravity` does.
    pub fn sign_in_agents(&self, claude_code: RuntimeSignInState, antigravity: RuntimeSignInState) {
        let agents = [
            (Runtime::ClaudeCode, claude_code),
            (Runtime::Antigravity, antigravity),
        ];
        self.service.lock().agent_logins.agents = agents
            .map(|(runtime, state)| {
                (
                    runtime.name(),
                    FakeAgent {
                        state,
                        account: None,
                        asked: 0,
                    },
                )
            })
            .into();
    }

    /// `runtime`'s agent is signed in or out outside the daemon, as in a
    /// terminal.
    ///
    /// # Panics
    ///
    /// If the daemon doesn't sign it in ([`Self::sign_in_agents`]).
    pub fn set_agent_sign_in(&self, runtime: Runtime, state: RuntimeSignInState) {
        self.service.lock().agent_mut(runtime).state = state;
    }

    /// An identified Claude Code sign-in for the settings page.
    ///
    /// # Panics
    /// If the fake does not serve agent sign-ins.
    pub fn claude_account(&self, label: &str) {
        let mut service = self.service.lock();
        let agent = service.agent_mut(Runtime::ClaudeCode);
        agent.state = RuntimeSignInState::SignedIn;
        agent.account = Some(label.to_owned());
    }

    /// How often clients asked whether `runtime`'s agent is signed in.
    ///
    /// # Panics
    ///
    /// If the daemon doesn't sign it in ([`Self::sign_in_agents`]).
    pub fn agent_sign_in_asks(&self, runtime: Runtime) -> usize {
        self.service.lock().agent_mut(runtime).asked
    }

    /// Starts signing `runtime`'s agent in from another client: a sign-in
    /// asked for here is refused as busy until
    /// [`Self::end_agent_login_elsewhere`].
    pub fn agent_login_elsewhere(&self, runtime: Runtime) {
        let (relay, _stream) = login_relay();
        let id = LoginId::new("agent-login-elsewhere");
        self.service.lock().agent_logins.under_way = Some((id, runtime.to_wire(), relay));
    }

    /// The sign-in [`Self::agent_login_elsewhere`] started ends, which
    /// leaves the agent as `state` says.
    pub fn end_agent_login_elsewhere(&self, runtime: Runtime, state: RuntimeSignInState) {
        self.service.lock().agent_logins.end();
        self.set_agent_sign_in(runtime, state);
    }

    /// Whether an agent's sign-in is under way.
    pub fn agent_login_under_way(&self) -> bool {
        self.service.lock().agent_logins.under_way.is_some()
    }
}
