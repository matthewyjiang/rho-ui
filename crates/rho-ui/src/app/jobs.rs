//! Keeping the sidebar's jobs current for one connected daemon: by what a
//! daemon that can pushes, else by asking every [`JOB_POLL`]
//! ([`rho_ui_core::JobFeed`]), and asking now and then for the upgrade it
//! waits to run ([`UPGRADE_POLL`]).

use std::pin::pin;

use futures::future::{self, Either};
use gpui_kit::{AsyncApp, Context, Task, WeakEntity};
use rho_ui_core::{Daemon, DaemonError, JobFeed};
use web_time::Instant;

use super::{RhoApp, JOB_POLL, UPGRADE_POLL};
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
            let Some(mut feed) = follow(&this, &daemon, &machine, cx).await else {
                return;
            };
            let mut asked_upgrade: Option<Instant> = None;
            loop {
                let read = feed.refresh().await;
                let changed = match read {
                    Ok(()) => {
                        let jobs = feed.jobs();
                        let set = this.update(cx, |this, cx| {
                            let changed = this.set_jobs(&machine, &jobs, cx);
                            this.prime_attention(&machine, cx);
                            changed
                        });
                        match set {
                            Ok(changed) => changed,
                            Err(_) => return,
                        }
                    }
                    // The event pump reports the connection's end.
                    Err(DaemonError::Closed) => return,
                    // One refused listing is no reason to stop asking, but
                    // the sidebar says why its activity is stale.
                    Err(ref error) => {
                        let shown =
                            this.update(cx, |this, cx| this.jobs_failed(&machine, error, cx));
                        if shown.is_err() {
                            return;
                        }
                        false
                    }
                };
                // What an upgrade waits on is the jobs, so it is asked
                // after when they change, and now and then besides.
                // On the executor's clock, which tests move.
                let now = cx.background_executor().now();
                let due = asked_upgrade.is_none_or(|at| now - at >= UPGRADE_POLL);
                if changed || due {
                    asked_upgrade = Some(now);
                    if let Ok(status) = daemon.status().await {
                        let set = this.update(cx, |this, cx| {
                            this.set_upgrade(&machine, status.upgrade, cx);
                        });
                        if set.is_err() {
                            return;
                        }
                    }
                }
                // A daemon that pushes its changes is asked again only for
                // the upgrade, and for what a refused read missed.
                let wait = match asked_upgrade {
                    Some(at) if feed.is_pushed() && read.is_ok() => {
                        UPGRADE_POLL.saturating_sub(now.saturating_duration_since(at))
                    }
                    _ => JOB_POLL,
                };
                let timer = cx.background_executor().timer(wait);
                let woke = match future::select(pin!(feed.changed()), timer).await {
                    Either::Left((changed, _)) => Some(changed),
                    Either::Right(_) => None,
                };
                match woke {
                    // The event pump reports the connection's end.
                    Some(Err(_)) => return,
                    Some(Ok(())) => {}
                    None => feed.elapsed(),
                }
            }
        })
    }
}

/// Starts following `daemon`'s jobs, asking again every [`JOB_POLL`]
/// while it refuses; `None` once the connection or the app is gone.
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
                cx.background_executor().timer(JOB_POLL).await;
            }
        }
    }
}
