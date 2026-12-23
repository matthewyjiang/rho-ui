//! A session's older history, for one that opened with only its newest
//! saved entries ([`crate::Daemon::attach`] sends a window): what came
//! before them, a page at a time, newest page first.

use rho_protocol::methods::SessionHistoryResponse;
use rho_protocol::{EntryId, SessionEvent};

use super::{unix_millis, Entry, Opening, Origin, Seq, Session, SessionUpdate, Sync, Wake};

/// The newest saved entry a session doesn't show, as it opened with only
/// the ones after it: the next page of its history ends with it.
///
/// Two are the same if their entries are, whatever the page may hold.
#[derive(Clone, Debug)]
pub struct Earlier {
    pub(crate) through: EntryId,
    /// How many bytes of events that page may hold.
    pub(crate) page_bytes: u64,
}

impl PartialEq for Earlier {
    fn eq(&self, other: &Self) -> bool {
        self.through == other.through
    }
}

impl Eq for Earlier {}

/// How many bytes of events a page of older history holds. The same as
/// an attach's window ([`crate::daemon::REPLAY_WINDOW_BYTES`]), which the rig
/// measured to arrive in about 5 s on plane wifi.
const PAGE_BYTES: u64 = crate::daemon::REPLAY_WINDOW_BYTES;

/// The most a page holds. A page without a prompt is the middle of a turn,
/// which shows folded, so a scroll goes past it at once: each next one holds
/// twice as much, up to this, so that a turn of 640 KiB takes 4 round trips
/// rather than 10.
const LONG_TURN_PAGE_BYTES: u64 = 4 * PAGE_BYTES;

/// The most a page holds that is only passed on the way to a message
/// ([`Earlier::enlarged`]). Round trips are most of such a wait.
const PASSED_PAGE_BYTES: u64 = 16 * PAGE_BYTES;

impl Earlier {
    /// The entry before what an attach replayed.
    pub(crate) fn new(through: EntryId) -> Self {
        Self {
            through,
            page_bytes: PAGE_BYTES,
        }
    }

    /// The same page with room for twice as much, `doublings` times over, up
    /// to 1 MiB: for one the user waits to get past rather than reads. The
    /// page after it is of the usual size again.
    #[must_use]
    pub fn enlarged(&self, doublings: u32) -> Self {
        let times = 1_u64.checked_shl(doublings).unwrap_or(u64::MAX);
        Self {
            through: self.through.clone(),
            page_bytes: self.page_bytes.saturating_mul(times).min(PASSED_PAGE_BYTES),
        }
    }
}

/// A page of a session's older history ([`crate::Daemon::history`]), for
/// [`Session::prepend_history`].
#[derive(Clone, Debug)]
pub struct HistoryPage {
    /// What the page was asked through.
    through: Earlier,
    /// Its events, oldest first.
    events: Vec<SessionUpdate>,
    /// The entry before the page, absent once it reaches the session's
    /// beginning.
    earlier: Option<Earlier>,
}

impl HistoryPage {
    /// The page the daemon answered a request `through` with.
    pub(crate) fn from_wire(through: Earlier, page: SessionHistoryResponse) -> Self {
        let prompted = page
            .events
            .iter()
            .any(|sent| matches!(sent.event, SessionEvent::UserMessage { .. }));
        let page_bytes = if prompted {
            PAGE_BYTES
        } else {
            (through.page_bytes * 2).min(LONG_TURN_PAGE_BYTES)
        };
        let events = page
            .events
            .into_iter()
            .map(|sent| SessionUpdate {
                // Saved entries have no place in a stream.
                seq: Seq(0),
                event: sent.event,
                at: sent.at.and_then(unix_millis),
                notification: sent.notification,
                // A page's stamps count the pages before it: no cursor
                // for what follows the session's newest entries.
                after_entry: None,
                origin: sent.origin.map(Origin::from_wire),
            })
            .collect();
        Self {
            through,
            events,
            earlier: page.earlier.map(|through| Earlier {
                through,
                page_bytes,
            }),
        }
    }
}

