//! How each saved turn ended, which a replay and a page of history tell with
//! `past_turn_end`, as rho does since 3.33: after the turn's last saved row,
//! in that row's entry.

use rho_protocol::{
    AnswerStop, JobState, MessageKind, PastEnd as End, Seq, SessionEvent, StreamEvent, TurnError,
    TurnErrorKind, TurnOutcome,
};

use super::{event_time, FakeSession, Replayed, Turn};

/// The end of a saved turn.
#[derive(Clone, Debug)]
pub(super) struct PastEnd {
    /// How many events the session had once the turn was saved.
    saved: usize,
    event: SessionEvent,
}

/// `history`, the events a replay shows with their places in the session's,
/// and after each turn's how it ended.
pub(super) fn told(
    history: impl Iterator<Item = (usize, StreamEvent)>,
    ends: &[PastEnd],
) -> Vec<StreamEvent> {
    let mut told: Vec<StreamEvent> = Vec::new();
    let mut ends = ends.iter().peekable();
    let tell = |told: &mut Vec<StreamEvent>, end: &PastEnd| {
        let mut sent = StreamEvent::new(Seq(0), end.event.clone());
        sent.at = told.last().and_then(|row| row.at);
        told.push(sent);
    };
    for (ix, sent) in history {
        while let Some(end) = ends.next_if(|end| end.saved <= ix) {
            tell(&mut told, end);
        }
        told.push(sent);
    }
    for end in ends {
        tell(&mut told, end);
    }
    told
}

impl FakeSession {
    /// Ends the running turn as failed, for `reason`.
    pub(super) fn failed(&mut self, reason: &str) {
        let error = TurnError {
            kind: TurnErrorKind::Other,
            message: reason.to_owned(),
        };
        self.end_turn(TurnOutcome::Failed { error }, JobState::Failed);
    }

    /// Saves `turn`, which ended with `outcome`, and marks the next event. A
    /// turn that saved no message leaves no end, as a `/compact`, which
    /// saves its compaction alone.
    pub(super) fn save_turn(&mut self, turn: &Turn, outcome: &TurnOutcome) {
        self.save_and_mark();
        let began = self.history.iter().position(|sent| {
            matches!(&sent.event, SessionEvent::State { turn: Some(id), .. } if *id == turn.id)
        });
        let events = &self.history[began.unwrap_or_default()..];
        let is_message = |event: &SessionEvent| {
            matches!(
                event,
                SessionEvent::UserMessage { .. }
                    | SessionEvent::MessageEnded {
                        kind: MessageKind::Agent,
                        ..
                    }
                    | SessionEvent::ToolCall(_)
            )
        };
        if !(events.iter())
            .any(|sent| is_message(&sent.event) && self.replayed(sent) == Replayed::Always)
        {
            return;
        }
        let error = match outcome {
            TurnOutcome::Failed { error } => Some(error.clone()),
            _ => None,
        };
        let end = match outcome {
            TurnOutcome::Answered { stop, .. } => match stop {
                AnswerStop::Refusal => End::Refused,
                AnswerStop::MaxTokens => End::TokenLimit,
                _ => End::Answered,
            },
            TurnOutcome::MaxSteps { .. } => End::StepLimit,
            TurnOutcome::Cancelled => End::Stopped,
            TurnOutcome::TimedOut { .. } => End::TimedOut,
            _ => End::Failed,
        };
        // rho sends the turn's first event as it says that it runs, which is
        // a tick apart by the fake's clock.
        let first = (events.iter()).find(|sent| !matches!(sent.event, SessionEvent::State { .. }));
        let began = first.and_then(|sent| sent.at);
        let ran = began.map(|began| event_time(self.live_seq + 1).saturating_sub(began));
        self.past_ends.push(PastEnd {
            saved: self.saved_events,
            event: SessionEvent::PastTurnEnd {
                end,
                duration_ms: ran,
                error,
            },
        });
    }
}
