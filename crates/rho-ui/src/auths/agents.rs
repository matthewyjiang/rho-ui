//! Each machine's agents' own sign-ins, Claude Code's and Antigravity's, as
//! far as its daemon can tell, and signing them in. First-run setup, the
//! model picker and a failed turn show what is known here
//! ([`crate::agent_sign_in`]).
//!
//! An agent is asked as setup or a picker shows it, where that changes
//! nothing ([`asks_freely`]). A turn that failed as its agent is signed out
//! says so too.

use gpui_kit::{Context, SharedString, Task};
use rho_ui_core::{Daemon, Runtime, RuntimeLogoutOutcome, RuntimeSignInState};

use super::{Auths, Begun, CodeTry, Ended, LoginOf, Phase};
use crate::machines::MachineId;

/// Whether asking if `runtime`'s agent is signed in changes nothing.
/// Antigravity's own check may renew its sign-in, so it is asked only once
/// the user goes on with it.
pub(crate) fn asks_freely(runtime: Runtime) -> bool {
    runtime == Runtime::ClaudeCode
}

/// Only a confirmed, current account can be signed out. A lost result
/// needs a fresh status, never another sign-out.
pub(crate) enum Status {
    Known(RuntimeSignInState),
    Account {
        state: RuntimeSignInState,
        label: SharedString,
        can_logout: bool,
    },
    SigningOut(SharedString),
    Changed,
    StillSignedIn,
    Unconfirmed,
}

impl Status {
    fn state(&self) -> RuntimeSignInState {
        match self {
            Self::Known(state) | Self::Account { state, .. } => *state,
            Self::StillSignedIn => RuntimeSignInState::SignedIn,
            Self::SigningOut(_) | Self::Changed | Self::Unconfirmed => RuntimeSignInState::Unknown,
        }
    }
}

/// What is known of one agent's sign-in.
#[derive(Default)]
pub(super) struct AgentAuth {
    /// As last said; `None` before.
    state: Option<Status>,
    /// What signs it in by hand, on its machine.
    command: Option<SharedString>,
    /// The check under way.
    check: Option<Task<()>>,
    /// Whether it was signed in, from here or found so by the user's own
    /// check, since a turn last failed for want of it. A check of Rho UI's
    /// own doesn't count: an agent can say that it is signed in while its
    /// service refuses it.
    signed_in_since: bool,
}

impl AgentAuth {
    /// It was signed in: a check begun before says nothing of it.
    pub(super) fn signed_in(&mut self) {
        self.state = Some(Status::Known(RuntimeSignInState::SignedIn));
        self.check = None;
        self.signed_in_since = true;
    }
}

impl Auths {
    /// Whether `machine`'s daemon tells if `runtime`'s agent is signed in,
    /// and signs it in.
    pub(crate) fn signs_in(&self, machine: &MachineId, runtime: Runtime) -> bool {
        self.entry(machine)
            .is_some_and(|entry| entry.daemon.info().signs_in(runtime))
    }

    /// Whether `runtime`'s agent is signed in on `machine`, once known.
    pub(crate) fn agent_state(
        &self,
        machine: &MachineId,
        runtime: Runtime,
    ) -> Option<RuntimeSignInState> {
        self.agent_status(machine, runtime).map(Status::state)
    }

    pub(crate) fn agent_status(&self, machine: &MachineId, runtime: Runtime) -> Option<&Status> {
        self.entry(machine)?.agents.get(&runtime)?.state.as_ref()
    }

    /// Whether `runtime`'s agent was signed in on `machine` since a turn
    /// last failed for want of it.
    pub(crate) fn agent_signed_in_since(&self, machine: &MachineId, runtime: Runtime) -> bool {
        self.entry(machine)
            .and_then(|entry| entry.agents.get(&runtime))
            .is_some_and(|agent| agent.signed_in_since)
    }

    /// The user's own check found `runtime`'s agent signed in on `machine`.
    pub(crate) fn found_signed_in(
        &mut self,
        machine: &MachineId,
        runtime: Runtime,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(entry) = self.entry_mut(machine) {
            entry.agents.entry(runtime).or_default().signed_in_since = true;
            entry.credential_revision += 1;
            cx.notify();
        }
    }

