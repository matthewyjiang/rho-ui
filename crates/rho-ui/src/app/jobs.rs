//! Keeping the sidebar's jobs current for one connected daemon: by what a
//! daemon that can pushes, else by asking every [`JobFeed::POLL`], and
//! asking now and then for the upgrade it waits to run ([`UPGRADE_POLL`]).

use std::{pin::pin, time::Duration};

use futures::future::{self, Either};
use gpui_kit::{AsyncApp, Context, Task, WeakEntity};
use rho_ui_core::{Daemon, DaemonError, FeedWait, JobFeed};
use web_time::Instant;

use super::{RhoApp, UPGRADE_POLL};
use crate::machines::MachineId;

/// How long after the jobs changed, and with them the background work, the
/// saved sessions and the daemon's status were read, the next change waits
/// for others: they show together, with one read of each. One a person may
/// wait on doesn't ([`JobFeed::gather`]).
pub(crate) const GATHER: Duration = Duration::from_secs(2);

/// Whether a person may wait on a change of a daemon's work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WorkChange {
    /// One may ([`JobFeed::calls`]).
    Calls,
    Other,
}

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
            let mut read_at = cx.background_executor().now();
            let mut change = WorkChange::Other;
            loop {
                let (reads, began) = (feed.is_due(), cx.background_executor().now());
                if feed.calls() {
                    change = WorkChange::Calls;
                }
                let read = feed.refresh().await;
                let changed = match read {
                    Ok(()) => {
                        let jobs = feed.jobs();
                        let set = this.update(cx, |this, cx| {
                            let changed = this.set_jobs(&machine, &jobs, change, cx);
                            this.prime_attention(&machine, cx);
                            changed
                        });
                        change = WorkChange::Other;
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
                if reads || changed {
                    read_at = began;
                }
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
                // the upgrade and the work it doesn't push.
                let timer = |wait| cx.background_executor().timer(wait);
                let woke = match feed.next_wait(&read) {
                    FeedWait::Timer(wait) => {
                        timer(wait).await;
                        None
                    }
                    FeedWait::Changed(work) => {
                        let upgrade = asked_upgrade.map_or(Duration::ZERO, |at| {
                            UPGRADE_POLL.saturating_sub(now.saturating_duration_since(at))
                        });
                        let wait = work.map_or(upgrade, |work| work.min(upgrade));
                        match future::select(pin!(feed.changed()), timer(wait)).await {
                            Either::Left((changed, _)) => Some(changed),
                            Either::Right(_) => None,
                        }
                    }
                };
                match woke {
                    // The event pump reports the connection's end.
                    Some(Err(_)) => return,
                    Some(Ok(())) => {
                        let since = cx.background_executor().now() - read_at;
                        let left = GATHER.saturating_sub(since);
                        if feed.gather(timer(left)).await.is_err() {
                            return;
                        }
                    }
                    None => feed.elapsed(),
                }
            }
        })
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
