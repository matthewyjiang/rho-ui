//! The messages that wait in a session's queue, as rho 3.37 keeps them: a
//! busy session's prompt waits, unless it is a command. One for the turn
//! under way (`prompt_steers`) waits first, and that turn reads it as it does
//! a steer, unless a person is asked something. Each other runs once the
//! turn before it completed, as a turn that asks to run `ls`. After any
//! other end they are held until the next prompt, which runs first. The
//! daemon names `prompt_queue` unless told to act as one from before it
//! ([`super::FakeDaemon::keep_no_queue`]).

use rho_protocol::{
    AboutAct, AboutAuthor, ContentBlock, ErrorCode, IdempotencyKey, MessageOrigin, PromptAbout,
    QueueRemoval, QueueService, QueuedMessage, RpcError, SearchLocation, SessionCancelParams,
    SessionCancelResponse, SessionCapability, SessionEvent, SessionPromptAnswer,
    SessionPromptParams, SessionPromptQuery, SessionPromptResponse, SessionQueue,
    SessionQueueMessageParams, SessionQueueReadResponse, SessionQueueRemoveResponse,
    SessionQueueSendNowResponse, SteerId, TurnId,
};

use super::{
    hold,
    origins::wire,
    service::{ls_approval, refused_prompt, Fake},
    steers::stays_unread,
    Answers, FakeDaemon, FakeSession, Holders, Prompter, Turn,
};
use crate::{hold::Wait, During, Origin};