    /// The command that signs `runtime`'s agent in on `machine`, once known.
    pub(crate) fn agent_command(
        &self,
        machine: &MachineId,
        runtime: Runtime,
    ) -> Option<SharedString> {
        self.entry(machine)?.agents.get(&runtime)?.command.clone()
    }

    /// Whether `machine`'s daemon is being asked if `runtime`'s agent is
    /// signed in.
    pub(crate) fn is_checking(&self, machine: &MachineId, runtime: Runtime) -> bool {
        self.entry(machine)
            .and_then(|entry| entry.agents.get(&runtime))
            .is_some_and(|agent| agent.check.is_some())
    }

    /// Asks after the agents of `runtimes`, shown on `machine`, that it
    /// [`asks_freely`] about.
    pub(crate) fn check_listed(
        &mut self,
        machine: &MachineId,
        runtimes: impl IntoIterator<Item = Runtime>,
        cx: &mut Context<'_, Self>,
    ) {
        for runtime in runtimes.into_iter().filter(|runtime| asks_freely(*runtime)) {
            self.check_agent(machine, runtime, cx);
        }
    }

    /// A completed login can change the account, and a failed one can clear
    /// an expired sign-in. Refresh only agents safe to ask in the background.
    pub(super) fn check_after(
        &mut self,
        machine: &MachineId,
        of: &LoginOf,
        cx: &mut Context<'_, Self>,
    ) {
        let LoginOf::Agent(runtime) = *of else {
            return;
        };
        if asks_freely(runtime) {
            self.check_afresh(machine, runtime, cx);
        }
    }

    /// [`Self::check_agent`], in place of a check under way, which began
    /// before what may have changed the answer.
    pub(crate) fn check_afresh(
        &mut self,
        machine: &MachineId,
        runtime: Runtime,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(entry) = self.entry_mut(machine) {
            entry.agents.entry(runtime).or_default().check = None;
        }
        self.check_agent(machine, runtime, cx);
    }

