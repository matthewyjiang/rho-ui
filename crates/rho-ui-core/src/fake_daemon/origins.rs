//! Messages the person did not write, as a daemon that names
//! [`rho_protocol::DaemonFeature::MessageOrigins`] sends them: what another
//! session sent with session control's prompt or steer, and what rho wrote
//! itself, each with its origin beside it; and the cards a lead gets about
//! the sessions it started, to deliver beside them.

use rho_protocol::{
    display::{
        NotificationOutcome, NotificationTone, NotificationUrgency, ToolFact, ToolFamily,
        ToolHeader,
    },
    methods::{MessageId, SessionCall, SessionId, SessionRef},
    BotAsker, BotChannelName, ContentBlock, MessageOrigin, SessionEvent, ToolCallId,
    ToolCallUpdate, ToolContent, ToolKind, ToolStatus,
};

use super::{cards, FakeCard, FakeDaemon, FakeSession, FakeSubject, State, Turn};
use crate::{Asked, DiscordMessage, Origin, RhoNotice, SessionId as UiSessionId};

/// What one daemon turn delivers, in order: a notification card, or a user
/// message that its origin wrote.
#[derive(Clone, Debug)]
pub enum Delivered<'a> {
    /// A notification card, as a rho that types them sends it.
    Card(&'a FakeCard),
    /// A `sessions` call with this action and message, to the session named
    /// by its id and title: taken, or refused with why.
    Tell(&'a str, (&'a str, &'a str), &'a str, Result<(), &'a str>),
    /// A `sessions` prompt with this message that is still on its way to the
    /// session named by its id and title.
    Telling((&'a str, &'a str), &'a str),
    /// One that was cancelled on its way.
    Untold((&'a str, &'a str), &'a str),
    /// A command that ran.
    Tool(&'a str),
    /// A plain notice, not a card.
    Notice(&'a str),
    /// A user message with this text, which the origin wrote.
    Message(Origin, &'a str),
    /// A user message with this text, which the person wrote.
    Prompt(&'a str),
    /// What the bot sends, to an account it @s by name, or to none: posted,
    /// or refused with why.
    Post(&'a str, &'a str, Result<(), &'a str>),
    /// What the bot posts from its private chat: to a linked channel, @ing a
    /// member there, both by id. With where Discord has it, or why it
    /// failed.
    PostTo(&'a str, &'a str, &'a str, Result<&'a str, &'a str>),
    /// The emoji the bot reacts with: taken, or refused with why.
    React(&'a str, Result<(), &'a str>),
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
pub(super) fn wire(origin: &Origin) -> MessageOrigin {
    match origin {
        Origin::Session {
            id, on: Some(on), ..
        } => MessageOrigin::remote_session(
            crate::SessionAddress::new(on.clone(), id.clone().into()),
            "workstation",
        ),
        Origin::Session {
            id,
            title,
            on: None,
        } => MessageOrigin::session(SessionId::new(id.as_str()), title.clone()),
        Origin::Discord(asked) if asked.approved => {
            let channel = BotChannelName::new("c-agents", &asked.channel);
            let from = BotAsker::new(format!("id-{}", asked.name), &asked.name, channel);
            MessageOrigin::approved_work(from, asked.messages[0].clone())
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
        self.messages(session, delivered, Some(reply));
    }

    /// Like [`Self::deliver_messages`], but leaves the turn open for [`Self::stream`].
    pub fn start_messages(&self, session: &UiSessionId, delivered: &[Delivered<'_>]) {
        self.messages(session, delivered, None);
    }

    fn messages(&self, session: &UiSessionId, delivered: &[Delivered<'_>], reply: Option<&str>) {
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

impl State {
    /// Starts the work the bot was let start, for john in #agents: a session
    /// whose first message is `task`, which gives it its title.
    pub(super) fn start_work(&mut self, task: &str) {
        let (date, turn) = (self.next_date(), self.next_turn());
        let bot = self.bot.first().map_or_default(|(_, bot)| bot.name);
        let title = task.lines().next();
        let mut session = FakeSession::new("/home/matt/code/shop", title, date);
        let asked = Origin::Discord(Asked {
            name: "john".to_owned(),
            channel: "agents".to_owned(),
            messages: vec![DiscordMessage::new(bot, task, true)],
            older_left_out: false,
            approved: true,
        });
        let first = Delivered::Message(asked, "[Rho] for the model");
        session.deliver_messages(turn, &[first], Some("I'll look into it."));
        self.sessions.insert(cards::WORK.to_owned(), session);
    }
}

impl FakeSession {
    fn deliver_messages(&mut self, turn: Turn, delivered: &[Delivered<'_>], reply: Option<&str>) {
        let id = self.begin_own_turn(turn);
        for (n, item) in delivered.iter().enumerate() {
            match item {
                Delivered::Card(card) => self.publish(card.event()),
                Delivered::Tell(action, to, text, taken) => {
                    self.tell(&format!("t-{id}-{n}"), action, *to, text, *taken);
                    // Rho saves each step of a turn.
                    self.save_and_mark();
                }
                Delivered::Telling(to, text) => {
                    self.telling(&format!("t-{id}-{n}"), *to, text, ToolStatus::InProgress);
                }
                Delivered::Untold(to, text) => {
                    self.telling(&format!("t-{id}-{n}"), *to, text, ToolStatus::Cancelled);
                }
                Delivered::Post(to, text, posted) => {
                    let input = if to.is_empty() {
                        serde_json::json!({ "text": text })
                    } else {
                        serde_json::json!({ "text": text, "mention": [to] })
                    };
                    self.bot_call(
                        &format!("t-{id}-{n}"),
                        "message_channel",
                        input,
                        posted.map(|()| "Done."),
                    );
                }
                Delivered::PostTo(channel, member, text, posted) => {
                    let input = serde_json::json!({
                        "text": text, "destination": channel, "mentions": [member],
                    });
                    self.bot_call(&format!("t-{id}-{n}"), "message_channel", input, *posted);
                }
                Delivered::React(emoji, taken) => {
                    let input = serde_json::json!({ "emoji": emoji });
                    self.bot_call(
                        &format!("t-{id}-{n}"),
                        "react",
                        input,
                        taken.map(|()| "Done."),
                    );
                }
                Delivered::Tool(command) => {
                    let card = super::card(
                        ToolStatus::Completed,
                        ToolFamily::Default,
                        ToolHeader::call("bash", Some((*command).to_owned())),
                    );
                    self.tool(
                        &ToolCallId::new(format!("t-{id}-{n}")),
                        (command, ToolKind::Execute),
                        ToolStatus::Completed,
                        vec![super::text("ok")],
                        card,
                    );
                    self.save_and_mark();
                }
                Delivered::Notice(text) => self.publish(SessionEvent::Notice {
                    text: (*text).to_owned(),
                }),
                Delivered::Prompt(text) => {
                    let id = MessageId::new(format!("u-{id}-{n}"));
                    self.publish(typed(id, text));
                }
                Delivered::Message(origin, text) => {
                    let id = MessageId::new(format!("u-{id}-{n}"));
                    let mut event = typed(id, text);
                    if let SessionEvent::UserMessage { origin: wrote, .. } = &mut event {
                        *wrote = Some(Box::new(wire(origin)));
                    }
                    self.publish(event);
                }
            }
        }
        if let Some(reply) = reply {
            self.answer(&format!("m-{id}"), reply);
        }
    }

    /// Call `id` of `sessions`, which says `text` to session `to`.
    pub(super) fn tell(
        &mut self,
        id: &str,
        action: &str,
        (to, title): (&str, &str),
        text: &str,
        taken: Result<(), &str>,
    ) {
        let (verb, call) = match action {
            "new" => ("started", SessionCall::Started),
            _ => ("prompted", SessionCall::Named),
        };
        let header = ToolHeader::status_first(verb, title);
        let (status, facts, content) = match taken {
            Ok(()) => {
                let named = SessionRef::new(SessionId::new(to)).called(call);
                let said = super::text(&format!("{{\"session\":\"{to}\"}}"));
                let content = vec![said, ToolContent::Session(named)];
                (ToolStatus::Completed, Vec::new(), content)
            }
            Err(why) => {
                let fact = ToolFact::Error {
                    text: why.to_owned(),
                };
                (ToolStatus::Failed, vec![fact], vec![super::text(why)])
            }
        };
        let card = super::card(status, ToolFamily::Default, header).with_facts(facts);
        self.publish(SessionEvent::tool_call(ToolCallUpdate {
            id: ToolCallId::new(id),
            title: Some(format!("{action} {title}")),
            kind: Some(ToolKind::Other),
            status: Some(status),
            raw_input: Some(serde_json::json!({
                "action": action, "session": to, "prompt": text,
            })),
            content: Some(content),
            locations: None,
            display: Some(card.into()),
        }));
    }

    /// Call `id` of `sessions`, which hasn't said `text` to session `to`.
    fn telling(&mut self, id: &str, (to, title): (&str, &str), text: &str, status: ToolStatus) {
        let header = ToolHeader::status_first("prompted", title);
        let card = super::card(status, ToolFamily::Default, header);
        self.publish(SessionEvent::tool_call(ToolCallUpdate {
            id: ToolCallId::new(id),
            title: Some(format!("prompt {title}")),
            kind: Some(ToolKind::Other),
            status: Some(status),
            raw_input: Some(serde_json::json!({
                "action": "prompt", "session": to, "prompt": text,
            })),
            content: None,
            locations: None,
            display: Some(card.into()),
        }));
    }

    /// Call `id` of a tool that only a bot has.
    pub(super) fn bot_call(
        &mut self,
        id: &str,
        tool: &str,
        input: serde_json::Value,
        done: Result<&str, &str>,
    ) {
        let (status, said) = match done {
            Ok(said) => (ToolStatus::Completed, said),
            Err(why) => (ToolStatus::Failed, why),
        };
        let card = super::card(status, ToolFamily::Default, ToolHeader::call(tool, None));
        self.publish(SessionEvent::tool_call(ToolCallUpdate {
            id: ToolCallId::new(id),
            title: Some(tool.to_owned()),
            kind: Some(ToolKind::Other),
            status: Some(status),
            raw_input: Some(input),
            content: Some(vec![super::text(said)]),
            locations: None,
            display: Some(card.into()),
        }));
    }
}

/// User message `id`, of `text`.
fn typed(id: MessageId, text: &str) -> SessionEvent {
    super::said(
        id,
        vec![ContentBlock::Text {
            text: text.to_owned(),
        }],
    )
}
