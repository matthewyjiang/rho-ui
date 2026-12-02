//! Changes Settings asks of a machine's MCP servers: turning one on or
//! off, and removing it. As a plugin's change, each stays busy until a
//! read sent after the daemon answered answers in turn, so its row never
//! shows the server as it was; then what it said stays until the server's
//! next change.
//!
//! A machine takes one change at a time ([`Configured::mcp_busy`]): each
//! writes `[mcp.servers]` against the revision it read, which covers every
//! server, so a second sent before the first lands would be refused.
//! What the user did with the notice of the latest change lives here too,
//! so it outlasts Settings closing.

use gpui_kit::{Context, SharedString};
use rho_ui_core::{Enablement, LeftSecret};

use super::{Configured, Stage};
use crate::machines::MachineId;

/// A change to one server of `config.toml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum McpChange {
    Set(Enablement),
    Remove,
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

    /// The latest of `machine`'s changes to have settled, if any.
    pub(crate) fn settled_mcp_change(&self, machine: &MachineId) -> Option<Settled<'_>> {
        let entry = self.entry(machine)?;
        entry
            .mcp_changes
            .iter()
            .filter_map(|change| {
                let outcome = change.stage.settled(entry.read.as_ref()).ok()??;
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

    /// Asks `machine`'s daemon for `change` to server `identity` of its
    /// `config.toml`, in place of what its last change said; then reads it
    /// all again. Ignored while another is on its way ([`Self::mcp_busy`]).
    pub(crate) fn change_mcp_server(
        &mut self,
        machine: &MachineId,
        identity: String,
        change: McpChange,
        cx: &mut Context<'_, Self>,
    ) {
        if self.mcp_busy(machine) {
            return;
        }
        self.asks += 1;
        let id = self.asks;
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        let daemon = entry.daemon.clone();
        entry.mcp_changes.retain(|it| it.identity != identity);
        entry.mcp_changes.push(ServerChange {
            id,
            identity: identity.clone(),
            change,
            stage: Stage::Asked,
        });
        cx.notify();
        let machine = machine.clone();
        cx.spawn(async move |this, cx| {
            let outcome = match change {
                McpChange::Set(enablement) => daemon
                    .set_mcp_server_enabled(&identity, enablement)
                    .await
                    .map(|()| None),
                McpChange::Remove => daemon
                    .remove_mcp_server(&identity)
                    .await
                    .map(|left| left_over(&left)),
            };
            let outcome = match outcome {
                Ok(left) => McpOutcome::Done(left),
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
                        said: Some(outcome),
                    };
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// What a removal left behind, in a sentence, if anything.
fn left_over(left: &[LeftSecret]) -> Option<SharedString> {
    let first = left.first()?;
    let names: Vec<&str> = left.iter().map(|it| it.name.as_str()).collect();
    Some(
        format!(
            "Couldn't delete its stored {}: {}",
            names.join(", "),
            first.error
        )
        .into(),
    )
}
