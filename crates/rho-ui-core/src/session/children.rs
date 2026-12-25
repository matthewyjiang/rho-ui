//! The children a session's calls start: a subagent an `agent` call runs,
//! and a session a `sessions` call starts, as rho's
//! [`rho_protocol::SessionRef::call`] says (rho 3.10). Each shows as a card
//! after its call ([`Entry::Child`]). A subagent's result, which rho
//! delivers later as a card, joins its child's card instead of showing
//! apart. A call that names a session there before it links to it, and
//! starts nothing.

use chrono::{DateTime, Utc};
use rho_protocol::display::{NotificationOutcome, NotificationSubject};

use super::{Entry, Notice, NoticeTone, Session, TurnOpening};
use crate::{RunEnd, SessionId};

/// What a call links to, as rho names it once the call finished.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallLink {
    /// The subagent an `agent` call runs: its run, and its own session,
    /// when the daemon knew it.
    Subagent {
        /// The run, as the session's background work names it.
        run: String,
        /// Its own session; none from a daemon before 3.10 for a run on
        /// Claude Code or Antigravity.
        session: Option<SessionId>,
    },
    /// The session a `sessions` call started.
    Started(SessionId),
    /// The session a `sessions` call named, there before it; or one a
    /// daemon before 3.10 named, which doesn't say how.
    Named(SessionId),
}

impl CallLink {
    /// The session it names, if any.
    pub fn session(&self) -> Option<&SessionId> {
        match self {
            Self::Subagent { session, .. } => session.as_ref(),
            Self::Started(session) | Self::Named(session) => Some(session),
        }
    }

    /// Whether the call started a child, which gets a card.
    fn starts_child(&self) -> bool {
        matches!(self, Self::Subagent { .. } | Self::Started(_))
    }

    /// Whether `other` names the same child: the same run, or the same
    /// session.
    fn same_child(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Subagent { run: a, .. }, Self::Subagent { run: b, .. }) => a == b,
            (Self::Started(a), Self::Started(b)) => a == b,
            _ => false,
        }
    }
}

/// A child a call started, as its card in the parent's transcript shows
/// it. What the child is doing now comes from the job list; this holds
/// what the transcript knows: the call, the link, and a subagent's result
/// once it returned.
#[derive(Clone, Debug, PartialEq)]
pub struct ChildCall {
    link: CallLink,
    label: String,
    result: Option<ChildResult>,
}

impl ChildCall {
    /// What titles it while nothing else does: what rho says a subagent's
    /// call showed its run as, else the call that started it, in one line
    /// ([`super::ToolCall::label`]).
    pub fn label(&self) -> &str {
        &self.label
    }

    /// What the call links to.
    pub fn link(&self) -> &CallLink {
        &self.link
    }

    /// What a subagent returned, once its result came.
    pub fn result(&self) -> Option<&ChildResult> {
        self.result.as_ref()
    }
}

/// A turn the daemon began itself ([`Entry::Wake`]), and the subagent
/// runs whose results opened it, which their cards show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wake {
    pub(super) returned: Vec<String>,
    /// When the turn began, as the daemon says: when the result it
    /// delivered came, or with none, its first model output. A replay of
    /// saved turns marks no turn starts, so live reads the same.
    pub(super) began: Option<DateTime<Utc>>,
    /// How it ended, if it did and this client knows.
    pub(super) end: Option<super::ending::TurnEnd>,
}

impl Wake {
    /// How many subagents' results opened the turn; none for a turn that
    /// something else began, such as background work's end.
    pub fn returned(&self) -> usize {
        self.returned.len()
    }

    /// The cards, among `entries`, of the subagents whose results opened
    /// the turn, in the order the results came.
    pub fn children<'a>(&'a self, entries: &'a [Entry]) -> impl Iterator<Item = &'a ChildCall> {
        self.returned.iter().filter_map(|run| {
            entries.iter().rev().find_map(|entry| match entry {
                Entry::Child(child) if matches!(&child.link, CallLink::Subagent { run: ran, .. } if ran == run) => Some(child),
                _ => None,
            })
        })
    }
}

