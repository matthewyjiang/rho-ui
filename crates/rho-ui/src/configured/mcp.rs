//! Changes Settings asks of a machine's MCP servers: adding or editing
//! one, turning it on or off, and removing it; and a test of one, which
//! changes nothing. As a plugin's change, each change stays busy until a
//! read sent after the daemon answered answers in turn, so its row never
//! shows the server as it was; then what it said stays until the server's
//! next change.
//!
//! A machine takes one change at a time ([`Configured::mcp_busy`]): each
//! writes `[mcp.servers]` against the revision it read, which covers every
//! server, so a second sent before the first lands would be refused.
//! What the user did with the notice of the latest change lives here too,
//! so it outlasts Settings closing.

use std::future::Future;

use gpui_kit::{Context, SharedString, Task};
use rho_ui_core::{
    Daemon, Enablement, LeftSecret, McpEditError, McpProbeError, McpProbeOutcome, McpSave,
    McpServerDraft, SecretStep,
};

use super::{Configured, Stage};
use crate::machines::MachineId;

/// A change to one server of `config.toml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum McpChange {
    Set(Enablement),
    Remove,
    /// Its whole entry, from Add or Edit.
    Save(McpSave),
}

/// What the user did with the notice of a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Notice {
    Open,
    /// Reload, which the notice reports on.
    Reloaded,
    Closed,
}

/// What a change came to, once its read is in.
#[derive(Clone, Debug)]
pub(crate) enum McpOutcome {
    /// It landed; with what it couldn't finish, such as a stored secret
    /// it couldn't delete.
    Done(Option<SharedString>),
    /// It didn't, and why.
    Failed(SharedString),
}

/// Where a server's latest change stands.
#[derive(Clone, Debug)]
pub(crate) enum McpChangeState {
    Busy(McpChange),
    Settled(McpChange, McpOutcome),
}

/// One server's latest change.
pub(super) struct ServerChange {
    /// Tells it from a later change of any server.
    id: u64,
    identity: String,
    change: McpChange,
    stage: Stage<McpOutcome>,
}

/// The latest change on a machine that settled, for the page's notice.
pub(crate) struct Settled<'a> {
    /// Tells it from the next one, so a notice closed stays closed.
    pub(crate) id: u64,
    pub(crate) identity: &'a str,
    pub(crate) change: McpChange,
    pub(crate) outcome: McpOutcome,
    pub(crate) notice: Notice,
}

impl Configured {
    /// Where the latest change to server `identity` of `machine` stands,
    /// if any.
    pub(crate) fn mcp_change_state(
        &self,
        machine: &MachineId,
        identity: &str,
    ) -> Option<McpChangeState> {
        let entry = self.entry(machine)?;
        let latest = entry
            .mcp_changes
            .iter()
            .find(|change| change.identity == identity)?;
        Some(match latest.stage.settled(entry.read.as_ref()) {
            Ok(outcome) => McpChangeState::Settled(latest.change, outcome?),
            Err(()) => McpChangeState::Busy(latest.change),
        })
    }

    /// Tests `draft` on `machine` as it would be saved (`rho/mcp/probe`).
    /// A test changes nothing, so it waits for no change and holds none
    /// back. `None` once the machine is gone.
    pub(crate) fn probe_mcp_draft(
        &self,
        machine: &MachineId,
        draft: McpServerDraft,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<McpProbeOutcome, McpProbeError>>> {
        let daemon = self.entry(machine)?.daemon.clone();
        Some(cx.spawn(async move |_, _| daemon.probe_mcp_draft(&draft).await))
    }

    /// Tests server `identity` of `machine`'s `config.toml` as saved, as
    /// [`Self::probe_mcp_draft`] tests a draft, marked as testing until it
    /// answers ([`Self::mcp_testing`]). `None` once the machine is gone.
    pub(crate) fn probe_mcp_server(
        &mut self,
        machine: &MachineId,
        identity: String,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<McpProbeOutcome, McpProbeError>>> {
        let entry = self.entry_mut(machine)?;
        entry.mcp_tests.insert(identity.clone());
        let (daemon, machine) = (entry.daemon.clone(), machine.clone());
        cx.notify();
        Some(cx.spawn(async move |this, cx| {
            let answer = daemon.probe_mcp_server(&identity).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(entry) = this.entry_mut(&machine) {
                    entry.mcp_tests.remove(&identity);
                }
                cx.notify();
            });
            answer
        }))
    }

    /// Whether server `identity` of `machine`'s `config.toml` is being
    /// tested from its row.
    pub(crate) fn mcp_testing(&self, machine: &MachineId, identity: &str) -> bool {
        self.entry(machine)
            .is_some_and(|entry| entry.mcp_tests.contains(identity))
    }

    /// Whether a change to one of `machine`'s servers is on its way, which
    /// holds back the next.
    pub(crate) fn mcp_busy(&self, machine: &MachineId) -> bool {
        self.entry(machine).is_some_and(|entry| {
            entry
                .mcp_changes
                .iter()
                .any(|change| change.stage.settled(entry.read.as_ref()).is_err())
        })
    }

