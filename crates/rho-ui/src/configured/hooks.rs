//! Changes Settings asks of a machine's hooks: adding or editing one,
//! turning it on or off, and removing it, kept as [`super::changes`] keeps
//! each kind's; Edit file…, which writes the user's file whole; and
//! whether its sessions trust their projects' hooks.
//!
//! A machine takes one hooks change at a time ([`Configured::hooks_busy`]):
//! each writes its file against the revision it read, so a second sent to
//! the same file before the first lands would be refused.

use std::future::Future;

use gpui_kit::{App, Context, Task};
use rho_ui_core::{
    agent_settings::ConfigRevision, Daemon, DaemonError, Enablement, HookConfigEntry, HookDraft,
    HookEditError, HookTrust, HooksConfigScope, HooksFileRead,
};

use super::{ChangeState, Changes, Configured, MachineConfig, Outcome, Unsaved};
use crate::{machines::MachineId, settings};

/// A hook, by its file and its name there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HookKey {
    pub(crate) file: HooksConfigScope,
    pub(crate) id: String,
}

/// A change to one hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HookChange {
    Set(Enablement),
    Remove,
    /// The whole hook, from Add or Edit.
    Save,
}

/// Whether `machine`'s sessions trust their projects' hooks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MachineHookTrust {
    pub(crate) trust: HookTrust,
    /// Whether the environment the sessions run in says so, over what the
    /// user chose.
    pub(crate) by_environment: bool,
}

impl Configured {
    /// Whether the sessions `machine` opens now trust their projects'
    /// hooks, while it is connected.
    pub(crate) fn hook_trust(&self, machine: &MachineId) -> Option<MachineHookTrust> {
        let daemon = &self.entry(machine)?.daemon;
        Some(MachineHookTrust {
            trust: daemon.hook_trust(),
            by_environment: daemon.environment_hook_trust().is_some(),
        })
    }

    /// Has the sessions `machine` opens from now on trust their projects'
    /// hooks as the user chose, and saves the choice. The app, following
    /// the settings, gives it to the daemons and has the hooks read as they
    /// now load ([`Self::follow_hook_trust`]).
    pub(crate) fn set_hook_trust(machine: &MachineId, trust: HookTrust, cx: &mut App) {
        settings::update(cx, |settings| settings.set_hook_trust(machine, trust));
    }

    /// Reads a machine's hooks again once its sessions trust their
    /// projects' hooks otherwise than when they were last read.
    pub(crate) fn follow_hook_trust(&mut self, cx: &mut Context<'_, Self>) {
        let changed: Vec<MachineId> = self
            .machines
            .iter()
            .filter(|entry| {
                let read = entry.read_with;
                read.is_some_and(|trust| trust != entry.daemon.hook_trust())
            })
            .map(|entry| entry.id.clone())
            .collect();
        for machine in changed {
            self.reread(&machine, cx);
        }
    }

    /// Whether a change to one of `machine`'s hooks is on its way, which
    /// holds back the next.
    pub(crate) fn hooks_busy(&self, machine: &MachineId) -> bool {
        self.entry(machine)
            .is_some_and(|entry| entry.hook_changes.busy(entry.latest()))
    }

    /// Where the latest change to hook `key` of `machine` stands, if any.
    pub(crate) fn hook_change_state(
        &self,
        machine: &MachineId,
        key: &HookKey,
    ) -> Option<ChangeState<HookChange>> {
        let entry = self.entry(machine)?;
        entry.hook_changes.state(key, entry.latest())
    }

    /// Asks `machine`'s daemon to turn hook `key` on or off.
    pub(crate) fn set_hook_enabled(
        &mut self,
        machine: &MachineId,
        key: HookKey,
        enablement: Enablement,
        cx: &mut Context<'_, Self>,
    ) {
        let asked = key.clone();
        let task = self.track_hook(machine, key, HookChange::Set(enablement), cx, {
            async move |daemon: Daemon| {
                daemon
                    .set_hook_enabled(&asked.file, &asked.id, enablement)
                    .await
            }
        });
        if let Some(task) = task {
            task.detach();
        }
    }

