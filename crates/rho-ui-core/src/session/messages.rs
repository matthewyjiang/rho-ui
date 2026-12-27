//! What a session and another one said to each other, as the session's own
//! transcript has it: the messages its `sessions` calls sent and what came
//! back, in rho's cards about that session, and the messages that session
//! sent itself with the answers to them.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use rho_protocol::display::{NotificationOutcome, NotificationSubject};
use serde::Deserialize;

use super::{Entry, Origin, ToolCall, ToolStatus};
use crate::SessionId;

/// The input of a `sessions` call that says something to another session. Its
/// other actions (`list`, `wait`, `read` and so on) don't parse.
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Input {
    New {
        prompt: String,
    },
    #[serde(alias = "steer")]
    Prompt {
        session: String,
        #[serde(alias = "text")]
        prompt: String,
    },
    Answer {
        session: String,
        /// By question, what was picked or written.
        answers: Option<BTreeMap<String, Vec<String>>>,
    },
}

/// A message a call sends to another session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Sending {
    /// The session it names; none for one it starts.
    to: Option<SessionId>,
    text: String,
    /// Whether it shows as a step, as it did before older history told what
    /// it sent.
    pub(super) is_step: bool,
}

impl Sending {
    pub(super) fn read(input: &serde_json::Value) -> Option<Self> {
        let (to, text) = match Input::deserialize(input).ok()? {
            Input::New { prompt } => (None, prompt),
            Input::Prompt { session, prompt } => (Some(session), prompt),
            Input::Answer { session, answers } => {
                let picked = answers
                    .unwrap_or_default()
                    .into_values()
                    .map(|picked| picked.join(", "));
                let text = picked.collect::<Vec<_>>().join("\n\n");
                let declined = text.is_empty().then(|| "Declined to answer".to_owned());
                (Some(session), declined.unwrap_or(text))
            }
        };
        Some(Self {
            to: to.map(|to| SessionId::from(to.as_str())),
            text,
            is_step: false,
        })
    }
}

/// How a message to another session went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sent<'a> {
    /// It went to this session.
    To(&'a SessionId),
    /// It didn't arrive, or rho can't tell. A session that never started has
    /// no ID.
    Failed(Option<&'a SessionId>),
}

impl ToolCall {
    /// The session the call's message reached, one it started included.
    pub fn reached(&self) -> Option<&SessionId> {
        self.sending.as_ref()?;
        self.session().filter(|_| self.status == ToolStatus::Done)
    }

    /// How the message went that the call sent to another session, once it
    /// ended; `None` for a call that sends none, and for one that started a
    /// session, which has a card ([`Entry::Child`]).
    pub fn sent(&self) -> Option<Sent<'_>> {
        let sending = self.sending.as_ref().filter(|sending| !sending.is_step)?;
        let to = sending.to.as_ref();
        if self.status == ToolStatus::Failed {
            return Some(Sent::Failed(to));
        }
        self.reached().filter(|_| to.is_some()).map(Sent::To)
    }
}

impl Entry {
    /// The session a message went to with this entry, if one did.
    pub fn sent_to(&self) -> Option<&SessionId> {
        match self {
            Self::Tool(tool) => match tool.sent()? {
                Sent::To(session) => Some(session),
                Sent::Failed(_) => None,
            },
            _ => None,
        }
    }
}

/// Who says a part of what two sessions said to each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// This session.
    Ours,
    /// The other one.
    Theirs,
    /// Rho, of the other one where that said nothing, such as that its turn
    /// was cancelled, or why it failed.
    Rho,
}

/// A part of what two sessions said to each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Said<'a> {
    /// The index of the entry it is from.
    pub entry: usize,
    /// When it came, if known.
    pub at: Option<DateTime<Utc>>,
    /// Who says it.
    pub side: Side,
    /// In Markdown.
    pub text: &'a str,
}

/// Whether a card of a session that came to `outcome` has that session's own
/// words, rather than rho's about it.
fn speaks(outcome: NotificationOutcome) -> bool {
    use NotificationOutcome as Outcome;
    matches!(
        outcome,
        Outcome::Completed
            | Outcome::Question
            | Outcome::ActionRequested
            | Outcome::OutOfSteps
            | Outcome::CutOff
            | Outcome::Refused
            | Outcome::Reported
            | Outcome::Unreported
    )
}

/// What this session and `other` said to each other in `entries`, oldest
/// first.
pub fn said_with<'a>(entries: &'a [Entry], other: &SessionId) -> Vec<Said<'a>> {
    let is_other = |id: &SessionId| id.bare() == other.bare();
    let wrote = |entry: &Entry| {
        matches!(entry, Entry::User(message)
            if matches!(message.origin(), Some(Origin::Session { id, .. }) if is_other(id)))
    };
    let answers = answers(entries, wrote);
    let said = |(ix, entry): (usize, &'a Entry)| {
        let (at, side, text) = match entry {
            Entry::Tool(tool) => {
                tool.reached().filter(|to| is_other(to))?;
                (tool.updated, Side::Ours, &*tool.sending.as_ref()?.text)
            }
            Entry::User(message) if wrote(entry) => {
                (message.arrived(), Side::Theirs, message.text())
            }
            Entry::Agent(message) if answers.contains(&ix) => {
                (message.arrived(), Side::Ours, message.text())
            }
            Entry::Notice(notice) => {
                match notice.subject()? {
                    NotificationSubject::Session { id } if is_other(&id.clone().into()) => {}
                    _ => return None,
                }
                let text = notice.description();
                let spoke = notice.items().iter().any(|item| speaks(item.outcome));
                let side = if spoke && text.is_some() {
                    Side::Theirs
                } else {
                    Side::Rho
                };
                (
                    notice.arrived(),
                    side,
                    text.unwrap_or_else(|| notice.title()),
                )
            }
            _ => return None,
        };
        Some(Said {
            entry: ix,
            at,
            side,
            text,
        })
    };
    entries.iter().enumerate().filter_map(said).collect()
}

/// The answers, by index, of the turns that hold an entry of `asks`: rho
/// gives each to the session that asked. A steer opens no turn of the
/// daemon's, so a turn goes on until an entry that says how it ended.
fn answers(entries: &[Entry], asks: impl Fn(&Entry) -> bool) -> Vec<usize> {
    let is_text =
        |entry: &Entry| matches!(entry, Entry::Agent(message) if !message.text().trim().is_empty());
    let mut answers = Vec::new();
    let mut from = 0;
    for (ix, entry) in entries.iter().enumerate() {
        let Some(end) = entry.end() else { continue };
        let rest = &entries[ix + 1..];
        let until = ix
            + 1
            + rest
                .iter()
                .position(Entry::opens_turn)
                .unwrap_or(rest.len());
        let turn = &entries[from..until];
        if end.answered && turn.iter().any(&asks) {
            answers.extend(turn.iter().rposition(is_text).map(|at| from + at));
        }
        from = until;
    }
    answers
}
