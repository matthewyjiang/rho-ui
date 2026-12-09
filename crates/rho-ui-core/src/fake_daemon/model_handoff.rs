//! Model changes that hand the conversation off, as rho's daemon does: a
//! change of a started session's model is a compaction (trigger `handoff`)
//! and, under its id, a `handoff` event naming the move, then the switch.
//!
//! rho hands off a model change of a session with a reply since its first
//! turn or its last handoff; the fake does once a test asks with
//! [`FakeDaemon::hand_off_model_changes`], so other tests keep their plain
//! switch. [`FakeDaemon::script_handoff`] says how the next one goes: it
//! fails, is refused before it starts, holds until
//! [`FakeDaemon::finish_handoff`] or a cancel, or moves the permission mode.
//!
//! As every change does, one sent while a turn runs waits for the turn to
//! end; once one of several completes, the rest find no reply since and
//! switch plainly. The configure that asked answers once the handoff ends:
//! with the session's options once it completed, else with an error, the
//! session on its model as it was. rho queues a prompt sent while a handoff runs;
//! the fake refuses it, so a test can't build an order rho never sends.
//! As rho's, a handoff's `handoff` event comes as it starts and again,
//! with [`HANDOFF_SUMMARY`], right before it completes. Like rho, it saves
//! the session once a handoff completes, so a reset replays the handoff as
//! its summarized `handoff` event and its compaction's end, and one that
//! failed or was cancelled only until the session next saves.

use rho_protocol::{
    methods::ModelRef, CompactionId, CompactionStatus, CompactionTrigger, ContextHandoff,
    ErrorCode, HandoffSide, PermissionMode as WireMode, PermissionModeChange, RpcError,
    SessionChange, SessionConfigureResponse, SessionEvent,
};
use tokio::sync::oneshot;

use super::{FakeDaemon, FakeSession, COMPACTED};
use crate::{PermissionMode, SessionId as UiSessionId};

/// The answer to the configure a handoff ends.
type Answer = Result<SessionConfigureResponse, RpcError>;

/// The summary every fake handoff that completes writes.
pub const HANDOFF_SUMMARY: &str = "## Original request\nMove `src/old.rs` to `src/new.rs`.\n\n\
     ## Exact next step\nRun the tests.";

/// How a fake session's next handoff goes, which
/// [`FakeDaemon::script_handoff`] sets. One that isn't scripted completes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NextHandoff {
    /// It fails as this says, leaving the session on its model.
    Fails(String),
    /// It is refused as this says before it starts, as rho refuses one
    /// while a compaction isn't saved: no compaction or `handoff` event.
    Refused(String),
    /// It starts, then waits for [`FakeDaemon::finish_handoff`], or for a
    /// cancel of the session, which cancels it.
    Holds,
    /// It completes and moves the permission mode to this one, stricter
    /// than the session's, as rho does when the runtime it hands off to
    /// can't run the session's.
    MovesMode(PermissionMode),
}

/// A fake session's model handoffs.
#[derive(Debug, Default)]
pub(super) struct ModelHandoffs {
    /// Whether its model changes hand off.
    on: bool,
    next: Option<NextHandoff>,
    /// How many it started, which names each one's compaction.
    started: u64,
    /// How many events the session had when its last handoff completed: a
    /// change hands off only with a reply after them.
    handed_off_at: usize,
    held: Option<Held>,
    /// Model changes sent while a turn ran, waiting for its end, oldest
    /// first, with the answers they wait on.
    waiting: Vec<(ModelRef, oneshot::Sender<Answer>)>,
}

/// A handoff that waits for [`FakeDaemon::finish_handoff`].
#[derive(Debug)]
struct Held {
    compaction: CompactionId,
    handoff: ContextHandoff,
    answer: oneshot::Sender<Answer>,
}

impl FakeSession {
    /// Whether changing its model to `model` hands off: it hands off model
    /// changes, `model` is another model, and a reply came since its first
    /// turn or its last handoff.
    pub(super) fn hands_off(&self, model: &ModelRef) -> bool {
        let replied = self.history[self.model_handoffs.handed_off_at..]
            .iter()
            .any(|sent| matches!(sent.event, SessionEvent::AgentMessageChunk { .. }));
        self.model_handoffs.on && *model != self.settings.model && replied
    }

