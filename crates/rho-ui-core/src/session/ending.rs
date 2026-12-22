//! How a turn ended when it was cut short: someone stopped it, or it
//! failed. The entry that opens the turn keeps it, for the turn's header,
//! and it says how the person can go on from a failed one.

use chrono::{DateTime, Utc};

use super::{Entry, RunState, Session, TurnOpening};
use crate::Prompt;

/// Why a turn ended short of its answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CutShort {
    /// Someone stopped it.
    Stopped,
    /// It failed, was refused, or ran into a limit.
    Failed,
}

/// The end of a turn that was cut short.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cut {
    pub(crate) why: CutShort,
    /// When, as the daemon says. A turn cut short goes on past its last
    /// output, as one that waits on its provider does.
    pub(crate) at: Option<DateTime<Utc>>,
}

/// How to go on from a turn that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery<'a> {
    /// The turn ran no tools, so its prompt can go again.
    Retry(&'a Prompt),
    /// The turn may have run tools, whose effects its prompt would repeat,
    /// or no prompt of the person's began it: the agent goes on from where
    /// it was.
    Continue,
}

impl Entry {
    /// How the turn it opens was cut short, if it was and this client
    /// knows: a replay tells only of the latest turn's end.
    pub(crate) fn cut(&self) -> Option<Cut> {
        match self {
            Self::User(message) => message.cut,
            Self::Wake(wake) => wake.cut,
            _ => None,
        }
    }

    /// Notes how the turn it opens was cut short; an entry that opens none
    /// is left as it was, and `false` returned.
    fn cut_short(&mut self, cut: Cut) -> bool {
        match self {
            Self::User(message) => message.cut = Some(cut),
            Self::Wake(wake) => wake.cut = Some(cut),
            _ => return false,
        }
        true
    }
}

/// Notes `cut` on the entry that opens the last turn of `entries`, and
/// returns its index, if they have one.
fn cut_last_turn(entries: &mut [Entry], cut: Cut) -> Option<usize> {
    entries.iter_mut().rposition(|entry| entry.cut_short(cut))
}

impl Session {
    /// The turn under way was cut short, at `at`: the entry that opened it
    /// keeps so, and is returned. A turn the daemon began itself that ended
    /// before any output has none.
    pub(super) fn cut_turn(&mut self, why: CutShort, at: Option<DateTime<Utc>>) -> Option<usize> {
        if matches!(self.opening, TurnOpening::Unopened { .. }) {
            return None;
        }
        let cut = Cut { why, at };
        let opener = cut_last_turn(&mut self.entries, cut);
        if opener.is_none() {
            self.unplaced_cut = Some(cut);
        }
        opener
    }

    /// Gives `older`, a page of entries that goes before the session's, the
    /// end of the turn it opens, if that turn was cut short before its
    /// opener was loaded.
    pub(super) fn place_cut(&mut self, older: &mut [Entry]) {
        if let Some(cut) = self.unplaced_cut {
            if cut_last_turn(older, cut).is_some() {
                self.unplaced_cut = None;
            }
        }
    }

    /// How the person can go on, if the last turn failed. `None` for a
    /// prompt the daemon refused before its turn began ([`Self::fail`]),
    /// which they still have.
    #[must_use]
    pub fn recovery(&self) -> Option<Recovery<'_>> {
        if self.refused || !matches!(self.state, RunState::Failed(_)) {
            return None;
        }
        let opener = (self.entries.iter())
            .rposition(|entry| matches!(entry, Entry::User(_) | Entry::Wake(_)));
        let turn = opener.map_or(&[][..], |at| &self.entries[at..]);
        let ran_tools = turn.iter().any(|entry| matches!(entry, Entry::Tool(_)));
        Some(match turn.first() {
            // Before a steer, the turn may have run tools too.
            Some(Entry::User(message))
                if message.cut.is_some()
                    && !ran_tools
                    && !message.steer
                    && message.origin.is_none() =>
            {
                Recovery::Retry(&message.prompt)
            }
            _ => Recovery::Continue,
        })
    }
}