/// Match rho-bot's display text, including its first-line, 80-character preview.
fn reaction_line(about: &PromptAbout) -> Result<Option<String>, RpcError> {
    let invalid = |why| RpcError::new(ErrorCode::InvalidParams, why);
    if !matches!(
        (&about.message, about.author),
        (SearchLocation::ToolCall { .. }, AboutAuthor::Bot)
            | (SearchLocation::Message { .. }, AboutAuthor::Person)
    ) {
        return Err(invalid("Give the original message and its author."));
    }
    let (emoji, removed) = match &about.act {
        AboutAct::Reply => return Ok(None),
        AboutAct::Reaction { emoji } => (emoji.trim(), false),
        AboutAct::ReactionRemoved { emoji } => (emoji.trim(), true),
        _ => return Err(invalid("Unknown reaction.")),
    };
    if about.author != AboutAuthor::Bot || emoji.is_ascii() || emoji.contains(':') {
        return Err(invalid("React to a bot message with a standard emoji."));
    }
    let mut line: String = about
        .text
        .chars()
        .take_while(|c| !matches!(c, '\n' | '\r'))
        .take(80)
        .collect();
    if line.len() < about.text.len() {
        line.push('…');
    }
    Ok(Some(if removed {
        format!(r#"Took back {emoji} from "{line}""#)
    } else {
        format!(r#"{emoji} to "{line}""#)
    }))
}

/// A message that waits.
#[derive(Debug)]
struct Waiting {
    turn: Turn,
    params: SessionPromptParams,
    about: Option<Box<PromptAbout>>,
    during: During,
}

/// What waits in one session. Those the turn under way is to read come
/// first.
#[derive(Debug, Default)]
pub(super) struct FakeQueue {
    held: bool,
    shell_running: bool,
    waiting: Vec<Waiting>,
    /// The turn of a message the person didn't write, and who did.
    from: Option<(TurnId, MessageOrigin)>,
    /// Whether the first left for its turn, which clients hear once the
    /// turn runs, and before it shows the message.
    starting: bool,
}

impl FakeQueue {
    pub(super) fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    pub(super) fn to_wire(&self) -> SessionQueue {
        let messages = self.waiting.iter().map(|waiting| {
            let Waiting { turn, params, .. } = waiting;
            let text = params.content.iter().find_map(|block| match block {
                ContentBlock::Text { text } => text.lines().next(),
                _ => None,
            });
            let attached = (params.content.iter())
                .filter(|block| !matches!(block, ContentBlock::Text { .. }))
                .count();
            let mut message = QueuedMessage::new(
                turn.id.clone(),
                text.unwrap_or_default(),
                u32::try_from(attached).unwrap_or(u32::MAX),
                self.writer(&turn.id),
            );
            message.about.clone_from(&waiting.about);
            if waiting.during == During::Steer {
                message.can_send_now = self.shell_running;
                message.steering()
            } else {
                message
            }
        });
        SessionQueue::new(self.held, messages.collect(), None)
    }

    /// Who wrote the message `turn` runs, if not the person.
    pub(super) fn writer(&self, turn: &TurnId) -> Option<MessageOrigin> {
        let from = self.from.as_ref().filter(|(wrote, _)| wrote == turn);
        from.map(|(_, origin)| origin.clone())
    }

    /// Adds a message, and returns where it waits.
    fn add(&mut self, message: Waiting) -> usize {
        let at = match message.during {
            During::Steer => self.steers(),
            During::Wait => self.waiting.len(),
        };
        self.waiting.insert(at, message);
        at
    }

    /// How many the turn under way is to read.
    fn steers(&self) -> usize {
        let steers = self.waiting.iter();
        steers
            .take_while(|waiting| waiting.during == During::Steer)
            .count()
    }

    /// The turn that names the message sent with `key`, if it waits.
    pub(super) fn sent_with(&self, key: &IdempotencyKey) -> Option<TurnId> {
        let sent = |waiting: &&Waiting| waiting.params.idempotency_key.as_ref() == Some(key);
        self.waiting
            .iter()
            .find(sent)
            .map(|sent| sent.turn.id.clone())
    }

    fn at(&self, turn: &TurnId) -> Option<usize> {
        self.waiting.iter().position(|waits| waits.turn.id == *turn)
    }
}

impl FakeDaemon {
    /// A shell starts in a step with other tools, so handing it over does not finish the step.
    ///
    /// # Panics
    /// If the session is missing.
    pub fn start_shell(&self, id: &str) {
        let mut state = self.service.lock();
        let session = state.sessions.get_mut(id).expect("a test session");
        session.messages.shell_running = true;
        session.publish_queue();
    }

    /// Session `id`'s newest waiting message is from `origin`.
    ///
    /// # Panics
    ///
    /// If none waits.
    pub fn queued_by(&self, id: &str, origin: &Origin) {
        let mut state = self.service.lock();
        let session = state.sessions.get_mut(id).expect("a test session");
        let last = session.messages.waiting.last().expect("one waits");
        session.messages.from = Some((last.turn.id.clone(), wire(origin)));
        session.publish_queue();
    }
}

impl FakeSession {
    /// The turn runs of the message that left the queue for it, if one did.
    pub(super) fn left_queue(&mut self) {
        if std::mem::take(&mut self.messages.starting) {
            self.publish_queue();
        }
    }

    fn publish_queue(&mut self) {
        let queue = self.messages.to_wire();
        self.publish(SessionEvent::Queue(Box::new(queue)));
    }

    /// The turn under way reads the first message kept for it, if there is
    /// one, and returns it.
    pub(super) fn read_first_kept(&mut self) -> Option<Vec<ContentBlock>> {
        (self.messages.steers() > 0).then(|| self.read_kept(0))
    }

    /// The turn under way reads the message at `at`, which it shows as a
    /// steer named by the turn it waited as, before it leaves the queue.
    fn read_kept(&mut self, at: usize) -> Vec<ContentBlock> {
        let Waiting {
            turn,
            params,
            about,
            ..
        } = self.messages.waiting.remove(at);
        if let (Some(key), Some(running)) = (params.idempotency_key, &self.turn) {
            self.prompt_receipts.insert(key, running.id.clone());
        }
        let id = SteerId::new(turn.id.as_str());
        self.show_steer(&id, params.content.clone(), about);
        self.publish_queue();
        params.content
    }

    /// The turn before didn't complete: they wait for the next prompt.
    pub(super) fn hold_queued(&mut self) {
        if !self.messages.waiting.is_empty() {
            self.messages.held = true;
            self.publish_queue();
        }
    }

    /// The turn before completed: runs the next message.
    pub(super) fn run_queued(&mut self) {
        if self.messages.waiting.is_empty() {
            return;
        }
        let Waiting {
            turn,
            params,
            about,
            ..
        } = self.messages.waiting.remove(0);
        self.messages.starting = true;
        self.prompts += 1;
        if let Some(about) = about {
            if let Some(key) = params.idempotency_key.clone() {
                self.prompt_receipts.insert(key, turn.id.clone());
            }
            self.take_about(turn, &params, about);
            return;
        }
        let ask = ls_approval(&self.cwd);
        self.ask(&params, (turn, Prompter::Person), ask, None, Holders::Named);
    }
}

impl Fake {
    /// Answers a prompt as `rho/session/prompt` does with `queue`.
    pub(super) async fn prompt_or_queue(
        &self,
        query: SessionPromptQuery,
    ) -> Result<SessionPromptAnswer, RpcError> {
        let SessionPromptQuery {
            mut params,
            about,
            queue,
            steer,
            ..
        } = query;
        let (queues, during) = {
            let state = self.lock();
            let keeps = &state.steers;
            if let Some(about) = about.as_deref() {
                if !keeps.reads_about() || !state.bot.is_chat(&params.session) {
                    return Err(RpcError::new(
                        ErrorCode::InvalidParams,
                        "Reactions and replies need a bot's private chat.",
                    ));
                }
                if let Some(text) = reaction_line(about)? {
                    params.content = vec![ContentBlock::Text { text }];
                }
            }
            let steers = steer && keeps.keeps_steers();
            let during = if steers { During::Steer } else { During::Wait };
            (queue && keeps.keeps_queue(), during)
        };
        let text = match params.content.first() {
            Some(ContentBlock::Text { text }) => text.clone(),
            _ => String::new(),
        };
        let waits = queues && refused_prompt(&text).is_none();
        let id = params.session.clone();
        match self.try_prompt(params.clone(), about.as_deref()).await {
            Err(error) if waits && error.error_code() == Some(ErrorCode::SessionBusy) => {
                let (answer, wait) = self.keep(params, about, &text, during, error)?;
                hold::released(wait).await?;
                Ok(answer)
            }
            Err(error) => Err(error),
            Ok(response) => {
                let mut state = self.lock();
                let session = state.session(&id)?;
                if std::mem::take(&mut session.messages.held) {
                    session.publish_queue();
                }
                Ok(SessionPromptAnswer::new(response, None))
            }
        }
    }

    /// Keeps `params`, which says `text` and which the session refused with
    /// `busy`, unless it is a command. Returns when its answer may go.
    fn keep(
        &self,
        params: SessionPromptParams,
        about: Option<Box<PromptAbout>>,
        text: &str,
        during: During,
        busy: RpcError,
    ) -> Result<(SessionPromptAnswer, Wait), RpcError> {
        let id = params.session.clone();
        let mut state = self.lock();
        let session = state.session(&id)?;
        if let Some(key) = &params.idempotency_key {
            let retry = |turn| SessionPromptAnswer::retry(SessionPromptResponse { turn }, None);
            if let Some(turn) = session.messages.sent_with(key) {
                return Ok((
                    retry(turn).waiting(),
                    state.answer_holds.of(Answers::PromptAnswers).arrive(),
                ));
            }
            if let Some(turn) = session.prompt_receipts.get(key) {
                return Ok((
                    retry(turn.clone()),
                    state.answer_holds.of(Answers::PromptAnswers).arrive(),
                ));
            }
        }
        let command = text
            .strip_prefix('/')
            .and_then(|rest| rest.split(' ').next());
        let listed = session.settings.options().commands;
        if command.is_some_and(|name| listed.iter().any(|listed| listed.name == name)) {
            return Err(busy);
        }
        let turn = state.next_turn();
        let content = params.content.clone();
        let during =
            if during == During::Steer && state.require(&id, SessionCapability::Steer).is_ok() {
                state.steers.record_kept(id.as_str(), &content);
                During::Steer
            } else {
                During::Wait
            };
        let date = state.next_date();
        let wait = state.answer_holds.of(Answers::PromptAnswers).arrive();
        let answer = SessionPromptAnswer::new(
            SessionPromptResponse {
                turn: turn.id.clone(),
            },
            None,
        );
        let session = state.session(&id)?;
        let steering_bot = about.is_some();
        let at = session.messages.add(Waiting {
            turn,
            params,
            about,
            during,
        });
        if session.turn.is_none() {
            session.run_queued();
            return Ok((answer, wait));
        }
        session.publish_queue();
        let free = (session.turn.as_ref()).is_some_and(|turn| turn.input.is_none());
        if during == During::Steer && free && !stays_unread(text) {
            let kept = SteerId::new(answer.response.turn.as_str());
            session.read_kept(at);
            session.updated_at = date;
            if !steering_bot {
                session.answer_steer(&kept, text);
            }
        }
        Ok((answer.waiting(), wait))
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "rho-protocol's service methods are async"
)]
impl QueueService for Fake {
    async fn read(
        &self,
        params: SessionQueueMessageParams,
    ) -> Result<SessionQueueReadResponse, RpcError> {
        let (content, wait) = {
            let mut state = self.lock();
            let messages = &state.session(&params.session)?.messages;
            let at = messages.at(&params.turn).ok_or_else(|| {
                RpcError::new(ErrorCode::InvalidParams, "that message no longer waits")
            })?;
            let content = messages.waiting[at].params.content.clone();
            let wait = state.answer_holds.of(Answers::QueueRead(at)).arrive();
            (content, wait)
        };
        hold::released(wait).await?;
        Ok(SessionQueueReadResponse::new(content))
    }

    async fn send_now(
        &self,
        params: SessionQueueMessageParams,
    ) -> Result<SessionQueueSendNowResponse, RpcError> {
        let mut state = self.lock();
        let session = state.session(&params.session)?;
        let queue = &mut session.messages;
        let requested = queue.at(&params.turn).is_some_and(|at| at < queue.steers())
            && std::mem::take(&mut queue.shell_running);
        session.publish_queue();
        Ok(SessionQueueSendNowResponse::new(requested))
    }

    async fn remove(
        &self,
        params: SessionQueueMessageParams,
    ) -> Result<SessionQueueRemoveResponse, RpcError> {
        let request = self
            .lock()
            .answer_holds
            .of(Answers::QueueRemoveRequests)
            .arrive();
        hold::released(request).await?;
        let wait = {
            let mut state = self.lock();
            let session = state.session(&params.session)?;
            let Some(at) = session.messages.at(&params.turn) else {
                return Ok(SessionQueueRemoveResponse::new(QueueRemoval::NotFound));
            };
            session.messages.waiting.remove(at);
            session.publish_queue();
            state.answer_holds.of(Answers::QueueRemovals).arrive()
        };
        hold::released(wait).await?;
        Ok(SessionQueueRemoveResponse::new(QueueRemoval::Removed))
    }

    async fn stop_turn(
        &self,
        params: SessionCancelParams,
        turn: TurnId,
    ) -> Result<SessionCancelResponse, RpcError> {
        self.stop(params, Some(turn)).await
    }
}
