//! A follow owns its optimistic marks, including the one being sent.
use std::{collections::VecDeque, sync::Arc};

use rho_ui_core::{
    chat::{Actions, Chat, Marks, PromptAbout, Reaction, SearchLocation},
    DaemonError, Entry, Prompted, Session, SessionId,
};
use tokio::sync::oneshot;

use super::{Client, ClientError, ClientEvent, Inner, LinkState, MachineLink, SendSession};

/// Delivered message actions, resolved when opening the menu.
#[derive(Debug)]
pub struct MessageActions {
    /// Text for Copy message ID.
    pub copy_id: String,
    /// The reply target, only in a private chat.
    pub reply: Option<Reply>,
    /// Whether to offer the emoji row.
    pub react: bool,
}

/// A quote belongs to one chat, even while that chat is not open.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, uniffi::Object)]
pub struct Reply {
    machine: String,
    session: String,
    about: PromptAbout,
}

impl Reply {
    pub(super) fn new(machine: &str, session: &str, about: PromptAbout) -> Self {
        Self {
            machine: machine.into(),
            session: session.into(),
            about,
        }
    }

    /// The original and the words to show, even before loading its page.
    pub fn about(&self) -> &PromptAbout {
        &self.about
    }

    /// A saved reply cannot be used in another chat or to send a reaction.
    pub fn belongs_to(&self, machine: &str, session: &str) -> bool {
        self.machine == machine
            && self.session == session
            && rho_ui_core::chat::quote(Some(&self.about)).is_some()
    }
}

/// The unread text and first quote recovered by Stop.
#[derive(Debug, Default, uniffi::Record)]
pub struct StoppedDraft {
    /// Text in queue order.
    pub text: String,
    /// The first quote among the messages returned.
    pub reply: Option<Arc<Reply>>,
}

#[derive(Debug)]
struct Pending {
    reaction: Reaction,
    done: oneshot::Sender<Result<(), ClientError>>,
}

#[derive(Default, Debug)]
pub(crate) struct Sending(VecDeque<Pending>);

impl Sending {
    pub(crate) fn marks(&self, entries: &[Entry], session: &Session) -> Marks {
        Marks::new(
            entries,
            session.queue(),
            self.0.iter().filter_map(|p| p.reaction.about()),
        )
    }
}

impl LinkState {
    fn actions(&self, session: &str, entry: u32) -> Option<(usize, Actions<'_>)> {
        let (transcript, session) = self.read(session)?;
        let chat = if self.daemon.as_ref()?.info().prompt_about() {
            transcript.chat_kind()?
        } else {
            Chat::Unsupported
        };
        let ix = usize::try_from(transcript.entry_index(entry)?).ok()?;
        let entries = transcript.entries(session);
        Some((ix, Actions::new(entries.get(ix)?, chat)?))
    }

    fn show_marks(&mut self, machine: &str, session: &str) {
        if let Some((events, open)) = self.session(session) {
            events.send(ClientEvent::TimelineChanged {
                machine: machine.to_owned(),
                session: session.to_owned(),
                change: open.transcript.chat_change(&open.session),
            });
        }
    }
}

impl Client {
    /// The displayed row for a quoted message on the pages loaded so far.
    pub fn chat_original(
        &self,
        machine: &str,
        session: &str,
        rows: &[crate::BotChatRow],
        target: &SearchLocation,
    ) -> Option<(u32, u32)> {
        use crate::BotChatRow;
        let link = self.inner.machine(machine).ok()?;
        let state = link.state();
        let open = state.sessions.get(session)?;
        let entries = open.transcript.entries(&open.session);
        rows.iter().enumerate().find_map(|(index, row)| {
            let entry = match row {
                BotChatRow::Post { entry, .. } | BotChatRow::Person { entry, .. } => *entry,
                _ => return None,
            };
            let ix = usize::try_from(open.transcript.entry_index(entry)?).ok()?;
            match (target, entries.get(ix)?) {
                (SearchLocation::Message { id }, Entry::User(user)) if id.as_str() == user.id() => {
                }
                (SearchLocation::ToolCall { id }, Entry::Tool(tool))
                    if id.as_str() == tool.id() => {}
                _ => return None,
            }
            Some((u32::try_from(index).ok()?, entry))
        })
    }

    /// Read a sent reply's quote without loading the original page.
    pub fn chat_quote(&self, machine: &str, session: &str, entry: u32) -> Option<PromptAbout> {
        let link = self.inner.machine(machine).ok()?;
        let state = link.state();
        let (transcript, session) = state.read(session)?;
        transcript.chat_kind()?;
        let ix = usize::try_from(transcript.entry_index(entry)?).ok()?;
        let Entry::User(message) = transcript.entries(session).get(ix)? else {
            return None;
        };
        rho_ui_core::chat::quote(message.about()).cloned()
    }