    /// Hands the session off to `to` now, or once the turn under way ends;
    /// answers the configure that asked once the handoff ends.
    pub(super) fn hand_off(&mut self, to: ModelRef) -> oneshot::Receiver<Answer> {
        let (answer, answered) = oneshot::channel();
        if self.turn.is_some() {
            self.model_handoffs.waiting.push((to, answer));
        } else {
            self.run_handoff(to, answer);
        }
        answered
    }

    /// Runs the model changes sent while the turn that ended ran, oldest
    /// first: each to the model the session then runs on hands off, as
    /// [`Self::hands_off`] says. One left waiting by a held handoff panics.
    pub(super) fn run_waiting_handoffs(&mut self) {
        for (to, answer) in std::mem::take(&mut self.model_handoffs.waiting) {
            if self.hands_off(&to) {
                self.run_handoff(to, answer);
            } else {
                let change = SessionChange::Model {
                    model: to,
                    auth: None,
                    setup: false,
                };
                let _ = answer.send(self.configure(change));
            }
        }
    }

    /// Forgets where its last handoff left its events, for a branch whose
    /// history it swapped in.
    pub(super) fn forget_handoffs(&mut self) {
        self.model_handoffs.handed_off_at = 0;
    }

    /// Refuses a prompt while a handoff holds, which rho would queue.
    pub(super) fn refuse_prompt_in_handoff(&self) -> Result<(), RpcError> {
        if self.model_handoffs.held.is_some() {
            return Err(RpcError::new(
                ErrorCode::SessionBusy,
                "the fake daemon queues no prompt behind a held handoff; finish or cancel it first",
            ));
        }
        Ok(())
    }

    /// Runs a handoff to `to` as the next one goes, and answers `answer`
    /// once it ends.
    fn run_handoff(&mut self, to: ModelRef, answer: oneshot::Sender<Answer>) {
        assert!(
            self.model_handoffs.held.is_none(),
            "the fake daemon hands off once at a time: finish or cancel the held handoff first"
        );
        let next = self.model_handoffs.next.take();
        if let Some(NextHandoff::Refused(why)) = next {
            // The client may have gone.
            let _ = answer.send(Err(RpcError::new(ErrorCode::HandoffFailed, why)));
            return;
        }
        self.model_handoffs.started += 1;
        let compaction = CompactionId::new(format!("h-{}", self.model_handoffs.started));
        let mut handoff = ContextHandoff::new(
            HandoffSide::new(self.engine(), Some(self.settings.model.clone())),
            HandoffSide::new(self.engine(), Some(to)),
        );
        if let Some(NextHandoff::MovesMode(mode)) = &next {
            let (from, to) = (self.settings.mode, mode.to_wire());
            assert!(
                strictness(to) < strictness(from),
                "rho moves the mode only to a stricter one, not {from:?} to {to:?}"
            );
            handoff = handoff.with_permission_mode_change(PermissionModeChange::new(from, to));
        }
        self.publish(SessionEvent::Compaction {
            id: compaction.clone(),
            status: CompactionStatus::Started {
                trigger: Some(CompactionTrigger::Handoff),
            },
        });
        self.publish(SessionEvent::Handoff {
            compaction: compaction.clone(),
            handoff: Box::new(handoff.clone()),
        });
        match next {
            Some(NextHandoff::Fails(error)) => {
                let refusal = failure(&handoff, &error);
                self.publish(SessionEvent::Compaction {
                    id: compaction,
                    status: CompactionStatus::Failed { error },
                });
                // The client may have gone.
                let _ = answer.send(Err(refusal));
            }
            Some(NextHandoff::Holds) => {
                self.model_handoffs.held = Some(Held {
                    compaction,
                    handoff,
                    answer,
                });
            }
            Some(NextHandoff::Refused(_)) => unreachable!("a refused handoff never starts"),
            Some(NextHandoff::MovesMode(_)) | None => {
                let _ = answer.send(Ok(self.complete_handoff(compaction, &handoff)));
            }
        }
    }

