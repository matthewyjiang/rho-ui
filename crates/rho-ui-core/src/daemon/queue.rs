//! Requests about the messages that wait in a session's queue
//! ([`crate::MessageQueue`]).

use rho_protocol::{
    methods, ContentBlock, QueueRemoval, SessionPromptAnswer, SessionPromptSentParams,
    SessionQueueMessageParams,
};

use super::{Daemon, DaemonError, PromptKey, SessionId};
use crate::{prompt::Prompt, session::TurnId};

/// What a message sent while a turn runs does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum During {
    /// The turn reads it, at its next model request.
    Steer,
    /// It waits for the turn's end.
    Wait,
}

/// What the daemon did with a prompt it took.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Prompted {
    /// Its turn began.
    Began(TurnId),
    /// It waits in the session's queue, under the turn it will start if no
    /// turn under way reads it first.
    Queued(TurnId),
}

impl Prompted {
    pub(super) fn from_wire(answer: &SessionPromptAnswer) -> Self {
        let turn = TurnId::from_wire(&answer.response.turn);
        if answer.queued {
            Self::Queued(turn)
        } else {
            Self::Began(turn)
        }
    }
}

/// What became of a message taken out of a session's queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unqueued {
    /// It left the queue and never runs.
    Removed,
    /// It had left the queue already: its turn began, the turn under way
    /// read it, or another client took it out.
    Gone,
}

impl Daemon {
    /// What became of the prompt named `key` in session `id`, sending
    /// nothing; `None` if the daemon knows none, as once it was taken out of
    /// the queue. It must name `prompt_retries`, as one that
    /// [`crate::DaemonInfo::keeps_steers`] does.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses, or the connection is gone.
    pub async fn prompt_known(
        &self,
        id: &SessionId,
        key: &PromptKey,
    ) -> Result<Option<Prompted>, DaemonError> {
        let params = SessionPromptSentParams::new(id.to_wire(), key.0.clone());
        let result = self
            .client
            .request::<methods::SessionPromptSent>(&params)
            .await?;
        Ok(result.answer.as_ref().map(Prompted::from_wire))
    }

    /// Read the whole message, including the quote carried by its queue listing.
    ///
    /// # Errors
    /// As for [`Self::read_queued`].
    pub async fn read_waiting(
        &self,
        id: &SessionId,
        message: &crate::QueuedMessage,
    ) -> Result<Prompt, DaemonError> {
        let mut prompt = self.read_queued(id, &message.turn).await?;
        prompt.about.clone_from(&message.about);
        Ok(prompt)
    }

    /// The message that waits as `turn` in session `id`'s queue, whole.
    ///
    /// # Errors
    ///
    /// Fails if it no longer waits, it has an attachment this app can't
    /// hold, or the connection is gone.
    pub async fn read_queued(&self, id: &SessionId, turn: &TurnId) -> Result<Prompt, DaemonError> {
        let params = SessionQueueMessageParams::new(id.to_wire(), turn.to_wire());
        let answer = self
            .client
            .request::<methods::SessionQueueRead>(&params)
            .await?;
        // A client may send a document as a text block of its own.
        let mut prompt = Prompt::default();
        for block in &answer.content {
            prompt.append(Prompt::from_wire(std::slice::from_ref(block)));
        }
        let attached = (answer.content.iter())
            .filter(|block| !matches!(block, ContentBlock::Text { .. }))
            .count();
        if prompt.attachments().len() < attached {
            return Err(DaemonError::Refused(
                "it has an attachment Rho UI can't edit".to_owned(),
            ));
        }
        Ok(prompt)
    }

    /// Asks running shells to move to the background for an already staged message.
    /// A shell that ended before the request arrived needs no further action.
    ///
    /// # Errors
    /// Fails if the daemon refuses or the connection is gone.
    pub async fn send_now(&self, id: &SessionId, turn: &TurnId) -> Result<(), DaemonError> {
        let params = SessionQueueMessageParams::new(id.to_wire(), turn.to_wire());
        self.client
            .request::<methods::SessionQueueSendNow>(&params)
            .await?;
        Ok(())
    }

    /// Takes the message that waits as `turn` out of session `id`'s queue.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses, or the connection is gone, when the
    /// message may or may not have left the queue.
    pub async fn remove_queued(
        &self,
        id: &SessionId,
        turn: &TurnId,
    ) -> Result<Unqueued, DaemonError> {
        let params = SessionQueueMessageParams::new(id.to_wire(), turn.to_wire());
        let answer = self
            .client
            .request::<methods::SessionQueueRemove>(&params)
            .await?;
        Ok(match answer.outcome {
            QueueRemoval::Removed => Unqueued::Removed,
            _ => Unqueued::Gone,
        })
    }
}
