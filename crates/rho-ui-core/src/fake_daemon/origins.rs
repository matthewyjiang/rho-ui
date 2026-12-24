//! Messages the person did not write, as a daemon that names
//! [`rho_protocol::DaemonFeature::MessageOrigins`] sends them: what another
//! session sent with session control's prompt or steer, and what rho wrote
//! itself, each with its origin beside it; and the cards a lead gets about
//! the sessions it started, to deliver beside them.

use rho_protocol::{
    display::{NotificationOutcome, NotificationTone, NotificationUrgency, ToolFamily, ToolHeader},
    methods::{MessageId, SessionId},
    ContentBlock, MessageOrigin, SessionEvent, ToolCallId, ToolCallUpdate, ToolKind, ToolStatus,
};

use super::{cards, FakeCard, FakeDaemon, FakeSession, FakeSubject, Stamp, Turn};
use crate::{Origin, RhoNotice, SessionId as UiSessionId};

/// What one daemon turn delivers, in order: a notification card, or a user
/// message that its origin wrote.
#[derive(Clone, Debug)]
pub enum Delivered<'a> {
    /// A notification card, as a rho that types them sends it.
    Card(&'a FakeCard),
    /// A user message with this text, which the origin wrote.
    Message(Origin, &'a str),
    /// What the bot posts in the channel its session answers in, to an
    /// account it @s by name: posted, or refused with why.
    Post(&'a str, &'a str, Result<(), &'a str>),
}

/// A lead's news of two sessions it started, "w1" and "w2": both turns
/// ended, in one card (whose rows both open "w1": a fake card has one
/// subject), then "w2" reported it was done.
pub const LEAD_CARDS: [FakeCard; 2] = [
    FakeCard {
        id: "n-ended",
        title: "Completed · ARCTIC loader; Completed · TACO loader",
        subject: FakeSubject::Session("w1"),
        items: &[
            (
                NotificationOutcome::Completed,
                NotificationUrgency::Notable,
                NotificationTone::Success,
                "Completed · ARCTIC loader",
            ),
            (
                NotificationOutcome::Completed,
                NotificationUrgency::Notable,
                NotificationTone::Success,
                "Completed · TACO loader",
            ),
        ],
        body: "",
    },
    FakeCard {
        id: "n-report",
        title: "Done · TACO loader",
        subject: FakeSubject::Session("w2"),
        items: &[(
            NotificationOutcome::Reported,
            NotificationUrgency::Notable,
            NotificationTone::Success,
            "Done · TACO loader",
        )],
        body: "The TACO loader is merged as #4, and CI on `main` is green.",
    },
];

/// `origin` as the daemon sends it.
fn wire(origin: &Origin) -> MessageOrigin {
    match origin {
        Origin::Session { id, title } => {
            MessageOrigin::session(SessionId::new(id.as_str()), title.clone())
        }
        Origin::Discord(asked) => MessageOrigin::discord(
            format!("id-{}", asked.name),
            &asked.name,
            &asked.channel,
            asked.messages.clone(),
            asked.older_left_out,
        ),
        Origin::Rho(notice) => MessageOrigin::rho(match notice {
            RhoNotice::Restart => rho_protocol::RhoNotice::Restart,
            RhoNotice::Notification => rho_protocol::RhoNotice::Notification,
            RhoNotice::Other => rho_protocol::RhoNotice::Unknown,
        }),
        Origin::Other => MessageOrigin::Unknown,
    }
}

impl FakeDaemon {
    /// Runs a turn of idle `session` that delivers `delivered`, in order,
    /// then answers `reply`: a message first opens the turn, as a prompt
    /// from another session or rho's restart does; later ones arrive in
    /// it, as a steer's does.
    ///
    /// # Panics
    ///
    /// If the fake daemon has no such session, or it has a turn running.
    pub fn deliver_messages(
        &self,
        session: &UiSessionId,
        delivered: &[Delivered<'_>],
        reply: &str,
    ) {
        let mut state = self.service.lock();
        let turn = state.next_turn();
        let session = state
            .sessions
            .get_mut(session.as_str())
            .unwrap_or_else(|| panic!("the fake daemon has no session {session}"));
        assert!(
            session.turn.is_none(),
            "the daemon delivers only to an idle session"
        );
        session.deliver_messages(turn, delivered, reply);
    }
}

impl FakeSession {
    fn deliver_messages(&mut self, turn: Turn, delivered: &[Delivered<'_>], reply: &str) {
        let id = self.begin_own_turn(turn);
        for (n, item) in delivered.iter().enumerate() {
            match item {
                Delivered::Card(card) => self.notify(card, cards::Sender::Typed),
                Delivered::Post(to, text, posted) => {
                    let (status, said) = match posted {
                        Ok(()) => (ToolStatus::Completed, "Posted."),
                        Err(why) => (ToolStatus::Failed, *why),
                    };
                    let header = ToolHeader::call("message_channel", None);
                    let card = super::card(status, ToolFamily::Default, header);
                    self.publish(SessionEvent::tool_call(ToolCallUpdate {
                        id: ToolCallId::new(format!("t-{id}-{n}")),
                        title: Some("message_channel".to_owned()),
                        kind: Some(ToolKind::Other),
                        status: Some(status),
                        raw_input: Some(serde_json::json!({ "text": text, "mention": [to] })),
                        content: Some(vec![super::text(said)]),
                        locations: None,
                        display: Some(card.into()),
                    }));
                }
                Delivered::Message(origin, text) => {
                    let message = SessionEvent::UserMessage {
                        message: MessageId::new(format!("u-{id}-{n}")),
                        content: vec![ContentBlock::Text {
                            text: (*text).to_owned(),
                        }],
                        steer: None,
                    };
                    self.publish_as(message, Stamp::Timed(None), Some(wire(origin)));
                }
            }
        }
        self.answer(&format!("m-{id}"), reply);
    }
}
