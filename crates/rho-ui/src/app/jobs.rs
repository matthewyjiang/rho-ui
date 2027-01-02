//! Keeping the sidebar's jobs current for one connected daemon, by what it
//! pushes.

use gpui_kit::{AsyncApp, Context, Task, WeakEntity};
use rho_ui_core::{Daemon, DaemonError, JobFeed};

use super::{RhoApp, UPGRADE_POLL};
use crate::machines::MachineId;

impl RhoApp {
    /// Follows `daemon`'s jobs for `machine`'s sidebar until the connection
    /// ends or the task is dropped.
    pub(super) fn follow_jobs(
        machine: &MachineId,
        daemon: &Daemon,
        cx: &mut Context<'_, Self>,
    ) -> Task<()> {
        let status = follow_status(machine, daemon, cx);
        let (daemon, machine) = (daemon.clone(), machine.clone());
        cx.spawn(async move |this, cx| {
            let _status = status;
            let Some(mut feed) = follow(&this, &daemon, &machine, cx).await else {
                return;
            };
            loop {
                let jobs = feed.jobs();
                let shown = this.update(cx, |this, cx| {
                    this.set_jobs(&machine, jobs, cx);
                    this.prime_attention(&machine, cx);
                });
                // The event pump reports the connection's end.
                if shown.is_err() || feed.changed().await.is_err() {
                    return;
                }
            }
        })
    }
}

/// Asks `daemon` at once and then every [`UPGRADE_POLL`] for its status, such
/// as the upgrade it waits to run.
fn follow_status(machine: &MachineId, daemon: &Daemon, cx: &mut Context<'_, RhoApp>) -> Task<()> {
    let (daemon, machine) = (daemon.clone(), machine.clone());
    cx.spawn(async move |this, cx| loop {
        if let Ok(status) = daemon.status().await {
            let set = this.update(cx, |this, cx| {
                this.told_status(&machine, status, cx);
            });
            if set.is_err() {
                return;
            }
        }
        cx.background_executor().timer(UPGRADE_POLL).await;
    })
}

/// Starts following `daemon`'s jobs, asking again every [`JobFeed::POLL`]
/// while it refuses, which the sidebar says; `None` once the connection or
/// the app is gone.
async fn follow(
    this: &WeakEntity<RhoApp>,
    daemon: &Daemon,
    machine: &MachineId,
    cx: &mut AsyncApp,
) -> Option<JobFeed> {
    loop {
        match daemon.follow_jobs().await {
            Ok(feed) => return Some(feed),
            Err(DaemonError::Closed) => return None,
            Err(error) => {
                this.update(cx, |this, cx| this.jobs_failed(machine, &error, cx))
                    .ok()?;
                cx.background_executor().timer(JobFeed::POLL).await;
            }
        }
    }
}
