//! The artifacts of the PR on screen: the reports attached to it on its
//! forge. They are a request of their own, sent once the PR's detail came, so
//! that they hold up nothing else of it.

use gpui_kit::Context;
use rho_ui_core::{PullRequestArtifact, PullRequestId};

use super::PullRequests;
use crate::machines::MachineId;

impl PullRequests {
    /// The artifacts of PR `id` as `machine`'s daemon last read them: none
    /// while it can't.
    pub(crate) fn artifacts(
        &self,
        machine: &MachineId,
        id: &PullRequestId,
    ) -> &[PullRequestArtifact] {
        let entry = self.machines.get(machine);
        entry
            .and_then(|entry| entry.artifacts.get(id))
            .map_or(&[], Vec::as_slice)
    }

    /// Reads the artifacts of PR `id`, in place of a read under way. One that
    /// fails leaves what was read before.
    pub(super) fn read_artifacts(
        &mut self,
        machine: &MachineId,
        id: PullRequestId,
        cx: &Context<'_, Self>,
    ) {
        let Some(entry) = self.machines.get(machine) else {
            return;
        };
        let Some(host) = entry.daemon.host().cloned() else {
            return;
        };
        let (machine, asked) = (machine.clone(), entry.asked());
        self.artifacts = cx.spawn(async move |this, cx| {
            let Ok(artifacts) = host.pull_request_artifacts(id.clone()).await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let Some(entry) = this.current(&machine, asked) else {
                    return;
                };
                if entry.artifacts.get(&id) != Some(&artifacts) {
                    entry.artifacts.insert(id, artifacts);
                    cx.notify();
                }
            });
        });
    }
}
