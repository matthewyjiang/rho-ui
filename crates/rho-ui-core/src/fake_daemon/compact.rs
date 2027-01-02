//! The prompt "/compact", as rho's daemon runs it: a turn that compacts
//! the context from [`COMPACTED`]'s before to its after, then answers
//! saying so.

use rho_protocol::{
    AnswerStop, CompactionCounts, CompactionId, CompactionStatus, CompactionTrigger, JobState,
    MessageId, SessionEvent,
};

use super::{FakeSession, Turn, COMPACTED};

impl FakeSession {
    /// Runs the turn of the prompt "/compact" as rho does: the compaction,
    /// then a reply that says again what it did, a command's answer. As
    /// rho's, its prompt and reply are saved in no row, so once the turn
    /// ends a reset replays the compaction alone.
    pub(super) fn compact(&mut self, turn: Turn, echo: SessionEvent) {
        let compaction = CompactionId::new(format!("c-{}", turn.id));
        let SessionEvent::UserMessage { message, .. } = &echo else {
            unreachable!("a prompt's echo is its user message: {echo:?}");
        };
        self.unreplayed.push(message.clone());
        let reply_id = format!("m-{}", turn.id);
        self.turn = Some(turn);
        self.state(JobState::Running);
        self.publish(echo);
        self.publish(SessionEvent::Compaction {
            id: compaction.clone(),
            status: CompactionStatus::Started {
                trigger: Some(CompactionTrigger::Command),
                handoff: None,
            },
        });
        self.publish(SessionEvent::Compaction {
            id: compaction,
            status: CompactionStatus::Completed {
                counts: COMPACTED,
                handoff: None,
            },
        });
        let CompactionCounts {
            previous_messages,
            current_messages,
            previous_tokens,
            current_tokens,
            ..
        } = COMPACTED;
        let reply = format!(
            "context compacted: {previous_messages} → {current_messages} messages, \
             {previous_tokens} → {current_tokens} tokens"
        );
        self.unreplayed.push(MessageId::new(&reply_id));
        self.say(&reply_id, &reply);
        self.answered(&reply, AnswerStop::Command);
    }
}
