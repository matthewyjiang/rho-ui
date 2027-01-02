//! What a session and another one said to each other, as the session's own
//! transcript has it: the messages its `sessions` calls sent and what came
//! back, in rho's cards about that session, and the messages that session
//! sent itself with the answers to them.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use rho_protocol::display::{NotificationOutcome, NotificationSubject};
use serde::Deserialize;

use super::{Entry, Notice, Origin, ToolCall, ToolStatus};
use crate::{daemon::Location, SessionId};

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
                let answers = answers.unwrap_or_default();
                let picked: Vec<_> = answers.values().map(|picked| picked.join(", ")).collect();
                let declined = picked.is_empty().then(|| "Declined to answer".to_owned());
                (
                    Some(session),
                    declined.unwrap_or_else(|| picked.join("\n\n")),
                )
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
    /// The existing session the message names, even before delivery or after
    /// cancellation. Calls kept as steps in older history have no message row.
    pub fn intended_recipient(&self) -> Option<&SessionId> {
        let sending = self.sending.as_ref().filter(|sending| !sending.is_step)?;
        sending.to.as_ref()
    }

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
    /// Whether it is the message at `at`.
    pub fn is_at(&self, at: &Location) -> bool {
        match (self, at) {
            (Self::User(message), Location::Message(id)) => message.id() == id,
            (Self::Agent(message) | Self::Thought(message), Location::Message(id)) => {
                message.id() == id
            }
            (Self::Tool(call), Location::ToolCall(id)) => call.id() == id,
            _ => false,
        }
    }

    /// What it told this session, or this one sent with it, in Markdown.
    pub fn said(&self) -> Option<&str> {
        match self {
            Self::Tool(tool) => match tool.post() {
                Some(post) => Some(&post.text),
                None => Some(&tool.sending.as_ref()?.text),
            },
            Self::User(message) => Some(message.text()),
            Self::Notice(notice) => Some(notice.description().unwrap_or_else(|| notice.title())),
            _ => None,
        }
    }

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
pub fn speaks(outcome: NotificationOutcome) -> bool {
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
                let is_about = |subject: &NotificationSubject| {
                    matches!(subject,
                    NotificationSubject::Session { id } if is_other(&id.clone().into()))
                };
                let mut items = (notice.items().iter()).filter(|item| is_about(&item.subject));
                let own = items.clone().any(|item| speaks(item.outcome));
                if items.next().is_none() && !notice.subject().is_some_and(is_about) {
                    return None;
                }
                let (side, text) = match notice.description() {
                    Some(text) if own => (Side::Theirs, text),
                    text => (Side::Rho, text.unwrap_or_else(|| notice.title())),
                };
                (notice.arrived(), side, text)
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

/// Whether `subject` is one thing, which other cards may be about too.
fn is_known(subject: &NotificationSubject) -> bool {
    use NotificationSubject as Subject;
    matches!(
        subject,
        Subject::PullRequest { .. }
            | Subject::Session { .. }
            | Subject::Subagent { .. }
            | Subject::Workflow { .. }
            | Subject::Process { .. }
            | Subject::Trigger { .. }
    )
}

/// What `entry` tells of, one for each item of a card.
fn subjects(entry: &Entry) -> impl Iterator<Item = &NotificationSubject> {
    let notice = match entry {
        Entry::Notice(notice) => Some(notice),
        _ => None,
    };
    let items = notice.into_iter().flat_map(Notice::items);
    items.map(|item| &item.subject)
}

/// What came of what entry `at` tells of, by item `item` of a card, or as a
/// message no session it can name wrote, oldest first: each time Rho told of
/// it, and what this session last wrote in the turn that read it.
pub fn said_about(entries: &[Entry], at: usize, item: usize) -> Vec<Said<'_>> {
    let about = entries.get(at).and_then(|entry| subjects(entry).nth(item));
    let about = about.filter(|about| is_known(about));
    let mut said = BTreeMap::new();
    for (ix, entry) in entries.iter().enumerate() {
        if ix != at && (about.is_none() || !subjects(entry).any(|told| Some(told) == about)) {
            continue;
        }
        let at = match entry {
            Entry::Notice(notice) => notice.arrived(),
            Entry::User(message) => message.arrived(),
            _ => continue,
        };
        let theirs = Said {
            entry: ix,
            at,
            side: Side::Theirs,
            text: entry.said().unwrap_or_default(),
        };
        said.insert(ix, theirs);
        // The turn it began, or came in.
        let before = |entry: &Entry| {
            matches!(
                entry,
                Entry::Notice(_) | Entry::Compaction(_) | Entry::Handoff(_)
            )
        };
        let mut read = ix + 1;
        read += entries[read..]
            .iter()
            .take_while(|entry| before(entry))
            .count();
        if entries.get(read).is_some_and(Entry::opens_turn) {
            read += 1;
        } else {
            read = ix + 1;
        }
        let turn = entries[read..].iter().enumerate();
        let turn = turn.take_while(|(_, entry)| !entry.opens_turn());
        // Where a bot's chat has what it sent, that shows there, not what it
        // wrote for itself.
        let answer = turn.filter_map(|(n, entry)| {
            let (is_sent, at, text) = match entry {
                Entry::Agent(message) => (false, message.arrived(), message.text()),
                Entry::Tool(tool) if tool.status() == ToolStatus::Done => {
                    let post = tool.post().filter(|post| post.destination.is_none())?;
                    (true, tool.updated(), &*post.text)
                }
                _ => return None,
            };
            let ours = Said {
                entry: read + n,
                at,
                side: Side::Ours,
                text,
            };
            (!text.trim().is_empty()).then_some((is_sent, ours))
        });
        if let Some((_, ours)) = answer.max_by_key(|(is_sent, ours)| (*is_sent, ours.entry)) {
            said.insert(ours.entry, ours);
        }
    }
    said.into_values().collect()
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
        let next = entries[ix + 1..].iter().position(Entry::opens_turn);
        let until = next.map_or(entries.len(), |next| ix + 1 + next);
        let turn = &entries[from..until];
        if end.answered && turn.iter().any(&asks) {
            answers.extend(turn.iter().rposition(is_text).map(|at| from + at));
        }
        from = until;
    }
    answers
}

