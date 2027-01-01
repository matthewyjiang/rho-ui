//! What each connected machine's rho configuration sets up for its
//! sessions, for Settings → MCP & hooks, Plugins, Skills, Prompts and Agents: the MCP
//! servers of its `config.toml` and plugins, its hooks files with the hooks
//! they define, its agent plugins, the skills a session finds ([`skills`])
//! and the agents it loads, as a
//! session in one workspace would see them, with the entries of its
//! `config.toml` and hooks files that the dialogs edit; and the user's
//! global instructions, prompt templates and per-model prompts ([`prompts`]). All are read at
//! once, since a plugin brings MCP servers and agents.
//! How hooks are worded, which the panel's Hooks surface shares, is here
//! too.
//!
//! Nothing pushes changes to them. The pages read them when Settings
//! opens, when another machine or project is picked, on Refresh, and after
//! each change to a plugin or an agent, which it also sends. The latest read wins: an
//! earlier one still on its way, for another project, answers for nothing.
//!
//! A change to a plugin, an MCP server ([`mcp`]), a hook ([`hooks`]) or an
//! agent ([`agents`]) is kept as [`changes`] keeps each kind's.

use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    path::{Path, PathBuf},
};

use gpui_kit::{Context, SharedString, Task};
use rho_ui_core::{
    AgentError, AgentsListResponse, Daemon, DaemonError, Enablement, HookEditError, HookEvent,
    HookWarning, HooksConfigGetResponse, HooksConfigScope, HooksListResponse, IfExists,
    InstructionsFileGetResponse, McpConfigGetResponse, McpListResponse, ModelPromptsListResponse,
    Plugin, PluginError, PluginInstallSource, PluginScope, PluginTarget, PluginUpdateOutcome,
    PluginsUpdateResponse, PromptTemplatesListResponse, SkillsListResponse,
};

use crate::machines::MachineId;

mod agents;
mod changes;
mod extensions;
pub(crate) use extensions::{ExtensionChange, ExtensionWrite};
mod hooks;
mod mcp;
mod prompts;
mod skills;

pub(crate) use agents::{AgentChange, AgentKey};

pub(crate) use changes::{ChangeState, Outcome};
use changes::{Changes, Stage};
pub(crate) use hooks::{HookChange, HookKey};
pub(crate) use mcp::{Lack, Lacking, McpChange, Notice as McpNotice};
pub(crate) use prompts::{named_model, GlobalFile, ModelPromptDraft};
pub(crate) use skills::{Deletable, OwnSkill, Place, SkillKey};

/// Why a file, or an entry of one, isn't known to be saved.
pub(crate) enum Unsaved {
    /// The daemon refused the revision sent (`ConfigConflict`): the file
    /// changed since, or, for an agent's, another rho holds its edit lock.
    Changed,
    /// The connection went before the daemon answered: it may have written it.
    Unanswered,
    /// Anything else, as the daemon said it.
    Refused(SharedString),
}

impl Unsaved {
    /// Why, where nothing offers a way on from it.
    pub(crate) fn why(&self) -> SharedString {
        match self {
            Self::Changed => {
                "It changed after you opened it, or another Rho is changing it.".into()
            }
            Self::Unanswered => "The connection dropped first.".into(),
            Self::Refused(why) => why.clone(),
        }
    }
}

impl From<DaemonError> for Unsaved {
    fn from(error: DaemonError) -> Self {
        match error {
            DaemonError::Conflict(_) => Self::Changed,
            error if error.lost_answer() => Self::Unanswered,
            error => Self::Refused(error.to_string().into()),
        }
    }
}

/// An entry's conflict says which entry it is about, so its words stay.
impl From<HookEditError> for Unsaved {
    fn from(error: HookEditError) -> Self {
        match error {
            HookEditError::Daemon(error) if error.lost_answer() => Self::Unanswered,
            error => Self::Refused(error.to_string().into()),
        }
    }
}

impl From<AgentError> for Unsaved {
    fn from(error: AgentError) -> Self {
        match error {
            AgentError::Daemon(error) => error.into(),
            error => Self::Refused(error.to_string().into()),
        }
    }
}

