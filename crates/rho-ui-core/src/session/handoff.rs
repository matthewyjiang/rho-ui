//! Context handoffs, as a transcript and a conversation tree show them: a
//! compaction that keeps nothing provider-native and moves the session onto
//! another model or runtime, so the next one starts from a summary it can
//! read.
//!
//! The daemon sends a handoff as a compaction (`SessionEvent::Compaction`,
//! trigger `handoff`) and, under the compaction's id, what it moves between
//! (`SessionEvent::Handoff`): live right after the compaction starts, and
//! again with the summary right before it completes; in a replay, once,
//! with the summary, right before a saved one's end. [`super::Session`]
//! keeps them as one [`Handoff`] entry, the latest `handoff` event's,
//! running until its compaction ends.

use rho_protocol::{CompactionId, SessionEvent};

use super::{ending::Start, Arrival, Compaction, Entry, Session};
use crate::{ModelRef, PermissionMode, Runtime};

/// What a handoff moves a session between, the permission mode it changes
/// to make the move, and the summary the next side starts from. A
/// transcript's [`Handoff`] and a tree's handoff row
/// ([`crate::TreeRow::handoff`]) carry the same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandoffMove {
    /// What ran the session's turns before it.
    pub from: HandoffSide,
    /// What runs them after it: the same as `from` for a handoff that
    /// keeps the model and only starts over from a summary.
    pub to: HandoffSide,
    /// How the permission mode moved because `to`'s runtime can't run the
    /// session's: rho moves it only ever to a stricter one. `None` when it
    /// stayed, or when either mode is one this rho-ui doesn't know.
    pub mode_change: Option<PermissionModeChange>,
    /// The summary `to` starts from, in Markdown, once it is written: a
    /// running handoff has none, nor one from a daemon that predates it.
    pub summary: Option<String>,
}

impl HandoffMove {
    pub(crate) fn from_wire(handoff: &rho_protocol::ContextHandoff) -> Self {
        Self {
            from: HandoffSide::from_wire(&handoff.from),
            to: HandoffSide::from_wire(&handoff.to),
            mode_change: handoff.permission_mode_change.and_then(|change| {
                Some(PermissionModeChange {
                    from: PermissionMode::from_wire(change.from)?,
                    to: PermissionMode::from_wire(change.to)?,
                })
            }),
            summary: handoff.summary.clone(),
        }
    }
}

/// One side of a [`HandoffMove`]: a runtime and the model it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandoffSide {
    /// `None` for a runtime a newer daemon added.
    pub runtime: Option<Runtime>,
    /// `None` when another runtime's agent runs on its own default model,
    /// which rho doesn't know.
    pub model: Option<ModelRef>,
}

impl HandoffSide {
    fn from_wire(side: &rho_protocol::HandoffSide) -> Self {
        Self {
            runtime: Runtime::from_wire(side.runtime),
            model: side.model.as_ref().map(ModelRef::from_wire),
        }
    }
}

/// The permission mode a handoff moved the session from, and the stricter
/// one it moved it to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PermissionModeChange {
    /// The session's mode, which `to`'s runtime can't run.
    pub from: PermissionMode,
    /// The closest stricter mode it can.
    pub to: PermissionMode,
}

/// A handoff in the transcript, live or replayed: what it moves the
/// session between, and how far it got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handoff {
    /// What it moves the session between.
    pub moves: HandoffMove,
    /// How far it got.
    pub state: HandoffState,
    /// The compaction it is, whose status ends it.
    compaction: CompactionId,
}

/// Which handoff of a session, as [`Session::running_handoff`] names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandoffId(CompactionId);

/// How far a [`Handoff`] got. One that was cancelled, or ended as a newer
/// daemon says, leaves no entry: the session stays as it was, as after any
/// cancelled compaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandoffState {
    /// The summary is being written. The session still runs on `from`.
    Running,
    /// It finished: the session runs on `to`, which reads the conversation
    /// before it only as a summary, of the context's size before and after.
    Done(Compaction),
    /// It failed, as the daemon says why. The session stays on `from`, its
    /// permission mode and history as they were. rho saves no failed
    /// handoff, so a replay of saved turns doesn't show it.
    Failed(String),
}

impl Session {
    /// The handoff whose summary is being written, if any. A model change's
    /// runs in no turn: a [`crate::Daemon::cancel`] that names none stops it.
    pub fn running_handoff(&self) -> Option<HandoffId> {
        let latest = self.entries.iter().rev().find_map(|entry| match entry {
            Entry::Handoff(handoff) => Some(handoff),
            _ => None,
        })?;
        (latest.state == HandoffState::Running).then(|| HandoffId(latest.compaction.clone()))
    }

    /// Puts the handoff a `handoff` event names in the transcript, running
    /// until its compaction ends, and returns its index. Sent again for a
    /// handoff already there, as with its summary, it replaces what that
    /// one moves. One that `arrival` says is live, that stays on its model
    /// and that comes in a turn its prompt opened is `/handoff`'s, as rho
    /// hands off to another model for a switch or before a turn: its turn's
    /// reply only says again what the handoff did, so is left out, as a
    /// `/compact` turn's is. One that rho makes of a quiet session is in no
    /// turn, though a turn that waits for it may say first that it runs.
    pub(super) fn track_handoff(&mut self, event: SessionEvent, arrival: Arrival) -> Option<usize> {
        // The caller matched the variant; this keeps its arm on one line.
        let SessionEvent::Handoff {
            compaction,
            handoff,
        } = event
        else {
            return None;
        };
        let moves = HandoffMove::from_wire(&handoff);
        if let Some(ix) = self.handoff_of(&compaction) {
            if let Entry::Handoff(shown) = &mut self.entries[ix] {
                shown.moves = moves;
            }
            return Some(ix);
        }
        let in_turn = matches!(self.start, Start::Opened { .. });
        if arrival.live().is_some() && in_turn && moves.from == moves.to {
            self.turn.compacts = true;
        }
        self.compacts_between_turns();
        self.entries.push(Entry::Handoff(Handoff {
            moves,
            state: HandoffState::Running,
            compaction,
        }));
        Some(self.entries.len() - 1)
    }

    /// The index of the handoff that compaction `compaction` is, if any.
    pub(super) fn handoff_of(&self, compaction: &CompactionId) -> Option<usize> {
        self.entries.iter().rposition(
            |entry| matches!(entry, Entry::Handoff(handoff) if handoff.compaction == *compaction),
        )
    }

    /// Ends handoff `ix` as its compaction's `status`, one that ends it,
    /// says, and returns its index if it stays: a cancelled one goes, as
    /// [`Session::take_removed`] then says.
    pub(super) fn end_handoff(
        &mut self,
        ix: usize,
        status: &rho_protocol::CompactionStatus,
    ) -> Option<usize> {
        use rho_protocol::CompactionStatus as Status;
        let state = match status {
            Status::Completed { counts } => HandoffState::Done(Compaction::from_wire(counts)),
            Status::Failed { error } => HandoffState::Failed(error.clone()),
            // Every status but `started` ends it; one a newer daemon sends
            // leaves the session as it was, as a cancel does.
            _ => {
                self.entries.remove(ix);
                self.unshift_entries(ix);
                return None;
            }
        };
        if let Entry::Handoff(handoff) = &mut self.entries[ix] {
            handoff.state = state;
        }
        Some(ix)
    }
}