/// The recipient is known before delivery, even if the send is cancelled.
#[test]
fn intended_recipient_is_not_proof_of_delivery() {
    use super::Session;
    use serde_json::json;

    fn update(session: &mut Session, value: serde_json::Value) -> &ToolCall {
        let at = session.update_tool(
            serde_json::from_value(value).expect("valid tool update"),
            None,
        );
        let Entry::Tool(tool) = &session.entries()[at] else {
            panic!("expected a tool call");
        };
        tool
    }

    let to = SessionId::from("worker");
    let mut session = Session::new("sender".into());
    for id in ["cancel", "deliver"] {
        let pending = update(
            &mut session,
            json!({
                "id": id, "title": "sessions", "kind": "other", "status": "pending",
                "raw_input": {"action": "prompt", "session": "worker", "prompt": "Go on."}
            }),
        );
        assert_eq!(pending.sent(), None);
        assert_eq!(pending.intended_recipient(), Some(&to));
    }
    let cancelled = update(&mut session, json!({"id": "cancel", "status": "cancelled"}));
    assert_eq!(cancelled.sent(), None);
    assert_eq!(cancelled.intended_recipient(), Some(&to));
    let delivered = update(
        &mut session,
        json!({
            "id": "deliver", "status": "completed",
            "content": [{"type": "session", "session": "worker"}]
        }),
    );
    assert_eq!(delivered.intended_recipient(), Some(&to));
    assert_eq!(delivered.sent(), Some(Sent::To(&to)));
}