    /// Asks `machine`'s daemon whether `runtime`'s agent is signed in,
    /// unless it is being asked, or can't tell. What was known stays until
    /// it answers.
    pub(crate) fn check_agent(
        &mut self,
        machine: &MachineId,
        runtime: Runtime,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.signs_in(machine, runtime) {
            return;
        }
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        let daemon = entry.daemon.clone();
        let agent = entry.agents.entry(runtime).or_default();
        if agent.check.is_some() || matches!(agent.state, Some(Status::SigningOut(_))) {
            return;
        }
        let id = machine.clone();
        agent.check = Some(cx.spawn(async move |this, cx| {
            let status = daemon.sign_in_status(runtime).await.ok();
            let _ = this.update(cx, |this, cx| {
                let Some(entry) = this.entry_on(&id, &daemon) else {
                    return;
                };
                let state = status
                    .as_ref()
                    .map_or(RuntimeSignInState::Unknown, |status| status.state);
                let agent = entry.agents.entry(runtime).or_default();
                agent.state = Some(
                    match status.as_ref().and_then(|reply| {
                        reply
                            .account_label
                            .as_ref()
                            .map(|label| (label, reply.can_logout))
                    }) {
                        Some((label, can_logout))
                            if matches!(
                                state,
                                RuntimeSignInState::SignedIn | RuntimeSignInState::Expired
                            ) =>
                        {
                            Status::Account {
                                state,
                                label: label.clone().into(),
                                can_logout,
                            }
                        }
                        _ => Status::Known(state),
                    },
                );
                if let Some(command) = status.and_then(|status| status.command) {
                    agent.command = Some(command.into());
                }
                agent.check = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// A turn on `machine` failed as `runtime`'s agent is signed out.
    pub(crate) fn agent_signed_out(
        &mut self,
        machine: &MachineId,
        runtime: Runtime,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.signs_in(machine, runtime) {
            return;
        }
        if let Some(entry) = self.entry_mut(machine) {
            // A check under way goes on: it may bring the command.
            let agent = entry.agents.entry(runtime).or_default();
            if !matches!(agent.state, Some(Status::SigningOut(_))) {
                agent.state = Some(Status::Known(RuntimeSignInState::SignedOut));
            }
            agent.signed_in_since = false;
            cx.notify();
        }
    }

    /// Run once after confirmation, on the same connection as the label.
    pub(crate) fn logout_agent(
        &mut self,
        machine: MachineId,
        daemon: Daemon,
        runtime: Runtime,
        expected: SharedString,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.entry_on(&machine, &daemon) else {
            return;
        };
        let Some(agent) = entry.agents.get_mut(&runtime) else {
            return;
        };
        if !matches!(&agent.state, Some(Status::Account { label, can_logout: true, .. }) if label == &expected)
        {
            return;
        }
        agent.check = None;
        agent.state = Some(Status::SigningOut(expected.clone()));
        agent.signed_in_since = false;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = daemon.logout_runtime(runtime, expected.to_string()).await;
            let _ = this.update(cx, |this, cx| {
                let Some(entry) = this.entry_on(&machine, &daemon) else {
                    return;
                };
                let Some(agent) = entry.agents.get_mut(&runtime) else {
                    return;
                };
                if !matches!(agent.state, Some(Status::SigningOut(_))) {
                    return;
                }
                agent.state = Some(match result {
                    Ok(RuntimeLogoutOutcome::SignedOut) => {
                        Status::Known(RuntimeSignInState::SignedOut)
                    }
                    Ok(RuntimeLogoutOutcome::StillSignedIn) => Status::StillSignedIn,
                    Ok(RuntimeLogoutOutcome::AccountChanged) => Status::Changed,
                    _ => Status::Unconfirmed,
                });
                entry.credential_revision += 1;
                cx.notify();
            });
        })
        .detach();
    }

    /// Starts signing `runtime`'s agent in on `machine`, unless that is
    /// under way.
    pub(crate) fn sign_in_agent(
        &mut self,
        machine: &MachineId,
        runtime: Runtime,
        cx: &mut Context<'_, Self>,
    ) {
        if self.agent_login(machine, runtime).is_some() {
            return;
        }
        self.start_login(machine, LoginOf::Agent(runtime), cx, async move |daemon| {
            daemon
                .login_to_runtime(runtime)
                .await
                .map(Begun::Login)
                .map_err(Ended::from)
        });
    }

    /// The sign-in of `runtime`'s agent under way on `machine`, if one is.
    pub(crate) fn agent_login(
        &self,
        machine: &MachineId,
        runtime: Runtime,
    ) -> Option<&super::Login> {
        self.login(machine)
            .filter(|login| login.of == LoginOf::Agent(runtime))
    }

    /// Stops the sign-in of `runtime`'s agent under way on `machine`, if
    /// one is.
    pub(crate) fn cancel_agent_login(
        &mut self,
        machine: &MachineId,
        runtime: Runtime,
        cx: &mut Context<'_, Self>,
    ) {
        if self.agent_login(machine, runtime).is_some() {
            self.cancel_login(machine, cx);
        }
    }

    /// Hands the agent's sign-in under way on `machine` the `code` its page
    /// gave. An agent that wants it again says so ([`CodeTry::Again`]).
    pub(crate) fn send_code(
        &mut self,
        machine: &MachineId,
        code: String,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        let daemon = entry.daemon.clone();
        let Some(login) = entry.login.as_mut() else {
            return;
        };
        let Phase::Prompted {
            id, code: tried, ..
        } = &mut login.phase
        else {
            return;
        };
        let id = id.clone();
        *tried = Some(CodeTry::Checking);
        cx.notify();
        let machine = machine.clone();
        cx.spawn(async move |this, cx| {
            let Err(error) = daemon.send_login_code(&id, &code).await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let login = this
                    .entry_on(&machine, &daemon)
                    .and_then(|entry| entry.login.as_mut());
                if let Some(Phase::Prompted {
                    id: under_way,
                    code,
                    ..
                }) = login.map(|login| &mut login.phase)
                {
                    if *under_way == id {
                        *code = Some(CodeTry::Again(error.to_string().into()));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}