    /// The latest of `machine`'s changes to have settled, if any, but for
    /// a save that failed, which its dialog said.
    pub(crate) fn settled_mcp_change(&self, machine: &MachineId) -> Option<Settled<'_>> {
        let entry = self.entry(machine)?;
        entry
            .mcp_changes
            .iter()
            .filter_map(|change| {
                let outcome = change.stage.settled(entry.read.as_ref()).ok()??;
                if matches!(
                    (change.change, &outcome),
                    (McpChange::Save(_), McpOutcome::Failed(_))
                ) {
                    return None;
                }
                let notice = match entry.mcp_notice {
                    Some((id, notice)) if id == change.id => notice,
                    _ => Notice::Open,
                };
                Some(Settled {
                    id: change.id,
                    identity: &change.identity,
                    change: change.change,
                    outcome,
                    notice,
                })
            })
            .max_by_key(|settled| settled.id)
    }

    /// The user did `notice` with the notice of `machine`'s change `id`.
    pub(crate) fn mark_mcp_notice(
        &mut self,
        machine: &MachineId,
        id: u64,
        notice: Notice,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(entry) = self.entry_mut(machine) {
            entry.mcp_notice = Some((id, notice));
            cx.notify();
        }
    }

    /// Asks `machine`'s daemon to turn server `identity` of its
    /// `config.toml` on or off ([`Self::track`]).
    pub(crate) fn set_mcp_server_enabled(
        &mut self,
        machine: &MachineId,
        identity: String,
        enablement: Enablement,
        cx: &mut Context<'_, Self>,
    ) {
        let asked = identity.clone();
        let change = McpChange::Set(enablement);
        let task = self.track(
            machine,
            identity,
            change,
            cx,
            async move |daemon: Daemon| {
                daemon
                    .set_mcp_server_enabled(&asked, enablement)
                    .await
                    .map(|()| Vec::new())
            },
        );
        if let Some(task) = task {
            task.detach();
        }
    }

    /// Asks `machine`'s daemon to remove server `identity` from its
    /// `config.toml`, with the secrets it stored ([`Self::track`]).
    pub(crate) fn remove_mcp_server(
        &mut self,
        machine: &MachineId,
        identity: String,
        cx: &mut Context<'_, Self>,
    ) {
        let asked = identity.clone();
        let task = self.track(
            machine,
            identity,
            McpChange::Remove,
            cx,
            async move |daemon| daemon.remove_mcp_server(&asked).await,
        );
        if let Some(task) = task {
            task.detach();
        }
    }

    /// Asks `machine`'s daemon to write `draft` to its `config.toml`
    /// ([`Self::track`]); answers with what came of it, for the dialog.
    pub(crate) fn save_mcp_server(
        &mut self,
        machine: &MachineId,
        draft: McpServerDraft,
        save: McpSave,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<McpOutcome>> {
        let identity = draft.identity.trim().to_owned();
        self.track(
            machine,
            identity,
            McpChange::Save(save),
            cx,
            async move |daemon: Daemon| daemon.save_mcp_server(&draft, save).await,
        )
    }

    /// Runs `run` on `machine`'s daemon for `change` to server `identity`,
    /// in place of what its last change said; then reads it all again.
    /// `None`, sending nothing, while another change is on its way
    /// ([`Self::mcp_busy`]) or the machine is gone.
    fn track<F>(
        &mut self,
        machine: &MachineId,
        identity: String,
        change: McpChange,
        cx: &mut Context<'_, Self>,
        run: impl FnOnce(Daemon) -> F + 'static,
    ) -> Option<Task<McpOutcome>>
    where
        F: Future<Output = Result<Vec<LeftSecret>, McpEditError>> + 'static,
    {
        if self.mcp_busy(machine) {
            return None;
        }
        self.asks += 1;
        let id = self.asks;
        let entry = self.entry_mut(machine)?;
        let daemon = entry.daemon.clone();
        entry.mcp_changes.retain(|it| it.identity != identity);
        entry.mcp_changes.push(ServerChange {
            id,
            identity,
            change,
            stage: Stage::Asked,
        });
        cx.notify();
        let machine = machine.clone();
        Some(cx.spawn(async move |this, cx| {
            let outcome = match run(daemon).await {
                Ok(left) => McpOutcome::Done(left_over(&left)),
                Err(error) => McpOutcome::Failed(error.to_string().into()),
            };
            let _ = this.update(cx, |this, cx| {
                let Some(read) = this.read_again(&machine, None, cx) else {
                    return;
                };
                let latest = this
                    .entry_mut(&machine)
                    .and_then(|entry| entry.mcp_changes.iter_mut().find(|it| it.id == id));
                if let Some(latest) = latest {
                    latest.stage = Stage::Answered {
                        read,
                        said: Some(outcome.clone()),
                    };
                }
                cx.notify();
            });
            outcome
        }))
    }
}

/// What a change left undone with stored secrets, in a sentence or two,
/// if anything.
fn left_over(left: &[LeftSecret]) -> Option<SharedString> {
    let said: Vec<String> = [SecretStep::Store, SecretStep::Delete]
        .into_iter()
        .filter_map(|step| {
            let of: Vec<&LeftSecret> = left.iter().filter(|it| it.step == step).collect();
            let first = of.first()?;
            let names: Vec<&str> = of.iter().map(|it| it.name.as_str()).collect();
            let names = names.join(", ");
            Some(match step {
                SecretStep::Store => format!(
                    "Couldn't store {names}: {}. The server waits for it; type it again in Edit.",
                    first.error
                ),
                SecretStep::Delete => {
                    format!("Couldn't delete its stored {names}: {}", first.error)
                }
            })
        })
        .collect();
    (!said.is_empty()).then(|| said.join(" ").into())
}
