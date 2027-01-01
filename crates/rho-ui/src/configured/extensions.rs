//! A write returns the complete inventory for the project it targeted.
use super::{Answer, Configured};
use crate::machines::MachineId;
use futures::channel::oneshot;
use gpui_kit::{Context, SharedString};
use rho_ui_core::{Daemon, ExtensionsSetEnabledParams, ExtensionsSetSettingParams};
use std::{collections::VecDeque, path::PathBuf};

pub(crate) enum ExtensionChange {
    Idle,
    Saving(VecDeque<ExtensionWrite>),
    Refreshing(oneshot::Sender<()>),
    Failed(Option<PathBuf>, SharedString),
}

pub(crate) enum ExtensionWrite {
    Apply(rho_ui_core::ExtensionsApplyParams, oneshot::Sender<()>),
    Approval(ExtensionsSetEnabledParams),
    Setting(ExtensionsSetSettingParams),
}

impl ExtensionChange {
    /// A concurrent read invalidated the write's inventory. Wait for its
    /// replacement before looking up the newly installed entry.
    pub(super) fn refreshed(&mut self) {
        *self = match std::mem::replace(self, Self::Idle) {
            Self::Refreshing(done) => {
                let _ = done.send(());
                Self::Idle
            }
            other => other,
        };
    }
}

impl Configured {
    pub(crate) fn extension_change(&self, machine: &MachineId) -> &ExtensionChange {
        self.entry(machine)
            .map_or(&ExtensionChange::Idle, |entry| &entry.extension_change)
    }

    pub(crate) fn change_extension(
        &mut self,
        machine: &MachineId,
        reviewed: &Daemon,
        write: ExtensionWrite,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self
            .entry_mut(machine)
            .filter(|entry| entry.daemon.is_same_connection(reviewed))
        else {
            return;
        };
        // Opening a review blurs a field. Finish its save before sending the
        // confirmation, with exactly the revision the person reviewed.
        if let ExtensionChange::Saving(next) = &mut entry.extension_change {
            next.push_back(write);
            return;
        }
        entry.extension_change = ExtensionChange::Saving(VecDeque::new());
        let machine = machine.clone();
        let daemon = entry.daemon.clone();
        let before = entry.latest();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let mut write = write;
            loop {
                let mut applied = None;
                let (workspace, result) = match write {
                    ExtensionWrite::Apply(params, done) => {
                        applied = Some(done);
                        (
                            params.request.workspace.clone(),
                            daemon.apply_extension(&params).await,
                        )
                    }
                    ExtensionWrite::Approval(params) => (
                        params.workspace.clone(),
                        daemon.set_extension_enabled(params).await,
                    ),
                    ExtensionWrite::Setting(params) => (
                        params.workspace.clone(),
                        daemon.set_extension_setting(params).await,
                    ),
                };
                let Ok(Some(next)) = this.update(cx, |this, cx| {
                    let entry = this
                        .entry_mut(&machine)
                        .filter(|entry| entry.daemon.is_same_connection(&daemon))?;
                    if let ExtensionChange::Saving(next) = &mut entry.extension_change {
                        if result.is_ok() && !next.is_empty() {
                            return next.pop_front();
                        }
                    }
                    entry.extension_change = ExtensionChange::Idle;
                    match result {
                        Ok(entries) if entry.asking.is_none() && entry.latest() == before => {
                            if let Some(read) = entry
                                .read
                                .as_mut()
                                .filter(|read| read.workspace == workspace)
                            {
                                read.extensions = Answer::Listed(entries);
                                if let Some(done) = applied {
                                    let _ = done.send(());
                                }
                                cx.notify();
                                return None;
                            }
                        }
                        Err(error) => {
                            entry.extension_change =
                                ExtensionChange::Failed(workspace, error.to_string().into());
                        }
                        Ok(_) => {
                            if let Some(done) =
                                applied.filter(|_| entry.last_asked() == Some(&workspace))
                            {
                                entry.extension_change = ExtensionChange::Refreshing(done);
                            }
                        }
                    }
                    // Recover the latest revisions after a refusal or a concurrent project read.
                    this.reread(&machine, cx);
                    None
                }) else {
                    break;
                };
                write = next;
            }
        })
        .detach();
    }
}
