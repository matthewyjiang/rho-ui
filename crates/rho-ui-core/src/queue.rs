//! A session's queue: the messages sent while it was busy, which the
//! daemon keeps and runs in order, each as a turn of its own, whether or
//! not a client is connected ([`crate::DaemonInfo::keeps_queue`]). Every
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
    /// The turn it starts, which names it.
    pub turn: TurnId,
    /// The start of its text, on one line.
    pub text: String,
    /// How many attachments it has.
    pub attachments: u32,
    /// Who sent it, when the person did not.
    pub from: Option<Origin>,
}

impl MessageQueue {
    pub(crate) fn from_wire(queue: SessionQueue) -> Self {
        let messages = queue.messages.into_iter().map(|message| QueuedMessage {
            turn: TurnId::from_wire(&message.turn),
            text: message.text,
            attachments: message.attachments,
            from: message.from.map(Origin::from_wire),
        });
        Self {
            held: queue.held,
            messages: messages.collect(),
            problem: queue.problem,
        }
    }
}
