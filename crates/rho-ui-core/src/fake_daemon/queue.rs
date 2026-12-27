//! The messages that wait in a session's queue, as rho 3.37 keeps them: a
//! busy session's prompt waits, unless it is a command. Each runs once the
//! turn before it completed, as a turn that asks to run `ls`. After any
//! other end they are held until the next prompt, which runs first. The
//! daemon names `prompt_queue` unless told to act as one from before it
//! ([`super::FakeDaemon::keep_no_queue`]).

use rho_protocol::{
    ContentBlock, ErrorCode, QueueRemoval, QueueService, QueuedMessage, RpcError,
    SessionCancelParams, SessionCancelResponse, SessionEvent, SessionPromptAnswer,
    SessionPromptParams, SessionPromptQuery, SessionPromptResponse, SessionQueue,
    SessionQueueMessageParams, SessionQueueReadResponse, SessionQueueRemoveResponse, TurnId,
};

use super::{
    service::{ls_approval, refused_prompt, Fake},
    FakeSession, Holders, Prompter, Turn,
};

/// What waits in one session.
#[derive(Debug, Default)]
pub(super) struct FakeQueue {
    held: bool,
    waiting: Vec<(Turn, SessionPromptParams)>,
    /// Whether the first left for its turn, which clients hear once the
    /// turn runs, and before it shows the message.
    starting: bool,
}

impl FakeQueue {
    pub(super) fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    pub(super) fn to_wire(&self) -> SessionQueue {
        let messages = self.waiting.iter().map(|(turn, params)| {
            let text = params.content.iter().find_map(|block| match block {
                ContentBlock::Text { text } => text.lines().next(),
                _ => None,
            });
            let attached = (params.content.iter())
                .filter(|block| !matches!(block, ContentBlock::Text { .. }))
                .count();
            QueuedMessage::new(
                turn.id.clone(),
                text.unwrap_or_default(),
                u32::try_from(attached).unwrap_or(u32::MAX),
                None,
            )
        });
        SessionQueue::new(self.held, messages.collect(), None)
    }

    fn at(&self, turn: &TurnId) -> Option<usize> {
        self.waiting.iter().position(|(waits, _)| waits.id == *turn)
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
        let (turn, params) = self.messages.waiting.remove(0);
        self.messages.starting = true;
        self.prompts += 1;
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
        let SessionPromptQuery { params, queue, .. } = query;
        let queues = queue && self.lock().steers.keeps_queue();
        let text = match params.content.first() {
            Some(ContentBlock::Text { text }) => text.as_str(),
            _ => "",
        };
        let waits = queues && !text.starts_with('/') && refused_prompt(text).is_none();
        let id = params.session.clone();
        match rho_protocol::Service::prompt_session(self, params.clone()).await {
            Err(error) if waits && error.error_code() == Some(ErrorCode::SessionBusy) => {
                let mut state = self.lock();
                let turn = state.next_turn();
                let answer = SessionPromptAnswer::new(
                    SessionPromptResponse {
                        turn: turn.id.clone(),
                    },
                    None,
                );
                let session = state.session(&id)?;
                session.messages.waiting.push((turn, params));
                if session.turn.is_none() {
                    session.run_queued();
                    return Ok(answer);
                }
                session.publish_queue();
                Ok(answer.waiting())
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
        let mut state = self.lock();
        let messages = &state.session(&params.session)?.messages;
        let at = messages.at(&params.turn).ok_or_else(|| {
            RpcError::new(ErrorCode::InvalidParams, "that message no longer waits")
        })?;
        let content = messages.waiting[at].1.content.clone();
        Ok(SessionQueueReadResponse::new(content))
    }

    async fn remove(
        &self,
        params: SessionQueueMessageParams,
    ) -> Result<SessionQueueRemoveResponse, RpcError> {
        let mut state = self.lock();
        let session = state.session(&params.session)?;
        let Some(at) = session.messages.at(&params.turn) else {
            return Ok(SessionQueueRemoveResponse::new(QueueRemoval::NotFound));
        };
        session.messages.waiting.remove(at);
        session.publish_queue();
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
