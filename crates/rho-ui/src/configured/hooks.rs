//! Changes Settings asks of a machine's hooks: adding or editing one,
//! turning it on or off, and removing it. As an MCP server's change, each
//! stays busy until a read sent after the daemon answered answers in turn,
//! so its row never shows the hook as it was; then what it said stays
//! until the hook's next change.
//!
//! A machine takes one hooks change at a time ([`Configured::hooks_busy`]):
//! each writes its file against the revision it read, so a second sent to
//! the same file before the first lands would be refused.

use std::future::Future;

use gpui_kit::{Context, SharedString, Task};
use rho_ui_core::{
    Daemon, DaemonError, Enablement, HookDraft, HookEditError, HooksConfigScope, HooksFileRead,
};

use super::{Configured, Stage};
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

/// What a change came to, once its read is in.
#[derive(Clone, Debug)]
pub(crate) enum HookResult {
    Done,
    /// It didn't land, and why.
    Failed(SharedString),
}

/// Where a hook's latest change stands.
#[derive(Clone, Debug)]
pub(crate) enum HookChangeState {
    Busy(HookChange),
    Settled(HookChange, HookResult),
}

/// One hook's latest change.
pub(super) struct HookTracked {
    /// Tells it from a later change of any hook.
    id: u64,
    key: HookKey,
    change: HookChange,
    stage: Stage<HookResult>,
}

impl Configured {
    /// Whether a change to one of `machine`'s hooks is on its way, which
    /// holds back the next.
    pub(crate) fn hooks_busy(&self, machine: &MachineId) -> bool {
        self.entry(machine).is_some_and(|entry| {
            entry
                .hook_changes
                .iter()
                .any(|change| change.stage.settled(entry.read.as_ref()).is_err())
        })
    }

    /// Where the latest change to hook `key` of `machine` stands, if any.
    pub(crate) fn hook_change_state(
        &self,
        machine: &MachineId,
        key: &HookKey,
    ) -> Option<HookChangeState> {
        let entry = self.entry(machine)?;
        let latest = entry
            .hook_changes
            .iter()
            .find(|change| change.key == *key)?;
        Some(match latest.stage.settled(entry.read.as_ref()) {
            Ok(result) => HookChangeState::Settled(latest.change, result?),
            Err(()) => HookChangeState::Busy(latest.change),
        })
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
    /// what came of it, for the dialog.
    pub(crate) fn save_hook(
        &mut self,
        machine: &MachineId,
        file: HooksConfigScope,
        draft: HookDraft,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<HookResult>> {
        let key = HookKey {
            file: file.clone(),
            id: draft.id.trim().to_owned(),
        };
        self.track_hook(machine, key, HookChange::Save, cx, {
            async move |daemon: Daemon| daemon.save_hook(&file, &draft).await
        })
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

    /// Writes the user's hooks file on `machine` as `text`, against the
    /// revision of `read`, then reads it all again. `None`, sending
    /// nothing, while a change to a hook is on its way.
    ///
    /// It isn't tracked as a hook's change is: its dialog stays open and
    /// busy until it lands, and a row's change sent meanwhile is refused
    /// for the revision it read, not lost.
    pub(crate) fn save_hooks_file(
        &mut self,
        machine: &MachineId,
        read: &HooksFileRead,
        text: String,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<HookResult>> {
        if self.hooks_busy(machine) {
            return None;
        }
        let daemon = self.entry(machine)?.daemon.clone();
        let machine = machine.clone();
        let revision = read.revision.clone();
        Some(cx.spawn(async move |this, cx| {
            let result = match daemon.set_hooks_file(revision, Some(text)).await {
                Ok(()) => HookResult::Done,
                Err(DaemonError::Conflict(_)) => HookResult::Failed(
                    "The file changed since this opened. Copy your text, then cancel and open \
                     Edit file… again to start from what it holds now."
                        .into(),
                ),
                Err(error) => HookResult::Failed(error.to_string().into()),
            };
            if let HookResult::Done = result {
                let _ = this.update(cx, |this, cx| this.read_again(&machine, None, cx));
            }
            result
        }))
    }

    /// Runs `run` on `machine`'s daemon for `change` to hook `key`, in place
    /// of what its last change said; then reads it all again. `None`,
    /// sending nothing, while another change is on its way
    /// ([`Self::hooks_busy`]) or the machine is gone.
    fn track_hook<F>(
        &mut self,
        machine: &MachineId,
        key: HookKey,
        change: HookChange,
        cx: &mut Context<'_, Self>,
        run: impl FnOnce(Daemon) -> F + 'static,
    ) -> Option<Task<HookResult>>
    where
        F: Future<Output = Result<(), HookEditError>> + 'static,
    {
        if self.hooks_busy(machine) {
            return None;
        }
        self.asks += 1;
        let id = self.asks;
        let entry = self.entry_mut(machine)?;
        let daemon = entry.daemon.clone();
        entry.hook_changes.retain(|it| it.key != key);
        entry.hook_changes.push(HookTracked {
            id,
            key,
            change,
            stage: Stage::Asked,
        });
        cx.notify();
        let machine = machine.clone();
        Some(cx.spawn(async move |this, cx| {
            let result = match run(daemon).await {
                Ok(()) => HookResult::Done,
                Err(error) => HookResult::Failed(error.to_string().into()),
            };
            let _ = this.update(cx, |this, cx| {
                let Some(read) = this.read_again(&machine, None, cx) else {
                    return;
                };
                let latest = this
                    .entry_mut(&machine)
                    .and_then(|entry| entry.hook_changes.iter_mut().find(|it| it.id == id));
                if let Some(latest) = latest {
                    latest.stage = Stage::Answered {
                        read,
                        said: Some(result.clone()),
                    };
                }
                cx.notify();
            });
            result
        }))
    }
}