/// What one listing said.
pub(crate) enum Answer<T> {
    Listed(T),
    /// The daemon is older than the listing.
    TooOld,
    /// The daemon's reason, as a `config.toml` that doesn't load.
    Failed(SharedString),
}

impl<T> From<Result<Option<T>, DaemonError>> for Answer<T> {
    fn from(answer: Result<Option<T>, DaemonError>) -> Self {
        match answer {
            Ok(Some(listed)) => Self::Listed(listed),
            Ok(None) => Self::TooOld,
            Err(error) => Self::Failed(error.to_string().into()),
        }
    }
}

/// One read of a machine's MCP servers, hooks and plugins.
pub(crate) struct Reading {
    /// Its number, among every read's.
    pub(crate) ask: u64,
    /// The project directory they were read for, if any.
    pub(crate) workspace: Option<PathBuf>,
    pub(crate) mcp: Answer<McpListResponse>,
    /// The entries of `config.toml`'s servers, which Edit starts from,
    /// and whose method an older daemon lacks: then servers can't be added
    /// or edited from Settings.
    pub(crate) mcp_entries: Answer<McpConfigGetResponse>,
    pub(crate) hooks: Answer<HooksListResponse>,
    /// The hooks of each file listed, which Add and Edit start from.
    pub(crate) hook_entries: HookEntries,
    pub(crate) plugins: Answer<Vec<Plugin>>,
    pub(crate) extensions: Answer<rho_ui_core::ExtensionsListResponse>,
    pub(crate) agents: Answer<AgentsListResponse>,
    pub(crate) instructions: Answer<InstructionsFileGetResponse>,
    pub(crate) prompts: Answer<PromptTemplatesListResponse>,
    pub(crate) model_prompts: Answer<ModelPromptsListResponse>,
    pub(crate) skills: Answer<SkillsListResponse>,
}

/// The hooks of the user's file and, read for a project, its project's,
/// each as `rho/hooks/config/get` gives them: an older daemon lacks the
/// method, and a file that doesn't parse can't be read so.
pub(crate) struct HookEntries {
    pub(crate) user: Answer<HooksConfigGetResponse>,
    pub(crate) project: Option<Answer<HooksConfigGetResponse>>,
}

/// One connected machine's.
struct MachineConfig {
    id: MachineId,
    daemon: Daemon,
    /// The latest read that answered.
    read: Option<Reading>,
    /// The read on its way, by its number, and the workspace it asks
    /// about. What was read stays until it answers.
    asking: Option<(u64, Option<PathBuf>)>,
    /// The latest change to each plugin, by the workspace it was asked for.
    plugin_changes: Changes<PluginKey, Change>,
    extension_change: ExtensionChange,
    /// The latest Update all, by the workspace it was asked for.
    update_all: Option<UpdateAll>,
    /// The latest change to each MCP server of its `config.toml`.
    mcp_changes: Changes<String, McpChange>,
    /// What the user did with the notice of a change, by its id.
    mcp_notice: Option<(u64, McpNotice)>,
    /// The servers of its `config.toml` their rows are testing.
    mcp_tests: BTreeSet<String>,
    /// The latest change to each hook of its hooks files.
    hook_changes: Changes<HookKey, HookChange>,
    /// The latest change to each agent, by the workspace it was asked for.
    agent_changes: Changes<AgentKey, AgentChange>,
    /// The latest deletion of each global file.
    deletions: Changes<GlobalFile, ()>,
    /// The latest deletion of each of the user's skills.
    skill_deletions: Changes<OwnSkill, ()>,
}

impl MachineConfig {
    /// The number of its latest read that answered.
    fn latest(&self) -> Option<u64> {
        self.read.as_ref().map(|it| it.ask)
    }
}

/// A plugin, by the workspace its change was asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PluginKey {
    workspace: Option<PathBuf>,
    target: PluginTarget,
}

/// A change the Plugins page asks of a daemon for one plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Enable,
    Disable,
    /// Fetch its git source again.
    Update,
    Remove,
}

