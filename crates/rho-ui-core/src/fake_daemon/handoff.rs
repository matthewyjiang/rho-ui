//! What a fake session needs to hand its reasoning over to another model
//! as rho does: the model that wrote its reasoning blocks, which the
//! provider-context report leaves out while the session runs on another;
//! how its next `/compact` goes; and `model_after_compaction`, which waits
//! for the session's turn and switches only after a `/compact` that
//! shortened the conversation.

use rho_protocol::{
    methods::ModelRef, AnswerStop, CompactionCounts, CompactionId, CompactionStatus, MessageId,
    ProviderContextBlockId, RpcError, SessionConfigureResponse, SessionEvent,
    SessionProviderContextReport,
};
use tokio::sync::oneshot;

use super::{FakeDaemon, FakeSession, COMPACTED};
use crate::SessionId as UiSessionId;

/// How many reasoning blocks [`FakeDaemon::reason_with`] gives a session.
const BLOCKS: u64 = 3;

/// What a `/compact` that removes nothing reports.
const UNSHORTENED: CompactionCounts = CompactionCounts {
    current_messages: COMPACTED.previous_messages,
    current_tokens: COMPACTED.previous_tokens,
    ..COMPACTED
};

/// The answer to `model_after_compaction`.
type Answer = Result<SessionConfigureResponse, RpcError>;

/// A fake session's part in a handoff.
#[derive(Debug, Default)]
pub(super) struct Handoff {
    /// The model that wrote the conversation's reasoning blocks, until a
    /// `/compact` summarizes them.
    writer: Option<ModelRef>,
    /// How many times a model wrote them: each time's blocks are new, with
    /// ids of their own.
    writes: u64,
    /// Whether its `/compact`s remove nothing.
    keeps_all: bool,
    /// Whether its next `/compact` waits, compacting, for
    /// [`FakeDaemon::finish_compaction`].
    hold: bool,
    /// The compaction that waits so.
    held: Option<CompactionId>,
    /// Whether the last prompted turn is a `/compact` that shortened the
    /// conversation.
    compacted_prompt: bool,
    /// `model_after_compaction`s sent while a turn ran, waiting for its end.
    waiting: Vec<(ModelRef, oneshot::Sender<Answer>)>,
}

impl FakeSession {
    /// A prompt started a turn: a later `model_after_compaction` waits on
    /// this one.
    pub(super) fn prompted_for_handoff(&mut self) {
        self.handoff.compacted_prompt = false;
    }

    /// Whether the `/compact` turn under way waits, its compaction
    /// `compaction` started, for [`FakeDaemon::finish_compaction`].
    pub(super) fn holds_compaction(&mut self, compaction: &CompactionId) -> bool {
        if std::mem::take(&mut self.handoff.hold) {
            self.handoff.held = Some(compaction.clone());
        }
        self.handoff.held.is_some()
    }

    /// Ends compaction `compaction` of the `/compact` turn under way, and
    /// answers as rho does, saying again what it did.
    pub(super) fn finish_compact(&mut self, compaction: CompactionId) {
        let counts = if self.handoff.keeps_all {
            UNSHORTENED
        } else {
            COMPACTED
        };
        let shortened = counts.current_messages < counts.previous_messages;
        self.handoff.compacted_prompt = shortened;
        if shortened {
            self.handoff.writer = None;
        }
        self.publish(SessionEvent::Compaction {
            id: compaction,
            status: CompactionStatus::Completed { counts },
        });
        let CompactionCounts {
            previous_messages,
            current_messages,
            previous_tokens,
            current_tokens,
            ..
        } = counts;
        let reply = format!(
            "context compacted: {previous_messages} → {current_messages} messages, \
             {previous_tokens} → {current_tokens} tokens"
        );
        let turn = self
            .turn
            .as_ref()
            .map(|turn| turn.id.clone())
            .expect("a /compact compacts in its turn");
        let message = format!("m-{turn}");
        self.unreplayed.push(MessageId::new(&message));
        self.say(&message, &reply);
        self.answered(&reply, AnswerStop::Command);
    }

    /// Cancels the compaction held for the turn being cancelled.
    pub(super) fn cancel_compaction(&mut self) {
        if let Some(compaction) = self.handoff.held.take() {
            self.publish(SessionEvent::Compaction {
                id: compaction,
                status: CompactionStatus::Cancelled,
            });
        }
    }