/// What a subagent returned, from the card that delivered it.
#[derive(Clone, Debug, PartialEq)]
pub struct ChildResult {
    /// What it returned, in Markdown, if anything.
    pub text: Option<String>,
    /// How the card read: a failed run's reads as an error.
    pub tone: NoticeTone,
    /// How the run ended, as its card's outcome says.
    pub end: RunEnd,
}

impl Session {
    /// Places a card for the child a call started, `label` in one line, at
    /// the end, which is after the call, and after any call that finished
    /// beside it, as a surface is; unless one shows that child already:
    /// every later update of the call comes here again.
    pub(super) fn place_child(&mut self, link: CallLink, label: String) {
        if !link.starts_child() {
            return;
        }
        let placed = self
            .entries
            .iter()
            .any(|entry| matches!(entry, Entry::Child(child) if child.link.same_child(&link)));
        if !placed {
            self.entries.push(Entry::Child(ChildCall {
                link,
                label,
                result: None,
            }));
        }
    }

    /// Joins `card`, the result of a subagent's run that ended, to the card
    /// of that subagent, which then shows it: the card stays in the
    /// transcript, as it opens the turn that reads it, but draws nothing of
    /// its own. News of a run still under way, such as its asking its
    /// parent to act, stays a card of its own. `body` is what the run
    /// returned, as the typed card has it, else the card's whole text is.
    /// Returns the child's entry, if `card` joined it.
    pub(super) fn absorb_result(
        &mut self,
        card: &mut Notice,
        body: Option<String>,
    ) -> Option<usize> {
        let Some(NotificationSubject::Subagent { run, .. }) = card.subject() else {
            return None;
        };
        let run = run.clone();
        // Each item ends the run, and the worst end is how it ended.
        let ends: Option<Vec<RunEnd>> = card
            .items()
            .iter()
            .map(|item| run_end(item.outcome))
            .collect();
        let end = ends?.into_iter().max_by_key(|end| match end {
            RunEnd::Done => 0,
            RunEnd::Stopped => 1,
            RunEnd::Failed => 2,
        })?;
        // Its card shows only the gist, so only a child whose session opens
        // with the rest takes it.
        let child = self
            .entries
            .iter_mut()
            .enumerate()
            .rev()
            .find_map(|(ix, entry)| match entry {
                Entry::Child(ChildCall {
                    link:
                        CallLink::Subagent {
                            run: ran,
                            session: Some(_),
                        },
                    result,
                    ..
                }) if *ran == run => Some((ix, result)),
                _ => None,
            });
        let (ix, result) = child?;
        *result = Some(ChildResult {
            text: body.or_else(|| card.description().map(str::to_owned)),
            tone: card.tone(),
            end,
        });
        card.absorbed = true;
        self.credit_return(run);
        Some(ix)
    }

    /// Names subagent `run`, whose result just came, in the turn it
    /// opens: the wake of the unopened turn, or the wake its card follows,
    /// whose turn has only compacted, as rho does before it delivers. A
    /// result that comes mid-turn opens nothing.
    fn credit_return(&mut self, run: String) {
        let wake = match &mut self.opening {
            TurnOpening::Unopened { returned, .. } => Some(returned),
            TurnOpening::Compacting => {
                self.entries.iter_mut().rev().find_map(|entry| match entry {
                    Entry::Wake(wake) => Some(&mut wake.returned),
                    _ => None,
                })
            }
            TurnOpening::Opened => None,
        };
        if let Some(returned) = wake.filter(|returned| !returned.contains(&run)) {
            returned.push(run);
        }
    }
}

/// How a run ended, if `outcome` is how one ends, as the job list says
/// it ([`crate::JobActivity::Ended`]); an outcome a newer rho sends isn't
/// taken for one. rho doesn't say which outcomes end a run, so this list is
/// rho-ui's own.
fn run_end(outcome: NotificationOutcome) -> Option<RunEnd> {
    use NotificationOutcome as Outcome;
    match outcome {
        Outcome::Completed | Outcome::Exited => Some(RunEnd::Done),
        Outcome::Stopped | Outcome::Cancelled => Some(RunEnd::Stopped),
        Outcome::Failed
        | Outcome::FailedToStart
        | Outcome::TimedOut
        | Outcome::Interrupted
        | Outcome::CutOff
        | Outcome::Refused
        | Outcome::OutOfSteps => Some(RunEnd::Failed),
        _ => None,
    }
}
