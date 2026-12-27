//! What a session and another one said to each other, as the session's own
//! transcript has it: the messages its `sessions` calls sent, and what came
//! back of them, in rho's cards about that session and in the messages that
//! session sent itself.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use rho_protocol::display::{NotificationOutcome, NotificationSubject};
use serde::Deserialize;

use super::{Entry, Notice, Origin, ToolCall, ToolStatus};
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
        prompt: String,
    },
    Answer {
        session: String,
        /// By question, what was picked or written.
        #[serde(default)]
        answers: BTreeMap<String, Vec<String>>,
    },
}

/// A message a call sends to another session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Sending {
    /// The session it names; none for one it starts.
    to: Option<SessionId>,
    text: String,
}

impl Sending {
    pub(super) fn read(input: &serde_json::Value) -> Option<Self> {
        let (to, text) = match Input::deserialize(input).ok()? {
            Input::New { prompt } => (None, prompt),
            Input::Prompt { session, prompt } => (Some(session), prompt),
            Input::Answer { session, answers } => {
                let picked = answers.into_values().map(|picked| picked.join(", "));
                let text = picked.collect::<Vec<_>>().join("\n\n");
                let declined = text.is_empty().then(|| "Declined to answer".to_owned());
                (Some(session), declined.unwrap_or(text))
            }
        };
        Some(Self {
            to: to.map(|to| SessionId::from(to.as_str())),
            text,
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
    /// How the message went that the call sent to another session, once it
    /// ended; `None` for a call that sends none.
    pub fn sent(&self) -> Option<Sent<'_>> {
        let sending = self.sending.as_ref()?;
        match self.status {
            ToolStatus::Done => self.session().map(Sent::To),
            ToolStatus::Failed => Some(Sent::Failed(sending.to.as_ref())),
            ToolStatus::Pending | ToolStatus::Running | ToolStatus::Cancelled => None,
        }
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

/// One side's part of what two sessions said to each other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Said<'a> {
    /// This session's message, in Markdown.
    Ours(&'a str),
    /// The other session's, in Markdown.
    Theirs(&'a str),
    /// What rho says of the other session where that said nothing, such as
    /// that its turn was cancelled, or that it failed and why.
    News(&'a Notice),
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
/// first: each part with its entry's index and when it came.
pub fn said_with<'a>(
    entries: &'a [Entry],
    other: &SessionId,
) -> Vec<(usize, Option<DateTime<Utc>>, Said<'a>)> {
    let said = |entry: &'a Entry| match entry {
        Entry::Tool(tool) if entry.sent_to() == Some(other) => {
            let sending = tool.sending.as_ref()?;
            Some((tool.updated, Said::Ours(&sending.text)))
        }
        Entry::User(message) => match message.origin()? {
            Origin::Session { id, .. } if id == other => {
                Some((message.arrived(), Said::Theirs(message.text())))
            }
            _ => None,
        },
        Entry::Notice(notice) => match notice.subject()? {
            NotificationSubject::Session { id } if id.as_str() == other.as_str() => {
                let spoke = notice.items().iter().any(|item| speaks(item.outcome));
                let said = match notice.description().filter(|_| spoke) {
                    Some(text) => Said::Theirs(text),
                    None => Said::News(notice),
                };
                Some((notice.arrived(), said))
            }
            _ => None,
        },
        _ => None,
    };
    (entries.iter().enumerate())
        .filter_map(|(ix, entry)| said(entry).map(|(at, said)| (ix, at, said)))
        .collect()
}