/// Where Update all stands, for the page.
#[derive(Clone, Debug)]
pub(crate) enum UpdateAllState {
    Running,
    /// Done; what it says, such as why it failed or which plugins it
    /// skipped.
    Said(SharedString),
}

struct UpdateAll {
    id: u64,
    workspace: Option<PathBuf>,
    stage: Stage<SharedString>,
}

/// Every connected machine's MCP servers and hooks. A machine that isn't
/// connected has none: [`crate::machines::Machines`] says why.
#[derive(Default)]
pub(crate) struct Configured {
    machines: Vec<MachineConfig>,
    /// The keys saves cut short left MCP servers without
    /// ([`Self::mcp_lacking`]), kept while a machine is away.
    lacking: BTreeMap<(MachineId, String), Lacking>,
    /// Numbers each read, so only the latest one answers: a read sent on
    /// an earlier connection, or for another project, answers for nothing.
    asks: u64,
}

impl MachineConfig {
    /// The workspace it was last asked to read for, on its way or read.
    fn last_asked(&self) -> Option<&Option<PathBuf>> {
        match &self.asking {
            Some((_, asked)) => Some(asked),
            None => self.read.as_ref().map(|read| &read.workspace),
        }
    }
}

impl Configured {
    fn entry(&self, machine: &MachineId) -> Option<&MachineConfig> {
        self.machines.iter().find(|entry| entry.id == *machine)
    }

    fn entry_mut(&mut self, machine: &MachineId) -> Option<&mut MachineConfig> {
        self.machines.iter_mut().find(|entry| entry.id == *machine)
    }

    /// `machine`'s latest read, while it is connected.
    pub(crate) fn reading(&self, machine: &MachineId) -> Option<&Reading> {
        self.entry(machine)?.read.as_ref()
    }

    /// The read of `machine`, if it is for `workspace`.
    pub(crate) fn reading_in(
        &self,
        machine: &MachineId,
        workspace: Option<&Path>,
    ) -> Option<&Reading> {
        self.reading(machine)
            .filter(|reading| reading.workspace.as_deref() == workspace)
    }

    /// Whether a read of `machine` is on its way.
    pub(crate) fn asking(&self, machine: &MachineId) -> bool {
        self.entry(machine)
            .is_some_and(|entry| entry.asking.is_some())
    }

    /// `machine` connected to `daemon`, replacing what an earlier
    /// connection read. Nothing is read until the page asks.
    pub(crate) fn connected(
        &mut self,
        machine: &MachineId,
        daemon: Daemon,
        cx: &mut Context<'_, Self>,
    ) {
        self.forget(machine, cx);
        self.machines.push(MachineConfig {
            id: machine.clone(),
            daemon,
            read: None,
            asking: None,
            plugin_changes: Changes::default(),
            extension_change: ExtensionChange::Idle,
            update_all: None,
            mcp_changes: Changes::default(),
            mcp_notice: None,
            mcp_tests: BTreeSet::new(),
            hook_changes: Changes::default(),
            agent_changes: Changes::default(),
            deletions: Changes::default(),
            skill_deletions: Changes::default(),
        });
        cx.notify();
    }

    /// `machine`'s connection is gone, or the machine is.
    pub(crate) fn forget(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let before = self.machines.len();
        self.machines.retain(|entry| entry.id != *machine);
        if self.machines.len() != before {
            cx.notify();
        }
    }

    /// Reads `machine`'s for `workspace`, unless they were read for it,
    /// or a read for it is on its way.
    pub(crate) fn ensure_read(
        &mut self,
        machine: &MachineId,
        workspace: Option<PathBuf>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.entry(machine) else {
            return;
        };
        if entry.last_asked() != Some(&workspace) {
            self.read(machine, workspace, cx);
        }
    }

    /// Reads `machine`'s afresh for the workspace last asked for, as after
    /// a change made elsewhere, unless nothing was read of it yet.
    pub(crate) fn reread(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(workspace) = self.entry(machine).and_then(MachineConfig::last_asked) else {
            return;
        };
        let workspace = workspace.clone();
        self.read(machine, workspace, cx);
    }