impl Session {
    /// The newest saved entry the session doesn't show yet, as it opened
    /// with only the ones after it: [`crate::Daemon::history`] pages back
    /// from it. `None` once it shows the whole conversation.
    pub fn earlier(&self) -> Option<&Earlier> {
        self.earlier.as_ref()
    }

    /// Puts `page` before the entries the session shows, and returns how
    /// many entries it put there; every entry after them moves along by
    /// as many. `None` for a page asked through an entry the session no
    /// longer stops at, as after a reset, or that came while it reattaches:
    /// the session is as it was, and a view asks again once caught up.
    ///
    /// A surface the page shows is placed ([`Self::take_placed_surfaces`])
    /// unless a later entry shows it already, whose state is newer.
    pub fn prepend_history(&mut self, page: HistoryPage) -> Option<usize> {
        let live = matches!(self.sync, Sync::Live);
        if !live || self.earlier.as_ref() != Some(&page.through) {
            return None;
        }
        self.earlier = page.earlier;
        let mut older = Session::new(self.id.clone());
        older.workspace.clone_from(&self.workspace);
        older.sync = Sync::Older;
        // What was fetched fills the page's calls too.
        older.fetched = std::mem::take(&mut self.fetched);
        for update in page.events {
            older.apply_event(update);
        }
        // The page and the entries shown may split a turn rho began itself
        // between the results it delivered and its model output: its wake
        // goes where they meet, so its work isn't the turn's before.
        if let Some(wake) = older.wake_before(&self.entries) {
            older.entries.push(Entry::Wake(wake));
        }
        self.place_cut(&mut older.entries);
        self.fetched = std::mem::take(&mut older.fetched);
        let added = older.entries.len();
        let shown = &self.entries;
        older.placed_surfaces.retain(|placed| {
            !shown.iter().any(
                |entry| matches!(entry, Entry::Surface(later) if later.surface == placed.shown.surface),
            )
        });
        older.placed_surfaces.append(&mut self.placed_surfaces);
        self.placed_surfaces = older.placed_surfaces;
        older.entries.append(&mut self.entries);
        self.entries = older.entries;
        self.shift_entries(added);
        Some(added)
    }

    /// The wake that opens the turn `shown`, the entries after these, start
    /// in, if they start with model output before any prompt or wake, after
    /// results that came once the agent answered: at the end of these, or
    /// first in `shown`, whose results then come after the wake.
    fn wake_before(&mut self, shown: &[Entry]) -> Option<Wake> {
        for entry in shown {
            match entry {
                Entry::Notice(notice) if notice.card && self.answered() => {
                    self.unopen(notice.arrived);
                }
                // A handoff ran between turns, so opens none.
                Entry::Notice(_) | Entry::Handoff(_) => {}
                Entry::Agent(_) | Entry::Thought(_) | Entry::Tool(_) | Entry::Compaction(_) => {
                    return self.open(Opening::Wake, None);
                }
                Entry::User(_) | Entry::Wake(_) | Entry::Surface(_) | Entry::Child(_) => {
                    return None;
                }
            }
        }
        None
    }

    /// Moves each index into the entries after entry `ix` back by one, for
    /// that entry gone, and marks the entries changed from there.
    pub(super) fn unshift_entries(&mut self, ix: usize) {
        let mut saved = self.saved.as_mut().map(|saved| &mut saved.mark);
        if let Some(mark) = saved.as_mut().filter(|mark| mark.entries > ix) {
            mark.entries -= 1;
        }
        let indices = [
            self.turn.attempt.as_mut(),
            saved.and_then(|mark| mark.turn.attempt.as_mut()),
        ];
        for at in indices.into_iter().flatten().filter(|at| **at > ix) {
            *at -= 1;
        }
        self.mark_removed(ix);
    }

    /// Moves each index into the entries along by `added`, for entries put
    /// before them.
    fn shift_entries(&mut self, added: usize) {
        let mut saved = self.saved.as_mut().map(|saved| &mut saved.mark);
        if let Some(mark) = &mut saved {
            mark.entries += added;
        }
        let indices = [
            self.removed.as_mut(),
            self.turn.attempt.as_mut(),
            saved.and_then(|mark| mark.turn.attempt.as_mut()),
        ];
        for at in indices.into_iter().flatten() {
            *at += added;
        }
    }
}