    /// Completes handoff `compaction`, of `handoff`: the handoff again with
    /// its summary, the compaction's end, then the switch, which clients
    /// learn of as the session's options.
    fn complete_handoff(
        &mut self,
        compaction: CompactionId,
        handoff: &ContextHandoff,
    ) -> SessionConfigureResponse {
        self.publish(SessionEvent::Handoff {
            compaction: compaction.clone(),
            handoff: Box::new(handoff.clone().with_summary(HANDOFF_SUMMARY)),
        });
        self.publish(SessionEvent::Compaction {
            id: compaction,
            status: CompactionStatus::Completed { counts: COMPACTED },
        });
        if let Some(change) = handoff.permission_mode_change {
            self.settings.mode = change.to;
        }
        if let Some(model) = &handoff.to.model {
            self.switch_model(model.clone());
        }
        let options = self.settings.options();
        self.publish(SessionEvent::OptionsChanged {
            options: Box::new(options.clone()),
        });
        // rho saves the conversation the handoff left.
        self.save_and_mark();
        self.model_handoffs.handed_off_at = self.history.len();
        SessionConfigureResponse { options }
    }

    /// Cancels the held handoff, if any, as a cancel of the session does:
    /// the session stays on its model.
    pub(super) fn cancel_handoff(&mut self) {
        let Some(Held {
            compaction,
            handoff,
            answer,
        }) = self.model_handoffs.held.take()
        else {
            return;
        };
        self.publish(SessionEvent::Compaction {
            id: compaction,
            status: CompactionStatus::Cancelled,
        });
        let _ = answer.send(Err(failure(&handoff, "cancelled")));
    }

    /// Whether compaction `id` completed, as a handoff rho saves did.
    pub(super) fn completed(&self, id: &CompactionId) -> bool {
        self.history.iter().any(|sent| {
            matches!(&sent.event, SessionEvent::Compaction {
                id: ended,
                status: CompactionStatus::Completed { .. },
            } if ended == id)
        })
    }
}

/// Where `mode` ranks from strictest, 0, to bypass, the loosest, as rho
/// ranks the modes a handoff may move between.
fn strictness(mode: WireMode) -> u8 {
    match mode {
        WireMode::Plan => 0,
        WireMode::Supervised => 1,
        WireMode::AllowEdits => 2,
        WireMode::Auto => 3,
        _ => 4,
    }
}

/// The error the configure that asked for `handoff` answers with when it
/// ends as `why` says, without the switch.
fn failure(handoff: &ContextHandoff, why: &str) -> RpcError {
    let to = handoff.to.model.as_ref().map_or("", |to| to.model.as_str());
    RpcError::new(
        ErrorCode::HandoffFailed,
        format!("could not hand off to {to}: {why}"),
    )
}

impl FakeDaemon {
    /// Makes `session`'s model changes hand off from then on, as rho's do
    /// once a session has a conversation.
    ///
    /// # Panics
    ///
    /// If the fake daemon has no session `session`.
    pub fn hand_off_model_changes(&self, session: &UiSessionId) {
        self.service.lock().session_mut(session).model_handoffs.on = true;
    }

    /// Makes `session`'s next handoff go as `next` says.
    ///
    /// # Panics
    ///
    /// If the fake daemon has no session `session`.
    pub fn script_handoff(&self, session: &UiSessionId, next: NextHandoff) {
        self.service.lock().session_mut(session).model_handoffs.next = Some(next);
    }

    /// Completes the handoff [`NextHandoff::Holds`] held, and answers the
    /// configure that asked for it.
    ///
    /// # Panics
    ///
    /// If `session` holds no handoff.
    pub fn finish_handoff(&self, session: &UiSessionId) {
        let mut state = self.service.lock();
        let fake = state.session_mut(session);
        let Held {
            compaction,
            handoff,
            answer,
        } = fake
            .model_handoffs
            .held
            .take()
            .unwrap_or_else(|| panic!("{session} holds no handoff"));
        let _ = answer.send(Ok(fake.complete_handoff(compaction, &handoff)));
    }
}