    /// Reads `machine`'s for `workspace` afresh, in place of any read on
    /// its way.
    pub(crate) fn read(
        &mut self,
        machine: &MachineId,
        workspace: Option<PathBuf>,
        cx: &mut Context<'_, Self>,
    ) {
        self.asks += 1;
        let ask = self.asks;
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        entry.asking = Some((ask, workspace.clone()));
        let daemon = entry.daemon.clone();
        let id = machine.clone();
        cx.spawn(async move |this, cx| {
            let place = workspace.as_deref();
            let project = place.map(|it| HooksConfigScope::Project {
                workspace: it.to_path_buf(),
            });
            let project_hooks = async {
                match &project {
                    Some(file) => Some(daemon.hooks_config(file).await),
                    None => None,
                }
            };
            let global = async {
                futures::join!(
                    daemon.instructions_file(),
                    daemon.prompt_templates(place),
                    daemon.model_prompts()
                )
            };
            let (
                mcp,
                mcp_entries,
                hooks,
                plugins,
                extensions,
                agents,
                user_hooks,
                project_hooks,
                (instructions, prompts, model_prompts),
                skills,
            ) = futures::join!(
                daemon.configured_mcp_servers(place),
                daemon.mcp_config(),
                daemon.configured_hooks(place),
                daemon.plugins(place),
                daemon.extensions(place),
                daemon.agents(place),
                daemon.hooks_config(&HooksConfigScope::User),
                project_hooks,
                global,
                daemon.skills(place),
            );
            let _ = this.update(cx, |this, cx| {
                let Some(entry) = this.entry_mut(&id).filter(|entry| {
                    entry
                        .asking
                        .as_ref()
                        .is_some_and(|(asked, _)| *asked == ask)
                }) else {
                    return;
                };
                entry.asking = None;
                entry.read = Some(Reading {
                    ask,
                    workspace,
                    mcp: mcp.into(),
                    mcp_entries: mcp_entries.into(),
                    hooks: hooks.into(),
                    hook_entries: HookEntries {
                        user: user_hooks.into(),
                        project: project_hooks.map(Answer::from),
                    },
                    plugins: plugins.into(),
                    extensions: extensions.into(),
                    agents: agents.into(),
                    instructions: instructions.into(),
                    prompts: prompts.into(),
                    model_prompts: model_prompts.into(),
                    skills: skills.into(),
                });
                entry.extension_change.refreshed();
                this.outdate_lacking(&id);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Reads `machine`'s again, for the project it shows now, which may not
    /// be `changed`, the one a change was asked for. Returns the read's
    /// number, while the machine is connected.
    fn read_again(
        &mut self,
        machine: &MachineId,
        changed: Option<PathBuf>,
        cx: &mut Context<'_, Self>,
    ) -> Option<u64> {
        let entry = self.entry(machine)?;
        let workspace = match (&entry.asking, &entry.read) {
            (Some((_, asked)), _) => asked.clone(),
            (None, Some(read)) => read.workspace.clone(),
            (None, None) => changed,
        };
        self.read(machine, workspace, cx);
        Some(self.asks)
    }

    /// Runs `saved`, a write of a whole file on `machine`, then, once it's
    /// written or found changed, reads it all again, as a change for `workspace` does. It
    /// isn't tracked as a row's change is: the file's dialog stays open and
    /// busy until it lands.
    fn save_file<E: Into<Unsaved>>(
        machine: &MachineId,
        workspace: Option<PathBuf>,
        saved: impl Future<Output = Result<(), E>> + 'static,
        cx: &mut Context<'_, Self>,
    ) -> Task<Result<(), Unsaved>> {
        let machine = machine.clone();
        cx.spawn(async move |this, cx| {
            let saved = saved.await.map_err(Into::into);
            if matches!(saved, Ok(()) | Err(Unsaved::Changed)) {
                let _ = this.update(cx, |this, cx| this.read_again(&machine, workspace, cx));
            }
            saved
        })
    }

    /// Where the latest change to `target` in `workspace` stands, if any.
    pub(crate) fn change_state(
        &self,
        machine: &MachineId,
        workspace: Option<&PathBuf>,
        target: &PluginTarget,
    ) -> Option<ChangeState<Change>> {
        let entry = self.entry(machine)?;
        let key = PluginKey {
            workspace: workspace.cloned(),
            target: target.clone(),
        };
        entry.plugin_changes.state(&key, entry.latest())
    }

    /// Where the latest Update all of `machine` in `workspace` stands, if
    /// any.
    pub(crate) fn update_all_state(
        &self,
        machine: &MachineId,
        workspace: Option<&PathBuf>,
    ) -> Option<UpdateAllState> {
        let entry = self.entry(machine)?;
        let all = entry
            .update_all
            .as_ref()
            .filter(|all| all.workspace.as_ref() == workspace)?;
        match all.stage.settled(entry.latest()) {
            Ok(said) => said.map(UpdateAllState::Said),
            Err(()) => Some(UpdateAllState::Running),
        }
    }

    /// Asks `machine`'s daemon for `change` to `target` in `workspace`
    /// ([`Configured::track`]). Plugins take their changes at once: each
    /// names its own plugin.
    pub(crate) fn change_plugin(
        &mut self,
        machine: &MachineId,
        workspace: Option<PathBuf>,
        target: PluginTarget,
        change: Change,
        cx: &mut Context<'_, Self>,
    ) {
        fn changes(entry: &mut MachineConfig) -> &mut Changes<PluginKey, Change> {
            &mut entry.plugin_changes
        }
        let key = PluginKey {
            workspace: workspace.clone(),
            target: target.clone(),
        };
        let run = async move |daemon: Daemon| {
            let place = workspace.as_deref();
            let asked = target.clone();
            let done = match change {
                Change::Enable | Change::Disable => {
                    let enablement = if change == Change::Enable {
                        Enablement::Enabled
                    } else {
                        Enablement::Disabled
                    };
                    daemon
                        .set_plugin_enabled(asked, enablement, place)
                        .await
                        .map(|_| Outcome::Done(None))
                }
                Change::Remove => daemon
                    .remove_plugin(asked, place)
                    .await
                    .map(|_| Outcome::Done(None)),
                Change::Update => daemon
                    .update_plugins(Some(asked), place)
                    .await
                    .map(|answer| update_state(&answer, &target)),
            };
            done.unwrap_or_else(|error| Outcome::Failed(error.to_string().into()))
        };
        let changed = key.workspace.clone();
        if let Some(task) = self.track(machine, changes, (key, change, changed), cx, run) {
            task.detach();
        }
    }

    /// Fetches every git install of `machine` again, the user's and
    /// `workspace`'s project's; each of `git` is busy meanwhile, but for
    /// one whose own change is still on its way.
    pub(crate) fn update_all_plugins(
        &mut self,
        machine: &MachineId,
        workspace: Option<PathBuf>,
        git: &[PluginTarget],
        cx: &mut Context<'_, Self>,
    ) {
        self.asks += 1;
        let id = self.asks;
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        let daemon = entry.daemon.clone();
        // A change still on its way keeps its row: its answer says more
        // than the update's.
        let keys: Vec<PluginKey> = git
            .iter()
            .map(|target| PluginKey {
                workspace: workspace.clone(),
                target: target.clone(),
            })
            .filter(|key| !entry.plugin_changes.asked().any(|it| it == key))
            .collect();
        for key in keys {
            entry.plugin_changes.start(id, key, Change::Update);
        }
        entry.update_all = Some(UpdateAll {
            id,
            workspace: workspace.clone(),
            stage: Stage::Asked,
        });
        cx.notify();
        let machine = machine.clone();
        cx.spawn(async move |this, cx| {
            let answer = daemon.update_plugins(None, workspace.as_deref()).await;
            let _ = this.update(cx, |this, cx| {
                let Some(read) = this.read_again(&machine, workspace, cx) else {
                    return;
                };
                let Some(entry) = this.entry_mut(&machine) else {
                    return;
                };
                entry.plugin_changes.answer(id, read, |key| match &answer {
                    Ok(answer) => update_state(answer, &key.target),
                    // Update all says why it failed.
                    Err(_) => Outcome::Done(None),
                });
                if let Some(all) = entry.update_all.as_mut().filter(|all| all.id == id) {
                    let said = match &answer {
                        Ok(answer) if answer.untrusted.is_empty() => None,
                        Ok(answer) => Some(format!(
                            "Skipped {}: the project isn't trusted.",
                            answer.untrusted.join(", ")
                        )),
                        Err(error) => Some(format!("Update all failed: {error}")),
                    };
                    all.stage = Stage::Answered {
                        read,
                        said: said.map(SharedString::from),
                    };
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Installs a plugin from `source` on `machine`, then reads it all
    /// again; `None` while it isn't connected.
    pub(crate) fn install_plugin(
        &mut self,
        machine: &MachineId,
        workspace: Option<PathBuf>,
        (source, scope): (PluginInstallSource, PluginScope),
        if_exists: IfExists,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<Plugin, PluginError>>> {
        let daemon = self.entry(machine)?.daemon.clone();
        let machine = machine.clone();
        Some(cx.spawn(async move |this, cx| {
            let installed = daemon
                .install_plugin(source, scope, if_exists, workspace.as_deref())
                .await;
            let _ = this.update(cx, |this, cx| this.read_again(&machine, workspace, cx));
            installed
        }))
    }
}

/// Only a machine whose Rho was replaced by an older one since the page read
/// it gets here.
fn too_old() -> DaemonError {
    DaemonError::Refused("Rho there is too old for this.".to_owned())
}

/// What an update came to for `target`: nothing to say when it didn't
/// fetch it.
fn update_state(answer: &PluginsUpdateResponse, target: &PluginTarget) -> Outcome {
    let Some(update) = answer
        .results
        .iter()
        .find(|update| update.plugin == *target)
    else {
        return Outcome::Done(None);
    };
    match &update.outcome {
        PluginUpdateOutcome::Updated { previous, current } => Outcome::Done(Some(
            format!("Updated from {} to {}.", short(previous), short(current)).into(),
        )),
        PluginUpdateOutcome::UpToDate { commit } => {
            Outcome::Done(Some(format!("Up to date at {}.", short(commit)).into()))
        }
        PluginUpdateOutcome::Failed { message, .. } => Outcome::Failed(message.clone().into()),
        _ => Outcome::Done(None),
    }
}

/// A commit as git abbreviates it.
pub(crate) fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// What `warning` means, if this rho-ui knows it.
pub(crate) fn warning_line(warning: &HookWarning) -> Option<String> {
    match warning {
        HookWarning::MissingEditTools { tools } => Some(format!(
            "Doesn't name {}, which a session may edit with instead.",
            tools.join(", ")
        )),
        _ => None,
    }
}

/// `event` by the name a hooks file gives it.
pub(crate) fn event_name(event: HookEvent) -> &'static str {
    match event {
        HookEvent::SessionStarted => "session_started",
        HookEvent::BeforeToolUse => "before_tool_use",
        HookEvent::AfterToolUse => "after_tool_use",
        HookEvent::RunCompleted => "run_completed",
        HookEvent::RunFailed => "run_failed",
        HookEvent::InputRequested => "input_requested",
        HookEvent::SessionCompleted => "session_completed",
        HookEvent::SessionFailed => "session_failed",
        HookEvent::WorkflowStarted => "workflow_started",
        HookEvent::WorkflowNodeStarted => "workflow_node_started",
        HookEvent::WorkflowNodeFinished => "workflow_node_finished",
        HookEvent::WorkflowCompleted => "workflow_completed",
        HookEvent::WorkflowFailed => "workflow_failed",
        HookEvent::WorkflowCancelled => "workflow_cancelled",
        _ => "another event",
    }
}
