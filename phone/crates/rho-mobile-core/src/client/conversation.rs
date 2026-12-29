//! Session messages in an ordinary transcript, never the bot's private work.
use std::time::SystemTime;

use rho_ui_core::{said_with, told, Entry, SessionId, Side, ToolCall, ToolFact, ToolStatus};

use super::Client;

/// A session on a message line.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MessageContact {
    /// Destination or sender, scoped to this machine.
    pub id: String,
    /// Fallback when the session is not listed.
    pub name: Option<String>,
}

/// What to show at this entry. An empty group belongs to another row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageLine {
    /// Other items in a mixed notice, still drawn as news.
    pub news: Vec<usize>,
    /// Sessions addressed, including replies.
    pub to: Vec<MessageContact>,
    /// Senders without replies.
    pub from: Vec<MessageContact>,
}

/// Part of a conversation, from the open session's point of view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationMessage {
    /// Whose words these are.
    pub speaker: Speaker,
    /// Message in Markdown.
    pub text: String,
    /// When it was written, if recorded.
    pub at: Option<SystemTime>,
}

/// Who wrote a message or what happened to an attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Speaker {
    /// Our session.
    Ours,
    /// The other session.
    Theirs,
    /// A status from Rho.
    Rho,
    /// Our pending or undelivered message.
    Attempt(String),
}

pub(super) struct Ordinary;
impl told::View for Ordinary {
    fn detail(&self, _: usize, _: &[Entry]) -> bool {
        false
    }
    fn sender(&self, _: &str) -> Option<String> {
        None
    }
}

pub(crate) fn name(tool: &ToolCall) -> Option<String> {
    let card = tool.card()?;
    Some(card.header().get(card.detail()?)?.to_owned())
}

impl Client {
    /// Core's group for a visible message. Keep news and non-message notices in their own rows.
    pub fn message_line(&self, machine: &str, session: &str, entry: u32) -> Option<MessageLine> {
        let link = self.inner.machine(machine).ok()?;
        let mut state = link.state();
        let open = state.open(session).ok()?;
        let timeline = open.transcript.ordinary()?;
        let entries = open.transcript.entries(&open.session);
        let ix = usize::try_from(open.transcript.entry_index(entry)?).ok()?;
        let row = timeline.row_of(ix)?;
        let grouping = told::Grouping {
            timeline,
            plain_chat: false,
            tells_ends: true,
            view: &Ordinary,
        };
        let own = grouping.told(row, entries)?;
        if own.to.is_empty() && own.from.is_empty() {
            return None;
        }
        let mut group = MessageLine {
            news: own.news.into_iter().map(|item| item.item).collect(),
            ..MessageLine::default()
        };
        let contact = |who: told::Contact| MessageContact {
            id: who.session.as_str().to_owned(),
            name: who.name.or_else(|| match entries.get(who.entry)? {
                Entry::Tool(tool) => name(tool),
                _ => None,
            }),
        };
        for block in grouping.scope(row, entries).blocks.into_values() {
            if block.to.first().is_some_and(|first| first.entry == ix) {
                group.to.extend(block.to.into_iter().map(contact));
            }
            if block.from.first().is_some_and(|first| first.entry == ix) {
                group.from.extend(block.from.into_iter().map(contact));
            }
        }
        Some(group)
    }

    /// Read only the attached ordinary session, using the same replay window as the transcript.
    pub fn conversation(
        &self,
        machine: &str,
        session: &str,
        other: &str,
    ) -> Option<Vec<ConversationMessage>> {
        let link = self.inner.machine(machine).ok()?;
        let mut state = link.state();
        let open = state.open(session).ok()?;
        open.transcript.ordinary()?;
        let entries = open.transcript.entries(&open.session);
        let other = SessionId::from(other);
        let mut said = said_with(entries, &other).into_iter().peekable();
        let mut messages = Vec::new();
        for (ix, entry) in entries.iter().enumerate() {
            if let Some(part) = said.next_if(|part| part.entry == ix) {
                messages.push(ConversationMessage {
                    speaker: match part.side {
                        Side::Ours => Speaker::Ours,
                        Side::Theirs => Speaker::Theirs,
                        Side::Rho => Speaker::Rho,
                    },
                    text: part.text.to_owned(),
                    at: part.at.map(Into::into),
                });
            } else if let Entry::Tool(tool) = entry {
                if tool
                    .intended_recipient()
                    .is_none_or(|id| id.bare() != other.bare())
                {
                    continue;
                }
                let status = match tool.status() {
                    ToolStatus::Done => continue,
                    ToolStatus::Pending | ToolStatus::Running => "Sending",
                    ToolStatus::Cancelled => "Cancelled",
                    ToolStatus::Failed => tool
                        .card()
                        .and_then(|card| {
                            card.facts().iter().find_map(|fact| match fact {
                                ToolFact::Error(why) => Some(why.as_str()),
                                _ => None,
                            })
                        })
                        .unwrap_or("Not delivered"),
                };
                messages.push(ConversationMessage {
                    speaker: Speaker::Attempt(status.to_owned()),
                    text: entry.said()?.to_owned(),
                    at: tool.updated().map(Into::into),
                });
            }
        }
        Some(messages)
    }
}
