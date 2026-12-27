//! How a turn ended: whether it was cut short, and when. The entry that
//! opens the turn keeps it, for the turn's line, and it says how the person
//! can go on from a failed one.

use std::time::Duration;

use chrono::{DateTime, Utc};
use rho_protocol::{AnswerStop, PastEnd, SessionEvent, TurnError, TurnOutcome};

use super::{Entry, Opening, RunState, Session, Sync, TurnId, TurnOpening};
use crate::Prompt;

/// Why a turn ended short of its answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CutShort {
    /// Someone stopped it, or the daemon stopped under it.
    Stopped,
    /// The model refused, or a content filter stopped it.
    Refused,
    /// The provider cut its answer off at the output token limit.
    TokenLimit,
    /// It used its model steps before the model answered.
    StepLimit,
    /// It reached its prompt's time limit.
    TimedOut,
    /// It failed.
    Failed {
        /// What went wrong, for a person, if the daemon says: of any length,
        /// maybe in several lines.
        reason: Option<String>,
    },
}

impl CutShort {
    /// Why a turn that ended with `outcome` was cut short, if it was.
    pub(super) fn from_outcome(outcome: &TurnOutcome) -> Option<Self> {
        match outcome {
            TurnOutcome::Answered { stop, .. } => match stop {
                AnswerStop::Refusal => Some(Self::Refused),
                AnswerStop::MaxTokens => Some(Self::TokenLimit),
                _ => None,
            },
            TurnOutcome::MaxSteps { .. } => Some(Self::StepLimit),
            TurnOutcome::Cancelled => Some(Self::Stopped),
            TurnOutcome::TimedOut { .. } => Some(Self::TimedOut),
            TurnOutcome::Failed { error } => Some(Self::Failed {
                reason: Some(error.message.clone()),
            }),
            _ => None,
        }
    }

    /// The same of a saved turn that ended as `end`, with `error`.
    fn from_past(end: PastEnd, error: Option<TurnError>) -> Option<Self> {
        match end {
            PastEnd::Refused => Some(Self::Refused),
            PastEnd::TokenLimit => Some(Self::TokenLimit),
            PastEnd::StepLimit => Some(Self::StepLimit),
            PastEnd::Stopped => Some(Self::Stopped),
            PastEnd::TimedOut => Some(Self::TimedOut),
            PastEnd::Failed => Some(Self::Failed {
                reason: error.map(|error| error.message),
            }),
            _ => None,
        }
    }
}

/// The end of a turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TurnEnd {
    /// Why it was cut short, if it was.
    pub(crate) cut: Option<CutShort>,
    /// Whether the model answered, if only with nothing; not a host command.
    pub(crate) answered: bool,
    /// When, if this client saw it or the daemon says how long it ran. A
    /// turn may go on past its last output, as one that waits on its
    /// provider does.
    pub(crate) at: Option<DateTime<Utc>>,
}

/// The end of a turn whose opener is still to be found: a saved one's, as a
/// replay or a page of history tells it, or one whose opener isn't loaded.
#[derive(Clone, Debug)]
pub(super) struct ToldEnd {
    cut: Option<CutShort>,
    answered: bool,
    when: When,
}

/// When a turn ended.
#[derive(Clone, Copy, Debug)]
enum When {
    /// This client saw it end.
    Seen(DateTime<Utc>),
    /// The daemon says how long it ran, and when its last row was saved.
    Ran {
        took: Duration,
        saved: Option<DateTime<Utc>>,
    },
    Unknown,
}

impl ToldEnd {
    /// The end `event` tells, of a turn whose last row was `saved` then;
    /// `None` for an event that tells none.
    fn from_wire(event: SessionEvent, saved: Option<DateTime<Utc>>) -> Option<Self> {
        let SessionEvent::PastTurnEnd {
            end,
            duration_ms,
            error,
        } = event
        else {
            return None;
        };
        Some(Self {
            answered: end == PastEnd::Answered,
            cut: CutShort::from_past(end, error),
            when: duration_ms.map_or(When::Unknown, |took| When::Ran {
                took: Duration::from_millis(took),
                saved,
            }),
        })
    }

    /// Notes the end on the entry that opens the last turn of `entries`, and
    /// returns its index, if they have one that has no end yet.
    ///
    /// The turn may have several openers, its prompt and its steers, and the
    /// first says when it began. An older rho told no end of a turn before
    /// it, whose prompt then looks like one of them, but began too early to
    /// have run until the last row.
    fn place(self, entries: &mut [Entry]) -> Option<usize> {
        let opener = last_opener(entries).filter(|&at| entries[at].end().is_none())?;
        let at = match self.when {
            When::Seen(at) => Some(at),
            // The times are to the second.
            When::Ran { took, saved } => (entries[..=opener].iter().rev())
                .take_while(|entry| entry.end().is_none())
                .filter_map(|entry| Some(entry.began()? + took))
                .filter(|&at| saved.is_none_or(|saved| at + Duration::from_secs(1) >= saved))
                .min(),
            When::Unknown => None,
        };
        let end = TurnEnd {
            cut: self.cut,
            answered: self.answered,
            at,
        };
        entries[opener].note_end(end);
        Some(opener)
    }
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
    /// How the turn it opens ended, if it did and this client knows.
    pub(crate) fn end(&self) -> Option<&TurnEnd> {
        match self {
            Self::User(message) => message.end.as_ref(),
            Self::Wake(wake) => wake.end.as_ref(),
            _ => None,
        }
    }

    pub(super) fn opens_turn(&self) -> bool {
        matches!(self, Self::User(_) | Self::Wake(_))
    }

