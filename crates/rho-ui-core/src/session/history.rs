//! A session's older history, for one that opened with only its newest
//! saved entries ([`crate::Daemon::attach`] sends a window): what came
//! before them, a page at a time, newest page first.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use rho_protocol::methods::{HistoryEvent, SessionHistoryResponse};
use rho_protocol::{EntryId, SessionEvent, ToolCallUpdate};

use crate::SessionId;

use super::{
    unix_millis, Entry, Opening, Origin, Seq, Session, SessionUpdate, Sync, ToolCall, Wake,
};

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
const PASSED_PAGE_BYTES: u64 = 128 * PAGE_BYTES;

impl Earlier {
    /// The entry before what an attach replayed.
    pub(crate) fn new(through: EntryId) -> Self {
        Self {
            through,
            page_bytes: PAGE_BYTES,
        }
    }

    /// The same page with room for twice as much, `doublings` times over, up
    /// to 8 MiB: for one the user waits to get past rather than reads. The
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
            .map(SessionUpdate::of_page)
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

impl SessionUpdate {
    /// One event of a page of history.
    fn of_page(sent: HistoryEvent) -> Self {
        Self {
            // Saved entries have no place in a stream.
            seq: Seq(0),
            event: sent.event,
            at: sent.at.and_then(unix_millis),
            notification: sent.notification,
            // A page's stamps count the pages before it: no cursor for
            // what follows the session's newest entries.
            after_entry: None,
            about: sent.about,
            origin: sent.origin.map(Origin::from_wire),
        }
    }
}

/// An update of a call, and when it came.
type TimedUpdate = (ToolCallUpdate, Option<DateTime<Utc>>);

/// The calls that opened in one page of history, or before the window, and
/// went on in a later one. An update of a call says only what it changes, so
/// neither part shows the call whole.
#[derive(Clone, Debug, Default)]
pub(super) struct SplitCalls {
    /// The updates, with when they came, of each call whose opening isn't
    /// loaded: it alone names the call.
    pub(super) unopened: HashMap<String, Vec<TimedUpdate>>,
    /// Each joined call as its older page left it, for a resume that sends
    /// only the rest of it again.
    pub(super) opened: HashMap<String, Box<ToolCall>>,
    /// The entries a page changed: see [`Session::take_joined`].
    joined: Vec<usize>,
}

impl Session {
    /// The newest saved entry the session doesn't show yet, as it opened
    /// with only the ones after it: [`crate::Daemon::history`] pages back
    /// from it. `None` once it shows the whole conversation.
    pub fn earlier(&self) -> Option<&Earlier> {
        self.earlier.as_ref()
    }

    /// How many times the daemon replayed the conversation from a start of
    /// its own, rather than from where the session left off: what came before
    /// the entries shown may be another conversation since.
    pub fn replays(&self) -> u64 {
        self.replays
    }

    /// Whether the attachment is still catching up: its response or part of
    /// its replay has yet to arrive. State changes until then are history,
    /// not something happening now.
    pub fn is_replaying(&self) -> bool {
        !matches!(self.sync, Sync::Live)
    }

    /// The entries of `events`, a page of history reduced on its own.
    pub(crate) fn of_page(id: SessionId, events: Vec<HistoryEvent>) -> Vec<Entry> {
        let mut page = Session::new(id);
        page.sync = Sync::Older;
        for sent in events {
            page.apply_event(SessionUpdate::of_page(sent));
        }
        page.entries
    }

    /// Puts `page` before the entries the session shows, and returns how
    /// many entries it put there; every entry after them moves along by
    /// as many. `None` for a page asked through an entry the session no
    /// longer stops at, as after a reset, or that came while it reattaches:
    /// the session is as it was, and a view asks again once caught up.
    ///
    /// A surface the page shows is placed ([`Self::take_placed_surfaces`])
    /// unless a later entry shows it already, whose state is newer. A call
    /// the page opened and the session shows the rest of stays the one entry
    /// it has, now whole ([`Self::take_joined`]).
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
        self.place_older_end(&mut older);
        self.join_calls(&mut older);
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

    /// The entries the last page changed, which showed the rest of a call it
    /// opened: a view draws them again.
    pub fn take_joined(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.split.joined)
    }

    /// Keeps `update`, which doesn't name its call, if the call's opening isn't
    /// loaded, for the page that has it.
    pub(super) fn keep_unopened(
        &mut self,
        update: &ToolCallUpdate,
        arrived: Option<DateTime<Utc>>,
    ) {
        // With nothing older left, there is no opening to come.
        if self.earlier.is_none() && !matches!(self.sync, Sync::Older) {
            return;
        }
        let id = update.id.as_str();
        let named = |entry: &Entry| matches!(entry, Entry::Tool(tool) if tool.id == id && !tool.title.is_empty());
        if self.entries.iter().rev().any(named) {
            return;
        }
        let updates = self.split.unopened.entry(id.to_owned()).or_default();
        updates.push((update.clone(), arrived));
    }

    /// Joins each call `older`, the page before the entries shown, has a part
    /// of to the entry that shows the rest, and takes it out of the page. The
    /// entry stays where it is, as the user may be reading it.
    fn join_calls(&mut self, older: &mut Session) {
        let calls = |entries: &[Entry]| -> HashMap<String, usize> {
            let calls = entries.iter().enumerate().filter_map(|(ix, entry)| {
                let Entry::Tool(tool) = entry else {
                    return None;
                };
                Some((tool.id.clone(), ix))
            });
            calls.collect()
        };
        let shown = calls(&self.entries);
        let mut split = calls(&older.entries);
        split.retain(|call, _| shown.contains_key(call));
        let paged = older.entries.len();
        for (call, &at) in &split {
            if let Entry::Tool(opened) = &older.entries[at] {
                self.split.opened.insert(call.clone(), opened.clone());
            }
            let Some(updates) = self.split.unopened.remove(call) else {
                continue;
            };
            for (update, arrived) in updates {
                older.update_tool(update, arrived);
            }
            let ix = shown[call];
            std::mem::swap(&mut self.entries[ix], &mut older.entries[at]);
            self.split.joined.push(ix);
            // Its row stays the step's it was, under the reader.
            if let Entry::Tool(tool) = &mut self.entries[ix] {
                if let Some(sending) = &mut tool.sending {
                    sending.is_step = true;
                }
            }
        }
        // The cards and surfaces the updates placed again are shown already.
        older.entries.truncate(paged);
        let surfaces: HashSet<&str> = (self.entries.iter())
            .filter_map(|entry| match entry {
                Entry::Surface(shown) => Some(shown.call.as_str()),
                _ => None,
            })
            .collect();
        older.entries.retain(|entry| match entry {
            Entry::Tool(tool) => !split.contains_key(&tool.id),
            Entry::Surface(shown) => !surfaces.contains(shown.call.as_str()),
            _ => true,
        });
        self.split.unopened.extend(older.split.unopened.drain());
    }

    /// The wake that opens the turn `shown`, the entries after these, start
    /// in, if they start with model output before any prompt or wake, after
    /// results that came once the agent answered: at the end of these, or
    /// first in `shown`, whose results then come after the wake.
    fn wake_before(&mut self, shown: &[Entry]) -> Option<Wake> {
        for entry in shown {
            match entry {
                Entry::Notice(notice)
                    if notice.card && (self.answered() || self.is_between_told_turns()) =>
                {
                    self.unopen(notice.arrived);
                }
                Entry::Compaction(_) | Entry::Handoff(_) if self.compacts_between_turns() => {}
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
        for joined in &mut self.split.joined {
            *joined += added;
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
