//! Changes Settings asks of a machine's MCP servers: adding or editing
//! one, turning it on or off, and removing it, kept as [`super::changes`]
//! keeps each kind's; and a test of one, which changes nothing.
//!
//! A machine takes one change at a time ([`Configured::mcp_busy`]): each
//! writes `[mcp.servers]` against the revision it read, which covers every
//! server, so a second sent before the first lands would be refused. What the user did
//! with the notice of the latest change lives here too, so it outlasts
//! Settings closing. And so does which of a server's keys a save cut short
//! left without a value ([`Lack`]), which outlasts the connection too: rho
//! says so only once a session tried the server.

use std::{collections::BTreeMap, future::Future, rc::Rc};

use gpui_kit::{Context, SharedString, Task};
use rho_ui_core::{
    stored_names, ConfiguredMcpServer, Daemon, DraftSource, Enablement, LeftSecret, McpEditError,
    McpProbeError, McpProbeOutcome, McpSave, McpServerDraft, McpServerEntry, SecretStep,
};

use super::{Answer, ChangeState, Changes, Configured, MachineConfig, Outcome, Unsaved};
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

/// What is known of a key's value, once a save deleted the one before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lack {
    /// None is stored.
    Gone,
    /// The connection went before rho said whether one is.
    Unsure,
}

/// The keys a server lacks, by name.
pub(crate) type Lacking = BTreeMap<String, Lack>;

/// What the daemon answered to a change.
type Answered = Rc<Result<Vec<LeftSecret>, McpEditError>>;

impl From<Answered> for Outcome {
    fn from(answered: Answered) -> Self {
        match &*answered {
            Ok(left) => Self::Done(left_over(left)),
            Err(error) => Self::Failed(error.to_string().into()),
        }
    }
}

/// A save of a server for its dialog. `Some` once the server is in
/// `config.toml` but not every key is known to be stored, or an old one to be
/// deleted: what that means, and why.
pub(crate) type McpSaved = Result<Option<(&'static str, SharedString)>, Unsaved>;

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

    /// The keys that a save cut short left server `identity` of `machine`
    /// without, as far as is known.
    pub(crate) fn mcp_lacking(&self, machine: &MachineId, identity: &str) -> Lacking {
        let server = (machine.clone(), identity.to_owned());
        self.lacking.get(&server).cloned().unwrap_or_default()
    }

    /// `machine` is gone from the settings, or at another address, whose
    /// servers are others.
    pub(crate) fn forget_lacking(&mut self, machine: &MachineId) {
        self.lacking.retain(|(on, _), _| on != machine);
    }

    /// Drops what `machine`'s latest read outdates of [`Self::mcp_lacking`]:
    /// a server that is gone, or that a session tried since, and a key its
    /// entry doesn't name any more.
    pub(super) fn outdate_lacking(&mut self, machine: &MachineId) {
        let read = self.machines.iter().find(|entry| entry.id == *machine);
        let Some((Answer::Listed(list), Answer::Listed(config))) = read
            .and_then(|entry| entry.read.as_ref())
            .map(|read| (&read.mcp, &read.mcp_entries))
        else {
            return;
        };
        self.lacking.retain(|(on, identity), lacking| {
            if on != machine {
                return true;
            }
            // rho forgets how a server started once a stored value changes.
            let tried = |it: &ConfiguredMcpServer| it.identity == *identity && it.seen.is_some();
            let entry = config.servers.iter().find(|it| it.identity == *identity);
            let names = entry.map_or_default(|it| stored_names(&it.value));
            lacking.retain(|name, _| names.contains(name));
            !lacking.is_empty() && !list.servers.iter().any(tried)
        });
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
    ) -> Option<Task<McpSaved>> {
        let identity = draft.identity.trim().to_owned();
        let server = (machine.clone(), identity.clone());
        let typed = draft.values.iter().filter_map(|value| match value.source {
            DraftSource::Secret(Some(_)) => Some(value.name.trim().to_owned()),
            _ => None,
        });
        let typed: Vec<String> = typed.collect();
        let task = self.track_server(
            machine,
            identity,
            McpChange::Save(save),
            cx,
            async move |daemon: Daemon| daemon.save_mcp_server(&draft, save).await,
        )?;
        Some(cx.spawn(async move |this, cx| {
            let answered = task.await;
            let _ = this.update(cx, |this, cx| {
                learn(this.lacking.entry(server).or_default(), &answered, &typed);
                cx.notify();
            });
            saved(&answered)
        }))
    }

    /// Reads the servers of `machine`'s `config.toml`, to find out what became
    /// of a save. `None` once the machine is gone.
    pub(crate) fn read_mcp_servers(
        &self,
        machine: &MachineId,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<Vec<McpServerEntry>, SharedString>>> {
        let daemon = self.entry(machine)?.daemon.clone();
        Some(cx.spawn(async move |_, _| match daemon.mcp_config().await {
            Ok(Some(read)) => Ok(read.servers),
            Ok(None) => Err(McpEditError::TooOld.to_string().into()),
            Err(why) => Err(why.to_string().into()),
        }))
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
    ) -> Option<Task<Answered>>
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
            async move |daemon| Rc::new(run(daemon).await),
        )
    }
}

