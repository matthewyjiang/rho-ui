//! How a turn ended when it was cut short: someone stopped it, or it
//! failed. The entry that opens the turn keeps it, for the turn's header,
//! and it says how the person can go on from a failed one.

use chrono::{DateTime, Utc};

use super::{Entry, Opening, RunState, Session, TurnId};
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
    /// When, if this client saw it. A turn cut short goes on past its last
    /// output, as one that waits on its provider does.
    pub(crate) at: Option<DateTime<Utc>>,
}

/// How to go on from a turn that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery<'a> {
    /// This client saw the whole turn, and it ran no tools: its prompt can
    /// go again.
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

/// What the session saw of how the turn under way opened, or the next one.
/// A turn's end names no entry, so this says which turn it is the end of.
/// Unlike [`super::TurnOpening`], a result that came after the reply leaves
/// it: the turn is the same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Start {
    /// Nothing: a replay of the saved conversation marks no turn starts.
    Unseen,
    /// The last turn ended, or one began, and nothing opened it since.
    Unopened,
    /// A prompt or a wake opened it.
    Opened {
        /// The turn, if the daemon said by then.
        turn: Option<TurnId>,
        /// Whether a user message came since. That is a steer, which the
        /// daemon marks so only live.
        steered: bool,
    },
}

impl Start {
    /// `opening` arrived, in turn `running`.
    pub(super) fn open(&mut self, opening: Opening, running: Option<&TurnId>) {
        match self {
            Self::Unseen => {}
            Self::Unopened => {
                *self = Self::Opened {
                    turn: running.cloned(),
                    steered: false,
                };
            }
            Self::Opened { steered, .. } => *steered |= opening == Opening::Prompt,
        }
    }
}

/// What there is to go on from, once the last turn failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LastTurn {
    /// The conversation alone: what opened the turn isn't known, or may
    /// not be all that it was asked.
    Unknown,
    /// The turn's one opener, the latest in the conversation.
    Opener,
    /// The turn was cut short so, and its opener is in older history not
    /// loaded yet.
    Older(Cut),
    /// Nothing: its prompt went back to the person, or the conversation
    /// moved to before it.
    Nothing,
}

/// Notes `cut` on the entry that opens the last turn of `entries`, and
/// returns its index, if they have one.
fn cut_last_turn(entries: &mut [Entry], cut: Cut) -> Option<usize> {
    entries.iter_mut().rposition(|entry| entry.cut_short(cut))
}

impl Session {
    /// `turn` ended, `cut` short or not. The entry that opened it keeps how
    /// it was cut short, and is returned; a turn that ended before anything
    /// opened it has none.
    pub(super) fn close_turn(&mut self, turn: &TurnId, cut: Option<Cut>) -> Option<usize> {
        let start = std::mem::replace(&mut self.start, Start::Unopened);
        // The daemon may refuse a prompt before it says its turn ended.
        if start == Start::Unopened && self.last_turn == LastTurn::Nothing {
            return None;
        }
        self.last_turn = LastTurn::Unknown;
        let cut = cut?;
        let whole = match start {
            Start::Unopened => return None,
            Start::Opened {
                turn: opened,
                steered,
            } if opened.as_ref().is_none_or(|opened| opened == turn) => !steered,
            // The daemon saves no prompt of a turn that failed before it
            // began, or of a failed `/compact`, so an answered turn may be
            // the one before.
            _ if self.answered() => return None,
            _ => false,
        };
        let opener = cut_last_turn(&mut self.entries, cut);
        self.last_turn = match opener {
            None => LastTurn::Older(cut),
            Some(_) if whole => LastTurn::Opener,
            Some(_) => LastTurn::Unknown,
        };
        opener
    }

    /// Gives `older`, a page of entries that goes before the session's, the
    /// end of the turn it opens, if that turn was cut short before its
    /// opener was loaded.
    pub(super) fn place_cut(&mut self, older: &mut [Entry]) {
        if let LastTurn::Older(cut) = self.last_turn {
            if cut_last_turn(older, cut).is_some() {
                self.last_turn = LastTurn::Unknown;
            }
        }
    }

    /// The failed turn's prompt went back to the person, as the daemon
    /// refused it: there is nothing to go on from.
    pub fn prompt_returned(&mut self) {
        self.last_turn = LastTurn::Nothing;
    }

    /// How the person can go on, if the last turn failed. `None` for one
    /// whose prompt they have again ([`Self::prompt_returned`]).
    #[must_use]
    pub fn recovery(&self) -> Option<Recovery<'_>> {
        if !matches!(
            self.state,
            RunState::Failed(_) | RunState::Unauthenticated(_)
        ) {
            return None;
        }
        match self.last_turn {
            LastTurn::Nothing => return None,
            LastTurn::Unknown | LastTurn::Older(_) => return Some(Recovery::Continue),
            LastTurn::Opener => {}
        }
        let opener = (self.entries.iter())
            .rposition(|entry| matches!(entry, Entry::User(_) | Entry::Wake(_)));
        let turn = opener.map_or(&[][..], |at| &self.entries[at..]);
        let ran_tools = turn.iter().any(|entry| matches!(entry, Entry::Tool(_)));
        Some(match turn.first() {
            Some(Entry::User(message))
                if !ran_tools && !message.steer && message.origin.is_none() =>
            {
                Recovery::Retry(&message.prompt)
            }
            _ => Recovery::Continue,
        })
    }
}
