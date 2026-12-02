//! Changes Settings asks of a machine's MCP servers: adding or editing
//! one, turning it on or off, and removing it, kept as [`super::changes`]
//! keeps each kind's; and a test of one, which changes nothing.
//!
//! A machine takes one change at a time ([`Configured::mcp_busy`]): each
//! writes `[mcp.servers]` against the revision it read, which covers every
//! server, so a second sent before the first lands would be refused. What the user did
//! with the notice of the latest change lives here too, so it outlasts
//! Settings closing.

use std::future::Future;

use gpui_kit::{Context, SharedString, Task};
use rho_ui_core::{
    Daemon, Enablement, LeftSecret, McpEditError, McpProbeError, McpProbeOutcome, McpSave,
    McpServerDraft, SecretStep,
};

use super::{ChangeState, Changes, Configured, MachineConfig, Outcome};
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

/// The latest change on a machine that settled, for the page's notice.
pub(crate) struct Settled<'a> {
    /// Tells it from the next one, so a notice closed stays closed.
    pub(crate) id: u64,
    pub(crate) identity: &'a str,
    pub(crate) change: McpChange,
    pub(crate) outcome: Outcome,
    pub(crate) notice: Notice,
}

impl Configured {
    /// Where the latest change to server `identity` of `machine` stands,
    /// if any.
    pub(crate) fn mcp_change_state(
        &self,
        machine: &MachineId,
        identity: &str,
    ) -> Option<ChangeState<McpChange>> {
        let entry = self.entry(machine)?;
        entry.mcp_changes.state(identity, entry.latest())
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
        self.entry(machine)
            .is_some_and(|entry| entry.mcp_changes.busy(entry.latest()))
    }

    /// The latest of `machine`'s changes to have settled, if any, but for
    /// a save that failed, which its dialog said.
    pub(crate) fn settled_mcp_change(&self, machine: &MachineId) -> Option<Settled<'_>> {
        let entry = self.entry(machine)?;
        entry
            .mcp_changes
            .settled(entry.latest())
            .filter(|(_, _, change, outcome)| {
                !matches!((change, outcome), (McpChange::Save(_), Outcome::Failed(_)))
            })
            .max_by_key(|(id, ..)| *id)
            .map(|(id, identity, change, outcome)| Settled {
                id,
                identity,
                change,
                outcome,
                notice: match entry.mcp_notice {
                    Some((noticed, notice)) if noticed == id => notice,
                    _ => Notice::Open,
                },
            })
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
    /// `config.toml` on or off ([`Configured::track`]).
    pub(crate) fn set_mcp_server_enabled(
        &mut self,
        machine: &MachineId,
        identity: String,
        enablement: Enablement,
        cx: &mut Context<'_, Self>,
    ) {
        let asked = identity.clone();
        let change = McpChange::Set(enablement);
        let task = self.track_server(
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
    /// `config.toml`, with the secrets it stored ([`Configured::track`]).
    pub(crate) fn remove_mcp_server(
        &mut self,
        machine: &MachineId,
        identity: String,
        cx: &mut Context<'_, Self>,
    ) {
        let asked = identity.clone();
        let task = self.track_server(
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
    /// ([`Configured::track`]); answers with what came of it, for the dialog.
    pub(crate) fn save_mcp_server(
        &mut self,
        machine: &MachineId,
        draft: McpServerDraft,
        save: McpSave,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Outcome>> {
        let identity = draft.identity.trim().to_owned();
        self.track_server(
            machine,
            identity,
            McpChange::Save(save),
            cx,
            async move |daemon: Daemon| daemon.save_mcp_server(&draft, save).await,
        )
    }

    /// Runs `run` on `machine`'s daemon for `change` to server `identity`
    /// ([`Configured::track`]), unless a change is on its way
    /// ([`Self::mcp_busy`]).
    fn track_server<F>(
        &mut self,
        machine: &MachineId,
        identity: String,
        change: McpChange,
        cx: &mut Context<'_, Self>,
        run: impl FnOnce(Daemon) -> F + 'static,
    ) -> Option<Task<Outcome>>
    where
        F: Future<Output = Result<Vec<LeftSecret>, McpEditError>> + 'static,
    {
        fn changes(entry: &mut MachineConfig) -> &mut Changes<String, McpChange> {
            &mut entry.mcp_changes
        }
        if self.mcp_busy(machine) {
            return None;
        }
        self.track(
            machine,
            changes,
            (identity, change, None),
            cx,
            async move |daemon| match run(daemon).await {
                Ok(left) => Outcome::Done(left_over(&left)),
                Err(error) => Outcome::Failed(error.to_string().into()),
            },
        )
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