    /// Notes how the turn it opens ended; an entry that opens none is left
    /// as it was.
    fn note_end(&mut self, end: TurnEnd) {
        match self {
            Self::User(message) => message.end = Some(end),
            Self::Wake(wake) => wake.end = Some(end),
            _ => {}
        }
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
    /// A replay told how the turn before it ended, and tells so of each
    /// saved turn.
    Told {
        /// Whether a prompt or a wake came since.
        opened: bool,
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
            Self::Told { opened } => *opened = true,
        }
    }

    /// Whether a replay tells the ends of the saved turns shown.
    pub(super) fn is_told(&self) -> bool {
        matches!(self, Self::Told { .. })
    }

    /// Whether what came so far is of saved turns, which a replay marks no
    /// starts of.
    pub(super) fn is_saved(&self) -> bool {
        matches!(self, Self::Unseen | Self::Told { .. })
    }

    /// The replay is over, and the session in `state`: whatever comes next
    /// opens a turn of its own, but for the turn under way.
    pub(super) fn caught_up(&mut self, state: &RunState) {
        let busy = state.is_busy();
        match self {
            // Of the turn under way, which has no end yet.
            Self::Told { opened: true } if busy => {
                *self = Self::Opened {
                    turn: None,
                    steered: true,
                };
            }
            Self::Unseen | Self::Opened { .. } if busy => {}
            _ => *self = Self::Unopened,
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
    /// Nothing: its prompt went back to the person, or the conversation
    /// moved to before it.
    Nothing,
}

/// The index of the entry that opens the last turn of `entries`.
fn last_opener(entries: &[Entry]) -> Option<usize> {
    entries.iter().rposition(Entry::opens_turn)
}

impl Session {
    /// `turn` ended as `end` says. The entry that opened it keeps that, and is
    /// returned if the turn was cut short; a turn that ended before anything
    /// opened it has none.
    pub(super) fn close_turn(&mut self, turn: &TurnId, end: TurnEnd) -> Option<usize> {
        if self.start.is_told() {
            // A saved turn's end is told with it: this one is for clients
            // that don't know so, or of a turn that saved nothing.
            self.last_turn = LastTurn::Unknown;
            return None;
        }
        let start = std::mem::replace(&mut self.start, Start::Unopened);
        // The daemon may refuse a prompt before it says its turn ended.
        if start == Start::Unopened && self.last_turn == LastTurn::Nothing {
            return None;
        }
        self.last_turn = LastTurn::Unknown;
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
        let cut = end.cut.is_some();
        let Some(opener) = last_opener(&self.entries) else {
            self.older_end = Some(ToldEnd {
                cut: end.cut,
                answered: end.answered,
                when: end.at.map_or(When::Unknown, When::Seen),
            });
            return None;
        };
        self.entries[opener].note_end(end);
        if whole && cut {
            self.last_turn = LastTurn::Opener;
        }
        cut.then_some(opener)
    }

    /// The saved turn shown last ended as `event` tells, its last row `saved`
    /// then, and whatever comes next opens a turn of its own. Returns the
    /// entry that opened it.
    pub(super) fn close_told(
        &mut self,
        event: SessionEvent,
        saved: Option<DateTime<Utc>>,
    ) -> Option<usize> {
        let mut end = ToldEnd::from_wire(event, saved)?;
        if self.starts_midway() {
            end.when = When::Unknown;
        }
        self.ended_opening();
        let start = std::mem::replace(&mut self.start, Start::Told { opened: false });
        if matches!(start, Start::Unopened | Start::Told { opened: false }) {
            return None;
        }
        if last_opener(&self.entries).is_none() {
            self.older_end = Some(end);
            return None;
        }
        end.place(&mut self.entries)
    }

    /// Whether the entries may start in the turn they end with, so that an
    /// opener among them may be a steer, which doesn't say when it began.
    fn starts_midway(&self) -> bool {
        self.start == Start::Unseen
            && (self.earlier.is_some() || matches!(self.sync, Sync::Older))
            && last_opener(&self.entries).is_some_and(|_| !self.entries[0].opens_turn())
    }

    /// Whether a replay told how the turn before ended and nothing opened one
    /// since: a result that comes now is the next one's.
    pub(super) fn is_between_told_turns(&self) -> bool {
        self.start == Start::Told { opened: false }
    }

    /// Notes a compaction or a handoff. Rho made one that comes right after a
    /// saved turn's told end, with no result between, outside any turn it
    /// began itself: neither opens one, nor does the reply that says again
    /// what it did, which a replay has until the next save. Returns whether
    /// it is such a one.
    pub(super) fn compacts_between_turns(&mut self) -> bool {
        let quiet = matches!(&self.opening, TurnOpening::Unopened { returned, since: None }
            if returned.is_empty());
        let between = quiet && self.is_between_told_turns();
        if between {
            self.opening = TurnOpening::Opened;
        }
        between
    }

    /// Gives the last turn of `older`, a page of what came before the
    /// session's entries, the end that came before its opener was loaded.
    /// The page may in turn end a turn that opens before it.
    pub(super) fn place_older_end(&mut self, older: &mut Session) {
        let closed = older.is_between_told_turns();
        if let Some(mut end) = self.older_end.take() {
            if self.earlier.is_some() && older.starts_midway() {
                end.when = When::Unknown;
            }
            if !closed && last_opener(&older.entries).is_none() {
                self.older_end = Some(end);
            } else if !closed {
                end.place(&mut older.entries);
            }
        }
        if older.older_end.is_some() {
            self.older_end = older.older_end.take();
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
            LastTurn::Unknown => return Some(Recovery::Continue),
            LastTurn::Opener => {}
        }
        let turn = last_opener(&self.entries).map_or(&[][..], |at| &self.entries[at..]);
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