fn saved(answered: &Answered) -> McpSaved {
    let left = match &**answered {
        Ok(left) => left,
        Err(McpEditError::Unanswered { .. }) => return Err(Unsaved::Unanswered),
        Err(why) => return Err(Unsaved::Refused(why.to_string().into())),
    };
    // One rho couldn't delete is in the page's notice, which an answer that
    // was lost leaves none of.
    let old = left
        .iter()
        .any(|it| it.step == SecretStep::Delete && it.error.lost_answer())
        .then(|| ("The old key may not be deleted", Unsaved::Unanswered.why()));
    let Some(new) = left.iter().find(|it| it.step != SecretStep::Delete) else {
        return Ok(old);
    };
    let (title, mut why) = if new.error.lost_answer() {
        let why = Unsaved::Unanswered.why();
        ("The key may not be stored", why.to_string())
    } else {
        ("Key not stored", format!("{}: {}", new.name, new.error))
    };
    if let Some((old, _)) = old {
        why = format!("{why}\n{old}.");
    }
    Ok(Some((title, why.into())))
}

/// Takes in which keys a server lacks after the daemon `answered` a save
/// with the values of `typed`.
fn learn(lacking: &mut Lacking, answered: &Answered, typed: &[String]) {
    let left = match &**answered {
        Ok(left) => left,
        Err(McpEditError::Cleared { gone, unsure, .. }) => {
            lacking.extend(gone.iter().map(|name| (name.clone(), Lack::Gone)));
            if let Some(name) = unsure {
                lacking.entry(name.clone()).or_insert(Lack::Unsure);
            }
            return;
        }
        Err(McpEditError::Unanswered { gone, .. }) => {
            lacking.extend(gone.iter().map(|name| (name.clone(), Lack::Gone)));
            return;
        }
        Err(_) => return,
    };
    lacking.retain(|name, _| !typed.contains(name) || left.iter().any(|it| it.name == *name));
    for it in left {
        let SecretStep::Store { cleared } = it.step else {
            continue;
        };
        let lost = it.error.lost_answer();
        if cleared {
            let lack = if lost { Lack::Unsure } else { Lack::Gone };
            lacking.insert(it.name.clone(), lack);
        } else if lost {
            // One that had a value has one still, whichever.
            lacking
                .entry(it.name.clone())
                .and_modify(|lack| *lack = Lack::Unsure);
        }
    }
}

/// What a change left undone with stored secrets, in a sentence or two,
/// if anything.
fn left_over(left: &[LeftSecret]) -> Option<SharedString> {
    let steps = [
        SecretStep::Store { cleared: true },
        SecretStep::Store { cleared: false },
        SecretStep::Delete,
    ];
    let said: Vec<String> = steps
        .into_iter()
        .filter_map(|step| {
            let of: Vec<&LeftSecret> = left.iter().filter(|it| it.step == step).collect();
            let first = of.first()?;
            let names: Vec<&str> = of.iter().map(|it| it.name.as_str()).collect();
            let names = names.join(", ");
            let why = &first.error;
            Some(match step {
                SecretStep::Store { cleared: true } => format!(
                    "Couldn't store {names}: {why}. The server waits for it; type it again in Edit."
                ),
                // The one before is still stored, if there was one.
                SecretStep::Store { cleared: false } => {
                    format!("Couldn't store {names}: {why}. Type it again in Edit.")
                }
                SecretStep::Delete => format!("Couldn't delete its stored {names}: {why}"),
            })
        })
        .collect();
    (!said.is_empty()).then(|| said.join(" ").into())
}
