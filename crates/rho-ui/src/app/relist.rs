//! Reading the saved sessions again while nothing here asks for it. A
//! daemon says what another client renamed, pinned or settled only to those
//! that follow the session, so a list left alone goes stale: it is read
//! again when the window comes to the front, and now and then while it can
//! be seen ([`relist_after`]). What a daemon does say of its list as a whole
//! has it read soon ([`RhoApp::sessions_changed`]).

use std::time::Duration;

use gpui_kit::{Context, WindowVisibility};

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

/// The least time between two reads that a daemon's word alone asks for: one
/// linked with a busy machine may send it many times a second.
pub(crate) const REREAD: Duration = Duration::from_secs(5);

/// How long after a read that listed `sessions` and `took` so long the next
/// one comes, while the window can be seen.
pub(super) fn relist_after(sessions: usize, took: Duration) -> Duration {
    let sessions = u32::try_from(sessions).unwrap_or(u32::MAX);
    RELIST
        .max(RELIST_PER_SESSION.saturating_mul(sessions))
        .max(took.saturating_mul(RELIST_PER_READ))
}

impl RhoApp {
    /// The window can be seen now, or can't, as while it is minimized or
    /// its page's tab is in the background: until it can, time alone has no
    /// list read. A change of the daemon's work still does
    /// ([`Self::refresh_sessions`]): a session it just began says Done, and
    /// notifies, only once listed.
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

    /// `machine`'s daemon says its saved sessions changed: reads them again,
    /// [`REREAD`] after they were last asked for. Until then every further
    /// word waits for that read, or for one that begins sooner.
    pub(crate) fn sessions_changed(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let now = cx.background_executor().now();
        let Some(connection) = self.connection_mut(machine) else {
            return;
        };
        if connection.reread.is_some() {
            return;
        }
        let since = connection.sessions_asked.map(|asked| now - asked);
        let left = since.map_or(Duration::ZERO, |since| REREAD.saturating_sub(since));
        if left.is_zero() {
            self.refresh_sessions(machine, cx);
            return;
        }
        let id = machine.clone();
        connection.reread = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(left).await;
            let _ = this.update(cx, |this, cx| this.refresh_sessions(&id, cx));
        }));
    }

    /// The sidebar may show other than `machine`'s last list says: the next
    /// one is shown even if it says the same.
    pub(super) fn list_outdated(&mut self, machine: &MachineId) {
        if let Some(connection) = self.connection_mut(machine) {
            connection.listed = None;
        }
    }

    /// Whether a read of some machine's sessions is under way, or may come
    /// with the first listing of its jobs, for UI tests.
    #[cfg(test)]
    pub(crate) fn reads_sessions(&self) -> bool {
        self.connections.iter().any(|connection| {
            connection.sessions_read != SessionsRead::Idle || connection.jobs.is_none()
        })
    }

    /// Whether a daemon's word that its sessions changed waits for a read,
    /// for UI tests.
    #[cfg(test)]
    pub(crate) fn rereads_sessions(&self) -> bool {
        (self.connections.iter()).any(|connection| connection.reread.is_some())
    }
}
