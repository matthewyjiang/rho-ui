//! Reading the saved sessions again while nothing here asks for it. A
//! daemon says that another client renamed, marked or deleted a session, and
//! the list is read again soon ([`RhoApp::sessions_changed`]). One before rho
//! 3.38 says so only to those that follow the session, so a list left alone
//! goes stale: it is read again too when the window comes to the front, and
//! now and then while it can be seen ([`relist_after`]).

use std::{collections::HashSet, time::Duration};

use gpui_kit::{App, Context, WindowVisibility};
use rho_ui_core::SessionKey;

use super::{RhoApp, SessionsRead};
use crate::machines::MachineId;

/// The least time between two reads of a list that nothing asked for.
pub(crate) const RELIST: Duration = Duration::from_secs(60);

/// How much of that time each listed session takes, over a thousand of
/// them. A session is 76 bytes of the daemon's compressed answer, measured
/// with 1,500, so a page on a phone's data plan stays under 5 MB an hour
/// however long the list.
const RELIST_PER_SESSION: Duration = Duration::from_millis(60);

/// How many times as long as a read took the next one waits: over a slow
/// link, or from a busy daemon, reading takes at most a hundredth of the
/// time.
const RELIST_PER_READ: u32 = 100;

/// The least time between two reads that no person asks for: a busy daemon
/// may say many times a second that its sessions changed.
pub(crate) const REREAD: Duration = Duration::from_secs(5);

/// How long a daemon rests after a read that `took` so long, before what it
/// says itself has the list read again.
pub(super) fn rest_after(took: Duration) -> Duration {
    REREAD.max(took)
}

/// How long after a read that listed `sessions` and `took` so long the next
/// one comes, while the window can be seen.
pub(super) fn relist_after(sessions: usize, took: Duration) -> Duration {
    let sessions = u32::try_from(sessions).unwrap_or(u32::MAX);
    RELIST
        .max(RELIST_PER_SESSION.saturating_mul(sessions))
        .max(took.saturating_mul(RELIST_PER_READ))
}

/// What a machine's list lacks that the next may have. Two lists in a row
/// that lack the same say that the next would too, as of a fork left waiting
/// for an approval, which no list ever has: only the timed read, or the end
/// of its turn, has them read again.
#[derive(Debug, Default)]
pub(super) struct Missing {
    /// See [`rho_ui_core::SessionList::missing`].
    sessions: HashSet<SessionKey>,
    /// The daemon refused to list.
    refused: bool,
}

impl Missing {
    /// Whether it has all of `other`.
    pub(super) fn has(&self, other: &Self) -> bool {
        other.sessions.is_subset(&self.sessions) && (self.refused || !other.refused)
    }

    /// The turns of `ended` ended, so the next list may have them.
    pub(super) fn forget(&mut self, ended: &[SessionKey]) {
        for id in ended {
            self.sessions.remove(id);
        }
    }
}

impl RhoApp {
    /// The window can be seen now, or can't, as while it is minimized or
    /// its page's tab is in the background: until it can, time alone has no
    /// list read. A session that begins or ends its turn while the list lacks
    /// it still does: it says Done, and notifies, only once listed.
    pub(crate) fn set_visibility(
        &mut self,
        visibility: WindowVisibility,
        cx: &mut Context<'_, Self>,
    ) {
        self.visibility = visibility;
        if visibility.is_visible() {
            self.relist(cx);
        }
    }

    /// The window came to the front: reads each connected machine's
    /// sessions again, unless a read is under way or a change made here is
    /// being saved, which a read follows.
    pub(super) fn relist(&mut self, cx: &mut Context<'_, Self>) {
        let idle: Vec<MachineId> = self
            .connections
            .iter()
            .filter(|connection| {
                connection.sessions_read == SessionsRead::Idle && connection.saving == 0
            })
            .map(|connection| connection.machine.clone())
            .collect();
        for machine in idle {
            self.read_sessions(&machine, cx);
        }
    }

    /// What `machine`'s last list of its saved sessions lacks.
    pub(super) fn missing(&self, machine: &MachineId, cx: &App) -> Missing {
        Missing {
            sessions: self.sidebar.read(cx).list().missing(machine),
            refused: self.machines.read(cx).sessions_refused(machine),
        }
    }

    /// The turn of session `id`, which no list has, ended, as its view saw
    /// before the jobs said so: the next list may have it, and the one after
    /// drops its row if neither does.
    pub(super) fn unlisted_ended(&mut self, id: &SessionKey, cx: &mut Context<'_, Self>) {
        let Some(connection) = self.connection_mut(&id.machine) else {
            return;
        };
        connection.missed.forget(std::slice::from_ref(id));
        if connection.sessions_read == SessionsRead::Idle {
            self.refresh_sessions(&id.machine, cx);
        }
    }

    /// `machine`'s saved sessions changed, as its daemon says or its jobs
    /// show: reads them again, once the last read has [rested](rest_after).
    /// Until then every further word waits for that read, or for one that
    /// begins sooner.
    pub(crate) fn sessions_changed(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let now = cx.background_executor().now();
        let Some(connection) = self.connection_mut(machine) else {
            return;
        };
        if connection.sessions_read == SessionsRead::Reading {
            connection.sessions_read = SessionsRead::Stale;
        }
        if connection.reread.is_some() || connection.sessions_read != SessionsRead::Idle {
            return;
        }
        let Some(until) = connection.rests_until.filter(|until| *until > now) else {
            self.refresh_sessions(machine, cx);
            return;
        };
        let id = machine.clone();
        connection.reread = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(until - now).await;
            let _ = this.update(cx, |this, cx| this.refresh_sessions(&id, cx));
        }));
    }

    /// Whether a read of some machine's sessions is under way, or may come
    /// with the first listing of its jobs, for UI tests.
    #[cfg(test)]
    pub(crate) fn reads_sessions(&self) -> bool {
        self.connections.iter().any(|connection| {
            connection.sessions_read != SessionsRead::Idle || connection.jobs.is_none()
        })
    }

    /// Whether the first listing of some machine's jobs is in, for UI tests.
    #[cfg(test)]
    pub(crate) fn jobs_heard(&self) -> bool {
        (self.connections.iter()).any(|connection| connection.jobs.is_some())
    }

    /// Whether a daemon's word that its sessions changed waits for a read,
    /// for UI tests.
    #[cfg(test)]
    pub(crate) fn rereads_sessions(&self) -> bool {
        (self.connections.iter()).any(|connection| {
            connection.reread.is_some()
                || matches!(
                    connection.sessions_read,
                    SessionsRead::Stale | SessionsRead::Outdated
                )
        })
    }
}