    /// Asks `machine`'s daemon to remove hook `key` from its file.
    pub(crate) fn remove_hook(
        &mut self,
        machine: &MachineId,
        key: HookKey,
        cx: &mut Context<'_, Self>,
    ) {
        let asked = key.clone();
        let task = self.track_hook(machine, key, HookChange::Remove, cx, {
            async move |daemon: Daemon| daemon.remove_hook(&asked.file, &asked.id).await
        });
        if let Some(task) = task {
            task.detach();
        }
    }

    /// Asks `machine`'s daemon to write `draft` to `file`; answers with
    /// what came of it, for the dialog. `None`, sending nothing, while
    /// another change to a hook is on its way or the machine is gone.
    pub(crate) fn save_hook(
        &mut self,
        machine: &MachineId,
        file: HooksConfigScope,
        draft: HookDraft,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<(), HookEditError>>> {
        let key = HookKey {
            file: file.clone(),
            id: draft.id.trim().to_owned(),
        };
        self.track_hook(machine, key, HookChange::Save, cx, {
            async move |daemon: Daemon| daemon.save_hook(&file, &draft).await
        })
    }

    /// Reads the hooks of `file` on `machine`, to find out what became of a
    /// save. `None` once the machine is gone.
    pub(crate) fn read_hooks(
        &self,
        machine: &MachineId,
        file: HooksConfigScope,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<Vec<HookConfigEntry>, HookEditError>>> {
        let daemon = self.entry(machine)?.daemon.clone();
        Some(cx.spawn(async move |_, _| Ok(daemon.hooks_to_edit(&file).await?.hooks)))
    }

    /// Reads the user's hooks file on `machine`, as text, for Edit file….
    pub(crate) fn read_hooks_file(
        &self,
        machine: &MachineId,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<Option<HooksFileRead>, DaemonError>>> {
        let daemon = self.entry(machine)?.daemon.clone();
        Some(cx.spawn(async move |_, _| daemon.hooks_file().await))
    }

    /// Writes the user's hooks file on `machine` as `text`, against
    /// `revision`, then reads it all again. `None`, sending
    /// nothing, while a change to a hook is on its way.
    ///
    /// It isn't tracked as a hook's change is: its dialog stays open and
    /// busy until it lands, and a row's change sent meanwhile is refused
    /// for the revision it read, not lost.
    pub(crate) fn save_hooks_file(
        &mut self,
        machine: &MachineId,
        revision: ConfigRevision,
        text: String,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<(), Unsaved>>> {
        if self.hooks_busy(machine) {
            return None;
        }
        let daemon = self.entry(machine)?.daemon.clone();
        let saved = async move { daemon.set_hooks_file(revision, Some(text)).await };
        Some(Self::save_file(machine, None, saved, cx))
    }

    /// Runs `run` on `machine`'s daemon for `change` to hook `key`
    /// ([`Configured::track`]), unless a change is on its way
    /// ([`Self::hooks_busy`]).
    fn track_hook<F>(
        &mut self,
        machine: &MachineId,
        key: HookKey,
        change: HookChange,
        cx: &mut Context<'_, Self>,
        run: impl FnOnce(Daemon) -> F + 'static,
    ) -> Option<Task<Result<(), HookEditError>>>
    where
        F: Future<Output = Result<(), HookEditError>> + 'static,
    {
        fn changes(entry: &mut MachineConfig) -> &mut Changes<HookKey, HookChange> {
            &mut entry.hook_changes
        }
        if self.hooks_busy(machine) {
            return None;
        }
        self.track(machine, changes, (key, change, None), cx, run)
    }
}

impl From<Result<(), HookEditError>> for Outcome {
    fn from(answer: Result<(), HookEditError>) -> Self {
        match answer {
            Ok(()) => Self::Done(None),
            Err(error) => Self::Failed(error.to_string().into()),
        }
    }
}
