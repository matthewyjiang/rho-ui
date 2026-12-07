//! Changes Settings → Agents asks of a machine's agents: setting or
//! clearing an agent's model override and deleting one of the user's agent
//! files, each kept as [`super::changes`] keeps each kind's; and reading
//! and writing an agent's file whole, for its dialog.
//!
//! An agent's changes go at once, as each names its own agent. Each reads
//! it all again, since the agents a session loads follow from all of them.

use std::{future::Future, path::PathBuf};

use gpui_kit::{Context, SharedString, Task};
use rho_ui_core::{
    agent_settings::{ConfigRevision, ModelSelection},
    AgentError, AgentOrigin, AgentsFileGetResponse, Daemon, ReasoningLevel,
};

use super::{ChangeState, Changes, Configured, MachineConfig, Outcome};
use crate::machines::MachineId;

/// An agent, by its id among those listed for a workspace, `None` for the
/// daemon's home.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentKey {
    pub(crate) workspace: Option<PathBuf>,
    pub(crate) id: String,
}

/// A change to one agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentChange {
    /// Its model override, set or cleared.
    Model,
    /// Its file, deleted.
    Delete,
}

impl Configured {
    /// Where the latest change to agent `key` stands, if any.
    pub(crate) fn agent_change_state(
        &self,
        machine: &MachineId,
        key: &AgentKey,
    ) -> Option<ChangeState<AgentChange>> {
        let entry = self.entry(machine)?;
        entry.agent_changes.state(key, entry.latest())
    }

    /// Runs agent `key` on `model`, or clears its override when `model` is
    /// `None`. A new model keeps the reasoning level the override has now,
    /// read first, as rho takes an override without one as the agent's
    /// own level.
    pub(crate) fn set_agent_model(
        &mut self,
        machine: &MachineId,
        key: AgentKey,
        model: Option<ModelSelection>,
        cx: &mut Context<'_, Self>,
    ) {
        let asked = key.clone();
        self.track_agent(machine, key, AgentChange::Model, cx, async move |daemon| {
            let place = asked.workspace.as_deref();
            let reasoning = match &model {
                Some(_) => match override_reasoning(&daemon, &asked).await {
                    Ok(reasoning) => reasoning,
                    Err(why) => return Outcome::Failed(why),
                },
                None => None,
            };
            match daemon
                .set_agent_model(&asked.id, model, reasoning, place)
                .await
            {
                Ok(_) => Outcome::Done(None),
                Err(error) => Outcome::Failed(error.to_string().into()),
            }
        });
    }

    /// Deletes the file of the user's agent `key`; once the user confirmed.
    pub(crate) fn delete_agent(
        &mut self,
        machine: &MachineId,
        key: AgentKey,
        cx: &mut Context<'_, Self>,
    ) {
        let asked = key.clone();
        self.track_agent(machine, key, AgentChange::Delete, cx, async move |daemon| {
            let place = asked.workspace.as_deref();
            match daemon.delete_agent_file(&asked.id, place).await {
                Ok(deleted) => Outcome::Done(deleted.revealed.map(revealed)),
                Err(error) => Outcome::Failed(error.to_string().into()),
            }
        });
    }

    /// Reads agent `key`'s file on `machine`, as text, for its dialog.
    pub(crate) fn read_agent_file(
        &self,
        machine: &MachineId,
        key: &AgentKey,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<AgentsFileGetResponse, AgentError>>> {
        let daemon = self.entry(machine)?.daemon.clone();
        let key = key.clone();
        Some(cx.spawn(async move |_, _| daemon.agent_file(&key.id, key.workspace.as_deref()).await))
    }

    /// Writes agent `key`'s file on `machine` as `text`, against
    /// `revision` ([`Configured::save_file`]).
    pub(crate) fn save_agent_file(
        &mut self,
        machine: &MachineId,
        key: &AgentKey,
        revision: ConfigRevision,
        text: String,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Outcome>> {
        let daemon = self.entry(machine)?.daemon.clone();
        let AgentKey { workspace, id } = key.clone();
        let place = workspace.clone();
        let saved = async move {
            daemon
                .set_agent_file(&id, text, revision, place.as_deref())
                .await
                .map(drop)
        };
        let changed = "The file changed since this opened, or another Rho is editing it.";
        Some(Self::save_file(machine, (workspace, changed), saved, cx))
    }

    /// Runs `run` on `machine`'s daemon for `change` to agent `key`
    /// ([`Configured::track`]).
    fn track_agent<F>(
        &mut self,
        machine: &MachineId,
        key: AgentKey,
        change: AgentChange,
        cx: &mut Context<'_, Self>,
        run: impl FnOnce(Daemon) -> F + 'static,
    ) where
        F: Future<Output = Outcome> + 'static,
    {
        fn changes(entry: &mut MachineConfig) -> &mut Changes<AgentKey, AgentChange> {
            &mut entry.agent_changes
        }
        let workspace = key.workspace.clone();
        if let Some(task) = self.track(machine, changes, (key, change, workspace), cx, run) {
            task.detach();
        }
    }
}

/// The reasoning level of agent `key`'s override as its daemon has it now,
/// which the page's read may be behind; `None` without one.
async fn override_reasoning(
    daemon: &Daemon,
    key: &AgentKey,
) -> Result<Option<ReasoningLevel>, SharedString> {
    let listed = daemon
        .agents(key.workspace.as_deref())
        .await
        .map_err(|error| SharedString::from(error.to_string()))?;
    let set = listed
        .iter()
        .flat_map(|listed| &listed.agents)
        .find(|agent| agent.id == key.id)
        .and_then(|agent| agent.model_override.as_ref());
    Ok(set
        .and_then(|set| set.reasoning)
        .and_then(ReasoningLevel::from_wire))
}

/// What a delete says when it revealed a definition of `origin` the
/// deleted file shadowed, which applies now.
fn revealed(origin: AgentOrigin) -> SharedString {
    let tier = match origin {
        AgentOrigin::RhoHome | AgentOrigin::Project => "Another of your agents",
        AgentOrigin::AgentsHome => "A shared agent",
        AgentOrigin::UserPlugin | AgentOrigin::ProjectPlugin => "A plugin's agent",
        AgentOrigin::BuiltIn => "The built-in agent",
        _ => "Another agent",
    };
    format!("{tier} of this name applies now.").into()
}
