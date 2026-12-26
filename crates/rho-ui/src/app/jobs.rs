//! Keeping the sidebar's jobs current for one connected daemon, by its
//! [`JobFeed`], and asking for the upgrade it waits to run when they change
//! and now and then besides ([`UPGRADE_POLL`]). The two run side by side, so
//! a daemon slow to say what upgrade waits holds no job back.

use std::pin::pin;

use futures::{channel::mpsc, future, StreamExt as _};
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
        let (daemon, machine) = (daemon.clone(), machine.clone());
        cx.spawn(async move |this, cx| {
            let (tell, changes) = mpsc::unbounded();
            let mut upgrade_cx = cx.clone();
            let jobs = show_jobs(&this, &daemon, &machine, tell, cx);
            let upgrades = show_upgrades(&this, &daemon, &machine, changes, &mut upgrade_cx);
            // Either ends once the connection or the app is gone.
            future::select(pin!(jobs), pin!(upgrades)).await;
        })
    }
}

/// Shows `daemon`'s jobs as they change, and tells `tell` when they
/// did, the first time whether they could be read or not.
async fn show_jobs(
    this: &WeakEntity<RhoApp>,
    daemon: &Daemon,
    machine: &MachineId,
    tell: mpsc::UnboundedSender<()>,
    cx: &mut AsyncApp,
) {
    let Some(mut feed) = follow(this, daemon, machine, cx).await else {
        return;
    };
    let mut is_first = true;
    // The event pump reports the connection's end.
    while feed.next().await.is_ok() {
        let shown = this.update(cx, |this, cx| {
            let is_changed = feed.jobs().is_some_and(|jobs| {
                let is_changed = this.set_jobs(machine, &jobs, cx);
                this.prime_attention(machine, cx);
                is_changed
            });
            // One refused listing is no reason to stop asking, but the
            // sidebar says why its activity is stale.
            if let Some(error) = feed.failure() {
                this.jobs_failed(machine, error, cx);
            }
            is_changed
        });
        let Ok(is_changed) = shown else {
            return;
        };
        if is_changed || is_first {
            is_first = false;
            if tell.unbounded_send(()).is_err() {
                return;
            }
        }
    }
}

/// Shows the upgrade `daemon` waits to run: what it waits on is the jobs, so
/// it is asked for after each of `changes`, and every [`UPGRADE_POLL`]
/// besides.
async fn show_upgrades(
    this: &WeakEntity<RhoApp>,
    daemon: &Daemon,
    machine: &MachineId,
    mut changes: mpsc::UnboundedReceiver<()>,
    cx: &mut AsyncApp,
) {
    loop {
        let timer = cx.background_executor().timer(UPGRADE_POLL);
        future::select(changes.next(), timer).await;
        // One answer does for every change before it is asked for.
        while changes.try_recv().is_ok() {}
        if let Ok(status) = daemon.status().await {
            let set = this.update(cx, |this, cx| {
                this.set_upgrade(machine, status.upgrade, cx);
            });
            if set.is_err() {
                return;
            }
        }
    }
}

/// Starts following `daemon`'s jobs, asking again every [`JobFeed::POLL`]
/// while it refuses; `None` once the connection or the app is gone.
async fn follow(
    this: &WeakEntity<RhoApp>,
    daemon: &Daemon,
    machine: &MachineId,
    cx: &mut AsyncApp,
) -> Option<JobFeed> {
    loop {
        let executor = cx.background_executor().clone();
        let timer = move |wait| executor.timer(wait);
        match daemon.follow_jobs(timer).await {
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
