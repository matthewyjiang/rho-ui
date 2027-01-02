//! The moves of a session between the shelves, as rho-ui's sidebar offers
//! them: which a row offers ([`moves`]) and the marks each makes
//! ([`marks`]), which its daemon keeps, so every client shows the same.

use rho_ui_core::{
    session_list::{shelf::Shelf, Family, Row, SessionList},
    Kind, NewSessionMark, SessionKey,
};

// rho-ui-core: which moves a row offers, and the marks they make, are
// rho-ui's (`sidebar.rs`: `ShelfAction::for_row`, `ShelfAction::mark`,
// `MenuRow::new`, `Pin::mark`), restated here until rho-ui-core has them.

/// A move of a session, as rho-ui's sidebar offers them, which its daemon
/// keeps as the session's mark, so every client shows the same. A move of
/// a session that started others moves its family with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SessionMove {
    /// Keeps it on top of the active list.
    Pin,
    /// Takes it off the top, keeping it active for a while.
    Unpin,
    /// Hides it on the Snoozed shelf for a while.
    Snooze {
        /// For how long.
        snooze: Snooze,
    },
    /// Puts it on the Settled shelf until something happens in it.
    Settle,
    /// Brings it back to the active list.
    Restore,
}

/// How long a session can be snoozed for: rho-ui's `SNOOZES`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Snooze {
    /// 1 hour.
    Hour,
    /// 4 hours.
    FourHours,
    /// 1 day.
    Day,
}

impl Snooze {
    fn seconds(self) -> u64 {
        match self {
            Snooze::Hour => 3600,
            Snooze::FourHours => 4 * 3600,
            Snooze::Day => 24 * 3600,
        }
    }
}

/// The moves `row` offers; see [`super::ListRow::moves`]. A session another
/// started moves with it, but in an active family it settles on its own,
/// leaving the fold for its settled line, and Restore brings it back.
pub(super) fn moves(row: &Row) -> Vec<SessionMove> {
    use SessionMove::{Pin, Restore, Settle, Unpin};
    let pin = match (row.family, &row.pinned) {
        (Family::Top(_), Some(_)) => Some(Unpin),
        (Family::Top(_), None) => (row.saved && row.kind != Kind::Lead).then_some(Pin),
        (Family::Started { .. } | Family::Hidden, _) => None,
    };
    let snooze = |snooze| SessionMove::Snooze { snooze };
    let on_active = [
        snooze(Snooze::Hour),
        snooze(Snooze::FourHours),
        snooze(Snooze::Day),
        Settle,
    ];
    let shelved: &[SessionMove] = if row.pinned.is_some() || row.busy() || !row.saved {
        &[]
    } else {
        match row.family {
            Family::Top(_) => match row.shelf {
                Shelf::Active => &on_active,
                Shelf::Snoozed => &[Restore, Settle],
                Shelf::Settled => &[Restore],
            },
            Family::Started { .. } if row.away() => &[Restore],
            Family::Started { rest } if row.shelf == Shelf::Active && rest != Shelf::Settled => {
                &[Settle]
            }
            Family::Started { .. } | Family::Hidden => &[],
        }
    };
    pin.into_iter().chain(shelved.iter().copied()).collect()
}

/// The marks that make `step` of session `key` at `now`, in Unix seconds.
/// A move of a family marks each of it that its daemon saved; a pin of a
/// snoozed family brings back those snoozed with it.
pub(super) fn marks(
    list: &SessionList,
    key: &SessionKey,
    step: SessionMove,
    now: u64,
) -> Vec<(SessionKey, NewSessionMark)> {
    let family = |mark: NewSessionMark| -> Vec<_> {
        (list.family(key).into_iter())
            .map(|id| (id, mark.clone()))
            .collect()
    };
    match step {
        SessionMove::Pin => std::iter::once((key.clone(), NewSessionMark::Pinned))
            .chain((list.pinned_with(key).into_iter()).map(|id| (id, NewSessionMark::Kept)))
            .collect(),
        SessionMove::Unpin => vec![(key.clone(), NewSessionMark::Kept)],
        SessionMove::Snooze { snooze } => family(NewSessionMark::Snoozed {
            until: now.saturating_add(snooze.seconds()),
        }),
        SessionMove::Settle => family(NewSessionMark::Done),
        // Kept rather than cleared, so the daemon doesn't settle it
        // again for a pull request that merged before.
        SessionMove::Restore => family(NewSessionMark::Kept),
    }
}
