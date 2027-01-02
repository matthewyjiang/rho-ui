//! Changes Settings asks of a machine's hooks: adding or editing one,
//! turning it on or off, and removing it, kept as [`super::changes`] keeps
//! each kind's; and Edit file…, which writes the user's file whole.
//!
//! A machine takes one hooks change at a time ([`Configured::hooks_busy`]):
//! each writes its file against the revision it read, so a second sent to
//! the same file before the first lands would be refused.

use std::future::Future;

use gpui_kit::{Context, SharedString, Task};
use rho_ui_core::{
    agent_settings::ConfigRevision, Daemon, DaemonError, Enablement, HookConfigEntry, HookDraft,
    HookEditError, HooksConfigScope, HooksFileRead, OpenSessions,
};

use super::{ChangeState, Changes, Configured, MachineConfig, Outcome, Unsaved};
use crate::machines::MachineId;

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

impl Configured {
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
    ) -> Option<Task<Result<OpenSessions, HookEditError>>> {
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
        let saved = Self::save_file(machine, None, saved, cx);
        let machine = machine.clone();
        Some(cx.spawn(async move |this, cx| {
            let open = saved.await?;
            let _ = this.update(cx, |this, cx| {
                if let Some(entry) = this.entry_mut(&machine) {
                    let file = HooksConfigScope::User;
                    // What a change to a hook said is of the file before.
                    entry.hook_changes.forget(|key| key.file == file);
                    entry.say_of_file(&file, said_of(open));
                    cx.notify();
                }
            });
            Ok(())
        }))
    }

    /// What the open sessions of `machine` make of the latest change to
    /// `file`, if no hook's row says it: a hook's removal, or Edit file….
    pub(crate) fn hooks_file_left(
        &self,
        machine: &MachineId,
        file: &HooksConfigScope,
    ) -> Option<SharedString> {
        let left = &self.entry(machine)?.hooks_files_left;
        let (_, said) = left.iter().find(|(of, _)| of == file)?;
        Some(said.clone())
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
    ) -> Option<Task<Result<OpenSessions, HookEditError>>>
    where
        F: Future<Output = Result<OpenSessions, HookEditError>> + 'static,
    {
        fn changes(entry: &mut MachineConfig) -> &mut Changes<HookKey, HookChange> {
            &mut entry.hook_changes
        }
        if self.hooks_busy(machine) {
            return None;
        }
        let file = key.file.clone();
        let changed = self.track(machine, changes, (key, change, None), cx, run)?;
        let machine = machine.clone();
        Some(cx.spawn(async move |this, cx| {
            let outcome = changed.await;
            if let Ok(open) = outcome {
                let said = match change {
                    HookChange::Remove => said_of(open),
                    HookChange::Set(_) | HookChange::Save => None,
                };
                let _ = this.update(cx, |this, cx| {
                    if let Some(entry) = this.entry_mut(&machine) {
                        entry.say_of_file(&file, said);
                        cx.notify();
                    }
                });
            }
            outcome
        }))
    }
}

impl MachineConfig {
    /// `file` changed: its row says `said`, in place of what it said of the
    /// change before.
    fn say_of_file(&mut self, file: &HooksConfigScope, said: Option<SharedString>) {
        self.hooks_files_left.retain(|(of, _)| of != file);
        self.hooks_files_left
            .extend(said.map(|said| (file.clone(), said)));
    }
}

/// What to say where a change was saved that open sessions don't take.
fn said_of(open: OpenSessions) -> Option<SharedString> {
    match open {
        OpenSessions::Take => None,
        OpenSessions::Keep => Some(
            "Open sessions won't pick up this change until Rho restarts. New sessions get it \
             right away."
                .into(),
        ),
    }
}

impl From<Result<OpenSessions, HookEditError>> for Outcome {
    fn from(answer: Result<OpenSessions, HookEditError>) -> Self {
        match answer {
            Ok(open) => Self::Done(said_of(open)),
            Err(error) => Self::Failed(error.to_string().into()),
        }
    }
}
