//! A session's queue: the messages sent while it was busy, which the
//! daemon keeps and runs in order, each as a turn of its own or as part of
//! the one under way, whether or not a client is connected ([`crate::DaemonInfo::keeps_queue`]). Every
//! client gets the whole list at each change.

use rho_protocol::SessionQueue;

use crate::session::{Origin, TurnId};

/// The messages that wait in a session, in the order they run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageQueue {
    /// Whether they wait for the person's next message rather than for the
    /// turn under way, as after a stop or a failed turn.
    pub held: bool,
    /// The messages, the next to run first.
    pub messages: Vec<QueuedMessage>,
    /// Why the daemon couldn't run the first.
    pub problem: Option<String>,
}

/// A message of a [`MessageQueue`], as a list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedMessage {
    /// The message this replies or reacts to.
    pub about: Option<Box<crate::chat::PromptAbout>>,
    /// The turn it starts, which names it.
    pub turn: TurnId,
    /// The start of its text, on one line.
    pub text: String,
    /// How many attachments it has.
    pub attachments: u32,
    /// Who sent it, when the person did not.
    pub from: Option<Origin>,
    /// Whether the turn under way is to read it, at its next model request
    /// ([`crate::During::Steer`]).
    pub steer: bool,
    /// Whether a shell can move to the background for this message now.
    pub can_send_now: bool,
    /// Whether the provider took it for the turn under way: it can no longer
    /// be taken out, and reaches the conversation shortly.
    pub delivered: bool,
}

impl QueuedMessage {
    /// Whether this can be brought back into the person's draft.
    pub fn editable(&self) -> bool {
        self.from.is_none() && !crate::chat::is_reaction(self.about.as_deref())
    }
}

impl MessageQueue {
    /// After a stop, restore unread steers. With none, offer the first
    /// message instead if the composer is free.
    pub fn take_back_stopped(&self) -> impl Iterator<Item = &QueuedMessage> {
        let steers = self.messages.iter().filter(|m| m.steer && m.editable());
        let first = self
            .messages
            .first()
            .filter(|m| m.editable() && steers.clone().next().is_none());
        steers.chain(first)
    }

    pub(crate) fn from_wire(queue: SessionQueue) -> Self {
        let messages = queue.messages.into_iter().map(|message| QueuedMessage {
            turn: TurnId::from_wire(&message.turn),
            about: message.about,
            text: message.text,
            attachments: message.attachments,
            from: message.from.map(Origin::from_wire),
            steer: message.steer,
            can_send_now: message.can_send_now,
            delivered: false,
        });
        Self {
            held: queue.held,
            messages: messages.collect(),
            problem: queue.problem,
        }
    }
}