    /// Answers `model_after_compaction` to `model` now, or, while a turn
    /// runs, once it ends, as rho does.
    pub(super) fn model_after_compaction(&mut self, model: ModelRef) -> oneshot::Receiver<Answer> {
        let (answer, answered) = oneshot::channel();
        if self.turn.is_some() {
            self.handoff.waiting.push((model, answer));
        } else {
            // The client may have gone.
            let _ = answer.send(Ok(self.switch_after_compaction(model)));
        }
        answered
    }

    /// Answers the `model_after_compaction`s held for the turn that ended.
    pub(super) fn apply_held_handoffs(&mut self) {
        for (model, answer) in std::mem::take(&mut self.handoff.waiting) {
            let _ = answer.send(Ok(self.switch_after_compaction(model)));
        }
    }

    /// Switches to `model` if the last prompted turn compacted; answers
    /// with the session's options either way.
    fn switch_after_compaction(&mut self, model: ModelRef) -> SessionConfigureResponse {
        if self.handoff.compacted_prompt {
            self.settings.model = model;
            self.publish(SessionEvent::OptionsChanged {
                options: Box::new(self.settings.options()),
            });
        }
        SessionConfigureResponse {
            options: self.settings.options(),
        }
    }

    /// The provider-context report, once a model wrote reasoning blocks in
    /// the conversation: they are left out while the session runs on
    /// another model.
    pub(super) fn handoff_report(&self) -> Option<SessionProviderContextReport> {
        let writer = self.handoff.writer.clone()?;
        let target = self.settings.model.clone();
        if writer == target {
            return Some(SessionProviderContextReport {
                target,
                omitted_blocks: 0,
                omitted_kinds: Vec::new(),
                omitted_block_ids: Vec::new(),
                source: None,
                can_compact: false,
                source_selectable: false,
            });
        }
        Some(SessionProviderContextReport {
            target,
            omitted_blocks: BLOCKS,
            omitted_kinds: vec!["reasoning".to_owned()],
            omitted_block_ids: (0..BLOCKS)
                .map(|block| ProviderContextBlockId(self.handoff.writes * 10 + block))
                .collect(),
            source: Some(writer),
            can_compact: true,
            source_selectable: true,
        })
    }
}

impl FakeDaemon {
    /// Gives `session`'s conversation three new reasoning blocks `writer`,
    /// a provider and model, wrote: its provider-context report leaves them
    /// out while it runs on another model, until a `/compact` shortens the
    /// conversation.
    ///
    /// # Panics
    ///
    /// If the fake daemon has no session `session`.
    pub fn reason_with(&self, session: &UiSessionId, writer: (&str, &str)) {
        let (provider, model) = writer;
        self.with_handoff(session, |handoff| {
            handoff.writes += 1;
            handoff.writer = Some(ModelRef {
                provider: provider.to_owned(),
                model: model.to_owned(),
            });
        });
    }

    /// Makes `session`'s `/compact`s remove nothing from then on, as when
    /// the conversation is too short to.
    ///
    /// # Panics
    ///
    /// If the fake daemon has no session `session`.
    pub fn compact_without_shortening(&self, session: &UiSessionId) {
        self.with_handoff(session, |handoff| handoff.keeps_all = true);
    }

    /// Makes `session`'s next `/compact` start compacting and wait for
    /// [`Self::finish_compaction`], or a cancel.
    ///
    /// # Panics
    ///
    /// If the fake daemon has no session `session`.
    pub fn hold_compaction(&self, session: &UiSessionId) {
        self.with_handoff(session, |handoff| handoff.hold = true);
    }

    /// Finishes the compaction [`Self::hold_compaction`] held, and its turn.
    ///
    /// # Panics
    ///
    /// If `session` holds no compaction.
    pub fn finish_compaction(&self, session: &UiSessionId) {
        let mut state = self.service.lock();
        let fake = state
            .sessions
            .get_mut(session.as_str())
            .unwrap_or_else(|| panic!("the fake daemon has no session {session}"));
        let compaction = fake
            .handoff
            .held
            .take()
            .unwrap_or_else(|| panic!("{session} holds no compaction"));
        fake.finish_compact(compaction);
    }

    fn with_handoff(&self, session: &UiSessionId, change: impl FnOnce(&mut Handoff)) {
        let mut state = self.service.lock();
        let fake = state
            .sessions
            .get_mut(session.as_str())
            .unwrap_or_else(|| panic!("the fake daemon has no session {session}"));
        change(&mut fake.handoff);
    }
}