    /// The actions on this delivered entry, if supported by the connected Rho.
    pub fn message_actions(
        &self,
        machine: &str,
        session: &str,
        entry: u32,
    ) -> Option<MessageActions> {
        let link = self.inner.machine(machine).ok()?;
        let state = link.state();
        let (_, actions) = state.actions(session, entry)?;
        Some(MessageActions {
            copy_id: actions.copy_id(&SessionId::from(session)),
            reply: actions
                .reply()
                .map(|about| Reply::new(machine, session, about)),
            react: actions.react,
        })
    }

    /// Queue a tap independently of the composer. Dropping the waiter does not undo the tap.
    ///
    /// # Errors
    /// The follow ended, the action is no longer available, or Rho refused it.
    pub async fn react(
        &self,
        machine: &str,
        session: &str,
        entry: u32,
        emoji: &str,
    ) -> Result<(), ClientError> {
        let link = self.inner.machine(machine)?;
        let (done, result) = oneshot::channel();
        let start = {
            let mut state = link.state();
            let unavailable = || ClientError::Unsupported {
                message: "Can't react to this message".into(),
            };
            let (ix, actions) = state.actions(session, entry).ok_or_else(unavailable)?;
            let open = state.sessions.get(session).ok_or_else(unavailable)?;
            let marks = open
                .transcript
                .reactions
                .marks(open.transcript.entries(&open.session), &open.session);
            let reaction = actions
                .reaction(emoji, marks.get(ix))
                .ok_or_else(unavailable)?;
            let open = state.open(session)?;
            let queue = &mut open.transcript.reactions.0;
            let start = queue.is_empty().then_some(open.serial);
            queue.push_back(Pending { reaction, done });
            state.show_marks(machine, session);
            start
        };
        if let Some(serial) = start {
            self.inner.handle.spawn(link.send_reactions(
                Arc::clone(&self.inner),
                SessionId::from(session),
                serial,
            ));
        }
        result.await.unwrap_or(Err(ClientError::Closed))
    }
}

impl MachineLink {
    async fn send_reactions(self: Arc<Self>, inner: Arc<Inner>, id: SessionId, serial: u64) {
        let session = id.as_str();
        loop {
            let (mut reaction, after) = {
                let state = self.state();
                let Some(open) = state.sessions.get(session).filter(|o| o.serial == serial) else {
                    return;
                };
                let Some(front) = open.transcript.reactions.0.front() else {
                    return;
                };
                (front.reaction.clone(), open.session.ended_turn().cloned())
            };
            let result = self.send_reaction(&id, serial, &mut reaction).await;
            let mut state = self.state();
            let Some(open) = state
                .sessions
                .get_mut(session)
                .filter(|o| o.serial == serial)
            else {
                return;
            };
            let queue = &mut open.transcript.reactions.0;
            let Some(sent) = queue.pop_front() else {
                return;
            };
            if let Ok(Some(receipt)) = &result {
                queue
                    .iter_mut()
                    .any(|p| p.reaction.follows(&reaction, receipt));
                if let Prompted::Began(turn) = receipt {
                    open.session.turn_began(turn, after.as_ref());
                    self.relist.now.notify_one();
                }
            }
            let finished = queue.is_empty();
            state.show_marks(&self.id, session);
            self.apply_change(&inner, session, state, |_| {});
            let _ = sent.done.send(result.map(|_| ()));
            if finished {
                return;
            }
        }
    }

    async fn send_reaction(
        self: &Arc<Self>,
        id: &SessionId,
        serial: u64,
        reaction: &mut Reaction,
    ) -> Result<Option<Prompted>, ClientError> {
        let mut changes = self.changes.subscribe();
        let followed = SendSession::Followed(serial);
        let mut lost = None;
        loop {
            let waiting = {
                let state = self.state();
                let open = state
                    .sessions
                    .get(id.as_str())
                    .filter(|o| o.serial == serial)
                    .ok_or(ClientError::Closed)?;
                lost == Some(state.generation) || !open.caught_up()
            };
            if waiting {
                changes.changed().await.map_err(|_| ClientError::Closed)?;
                continue;
            }
            let (daemon, lease) = self
                .send_ready(&self.id, id.as_str(), followed, &mut changes)
                .await?;
            if !self
                .state()
                .sessions
                .get(id.as_str())
                .is_some_and(|open| open.serial == serial && open.caught_up())
            {
                continue;
            }
            let result = tokio::select! {
                () = self.session_gone(id.as_str(), followed, &mut changes) => return Err(ClientError::Closed),
                result = reaction.send(&daemon, id) => result,
            };
            match result {
                Err(DaemonError::Closed | DaemonError::Stopping(_)) => {
                    lost = Some(lease.generation);
                }
                other => return other.map_err(Into::into),
            }
        }
    }
}
