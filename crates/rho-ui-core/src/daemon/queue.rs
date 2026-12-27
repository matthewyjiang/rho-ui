//! Requests about the messages that wait in a session's queue
//! ([`crate::MessageQueue`]).

use rho_protocol::{
    methods, ContentBlock, QueueRemoval, SessionPromptAnswer, SessionQueueMessageParams,
};

use super::{Daemon, DaemonError, SessionId};
use crate::{prompt::Prompt, session::TurnId};

/// What the daemon did with a prompt it took.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Prompted {
    /// Its turn began.
    Began(TurnId),
    /// It waits in the session's queue, under the turn it will start.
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
    /// It had left the queue already: its turn began, or another client
    /// took it out.
    Gone,
}

impl Daemon {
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
