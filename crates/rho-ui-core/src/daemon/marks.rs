//! Session marks: how the user has organised their saved sessions (done,
//! snoozed, pinned or kept), which the daemon keeps with each session, so
//! every client of the daemon, on any machine, shows the same.
//! [`Daemon::list_sessions`] reads each session's mark,
//! [`Daemon::mark_session`] sets one, and a change made elsewhere reaches
//! the clients attached to the session as [`crate::SessionUpdate::mark_changed`].

use rho_protocol::{
    methods, DaemonFeature, ErrorCode, NewSessionMark, Place, SessionMarkParams, SessionPlaceParams,
};

use super::{Daemon, DaemonError, DaemonInfo, RowPlace, SessionId, SessionSummary};

/// A saved session's mark, as its daemon keeps it. Every time is Unix
/// seconds on the daemon's clock, that of
/// [`super::SessionSummary::updated_at`], and the daemon stamps each `at`
/// itself, so the two compare whatever this machine's clock says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionMark {
    /// The user is finished with the session; a later save makes it
    /// active again. The daemon also marks a session done when the last
    /// of the pull requests linked to it merges.
    Done {
        /// When it was marked.
        at: u64,
    },
    /// Hidden for a while.
    Snoozed {
        /// When it wakes, or woke.
        until: u64,
    },
    /// Kept on top.
    Pinned {
        /// When it was pinned.
        at: u64,
    },
    /// Put back on the active list, as by restoring a done session or
    /// unpinning one.
    Kept {
        /// When it was put back.
        at: u64,
    },
}

impl SessionMark {
    /// The mark the daemon sent, or `None` for a kind this client does not
    /// know, which it can't show.
    pub(crate) fn from_wire(mark: &rho_protocol::SessionMark) -> Option<Self> {
        match *mark {
            rho_protocol::SessionMark::Done { at } => Some(Self::Done { at }),
            rho_protocol::SessionMark::Snoozed { until } => Some(Self::Snoozed { until }),
            rho_protocol::SessionMark::Pinned { at } => Some(Self::Pinned { at }),
            rho_protocol::SessionMark::Kept { at } => Some(Self::Kept { at }),
            _ => None,
        }
    }

    /// The mark a daemon saves for `new` at `at`, in Unix seconds, or
    /// `None` for a kind this client does not know: what a client shows
    /// from when it asks until its daemon answers with its own stamp.
    #[must_use]
    pub fn stamped(new: &NewSessionMark, at: u64) -> Option<Self> {
        Self::from_wire(&Self::stamp(new, at)?)
    }

    /// [`Self::stamped`], as the daemon sends it.
    pub(crate) fn stamp(new: &NewSessionMark, at: u64) -> Option<rho_protocol::SessionMark> {
        match *new {
            NewSessionMark::Done => Some(rho_protocol::SessionMark::Done { at }),
            NewSessionMark::Snoozed { until } => Some(rho_protocol::SessionMark::Snoozed { until }),
            NewSessionMark::Pinned => Some(rho_protocol::SessionMark::Pinned { at }),
            NewSessionMark::Kept => Some(rho_protocol::SessionMark::Kept { at }),
            _ => None,
        }
    }
}

/// Which rows a daemon keeps in the order the user gives them. Each keeps
/// what the ones before it do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum KeepsOrder {
    /// None: it takes a place and drops it without a word.
    Never,
    /// Pinned sessions, until their next mark, and bots.
    Pinned,
    /// Every session, whatever its mark, and it says when each was made.
    Always,
}

impl DaemonInfo {
    /// Which rows it keeps in the user's order.
    pub fn keeps_order(&self) -> KeepsOrder {
        if self.features.contains(&DaemonFeature::SessionPlace) {
            KeepsOrder::Always
        } else if self.features.contains(&DaemonFeature::CustomOrder) {
            KeepsOrder::Pinned
        } else {
            KeepsOrder::Never
        }
    }
}

impl SessionSummary {
    /// How the user marked the session, as its daemon keeps it; `None`
    /// while it has no mark, and from a daemon that keeps none.
    pub fn mark(&self) -> Option<SessionMark> {
        self.mark
    }

    /// Where the user put the session among the others, as its daemon keeps
    /// it; `None` while they never moved it, and from a daemon that keeps no
    /// order ([`DaemonInfo::keeps_order`]).
    pub fn place(&self) -> Option<&RowPlace> {
        self.place.as_ref()
    }

    /// When the session was made, in Unix seconds; `None` from a daemon that
    /// doesn't keep every session's place ([`KeepsOrder::Always`]).
    pub fn created(&self) -> Option<u64> {
        self.created
    }
}

impl Daemon {
    /// Saves `mark` as session `id`'s mark, in place of any it had; the
    /// daemon stamps its time. Clients attached to the session hear of it
    /// ([`crate::SessionUpdate::mark_changed`]); others read it in their
    /// next [`Self::list_sessions`]. To put a done session back on the
    /// active list, mark it [`NewSessionMark::Kept`]: the daemon may mark
    /// a session with no mark done itself when its pull request merges.
    ///
    /// # Errors
    ///
    /// Fails if the daemon is from before marks, doesn't know the session,
    /// or the connection is gone.
    pub async fn mark_session(
        &self,
        id: &SessionId,
        mark: NewSessionMark,
    ) -> Result<(), DaemonError> {
        self.send_mark(SessionMarkParams::new(id.to_wire(), Some(mark)))
            .await
    }

    /// Pins session `id` at `place` among the pinned ones, or moves it there
    /// if it is pinned, on a daemon that keeps an order
    /// ([`DaemonInfo::keeps_order`]).
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses the place, as one that is too long, or
    /// doesn't know the session, or the connection is gone.
    pub async fn pin_session_at(&self, id: &SessionId, place: Place) -> Result<(), DaemonError> {
        self.send_mark(SessionMarkParams::pinned_at(id.to_wire(), place))
            .await
    }

    /// Puts session `id` at `place` among the others, whatever its mark, on a
    /// daemon that keeps that ([`KeepsOrder::Always`]).
    ///
    /// # Errors
    ///
    /// As [`Self::pin_session_at`].
    pub async fn place_session(&self, id: &SessionId, place: Place) -> Result<(), DaemonError> {
        let params = SessionPlaceParams::new(id.to_wire(), place);
        (self.client)
            .request::<methods::SessionPlace>(&params)
            .await?;
        Ok(())
    }

    async fn send_mark(&self, params: SessionMarkParams) -> Result<(), DaemonError> {
        match self
            .client
            .request::<methods::SessionMarkMethod>(&params)
            .await
        {
            Ok(_) => Ok(()),
            Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => Err(
                DaemonError::Refused("its machine's Rho is from before session marks".to_owned()),
            ),
            Err(error) => Err(error.into()),
        }
    }
}
