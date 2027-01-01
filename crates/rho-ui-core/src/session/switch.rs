//! Switching a session's model, which may hand the conversation off: the
//! outgoing model summarizes it and the new one starts from that summary.
//! A person says yes first. [`Session::switch_to`] says whether to ask,
//! and [`crate::Daemon::switch_model`] sends only a [`ModelChange`] it or
//! [`HandoffAsk::confirm`] made. [`crate::Daemon::set_option`] still takes
//! a model, unasked, for a session just opened.

use super::{Entry, HandoffState, Session};
use crate::ModelRef;

/// What switching a session to a model takes, from [`Session::switch_to`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Switch {
    /// Nothing gets handed off: send it.
    Go(ModelChange),
    /// The switch hands the conversation off: ask the person, and send
    /// [`HandoffAsk::confirm`]'s change only if they say yes.
    Ask(HandoffAsk),
}

impl Switch {
    /// The change, for a switch the person already said yes to, such as
    /// Retry of a handoff that failed.
    pub fn agreed(self) -> ModelChange {
        match self {
            Self::Go(change) => change,
            Self::Ask(ask) => ask.confirm(),
        }
    }
}

/// A switch that hands the conversation off, for the person to confirm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandoffAsk {
    pub(super) from: ModelRef,
    pub(super) to: ModelRef,
    pub(super) after_turn: bool,
    pub(super) hides_tools: bool,
}

impl HandoffAsk {
    /// The model that writes the summary: the session's now.
    pub fn from(&self) -> &ModelRef {
        &self.from
    }

    /// The model the session switches to, which may run on another
    /// runtime.
    pub fn to(&self) -> &ModelRef {
        &self.to
    }

    /// Whether a turn is under way, so the handoff starts when it ends.
    pub fn after_turn(&self) -> bool {
        self.after_turn
    }

    /// Whether the chat shows tool calls that it won't after the switch: rho
    /// keeps an agent's prompts and replies, and not its calls.
    pub fn hides_tools(&self) -> bool {
        self.hides_tools
    }

    /// The change to send, now that the person said yes.
    pub fn confirm(self) -> ModelChange {
        ModelChange(self.to)
    }
}

/// A switch of a session's model, cleared to go to
/// [`crate::Daemon::switch_model`]. Only [`Session::switch_to`] and
/// [`HandoffAsk::confirm`] make one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelChange(pub(super) ModelRef);

impl ModelChange {
    /// The model it switches to.
    pub fn model(&self) -> &ModelRef {
        &self.0
    }

    pub(crate) fn into_model(self) -> ModelRef {
        self.0
    }
}

impl Session {
    /// What switching this session to `model` takes. It asks when the
    /// switch hands off: the session runs on rho's loop or `model` on
    /// another runtime than the session, `model` is another model, and a
    /// turn is under way or a prompt or reply came since the session's last
    /// handoff. Claude Code and Antigravity keep their own conversation when
    /// it changes to another model of theirs, and a session with
    /// nothing said, or only a handoff since, has nothing to summarize.
    /// The daemon hands off only when a reply follows; asking after a
    /// prompt that never got one is the one time this asks for nothing.
    pub fn switch_to(&self, model: ModelRef) -> Switch {
        let Some(from) = self.options().map(|options| options.model().current()) else {
            return Switch::Go(ModelChange(model));
        };
        let after_turn = self.state().is_busy();
        let hands_off = *from != model
            // An agent's own models all have its provider.
            && (self.engine().external().is_none() || from.provider() != model.provider())
            && (after_turn || self.said_since_handoff());
        if hands_off {
            Switch::Ask(HandoffAsk {
                from: from.clone(),
                to: model,
                after_turn,
                hides_tools: self.engine().external().is_some()
                    && self
                        .since_handoff()
                        .any(|entry| matches!(entry, Entry::Tool(_))),
            })
        } else {
            Switch::Go(ModelChange(model))
        }
    }

    /// Whether a prompt or any of a reply came after the latest handoff
    /// that finished, or at all without one.
    fn said_since_handoff(&self) -> bool {
        self.since_handoff().any(|entry| match entry {
            Entry::User(_)
            | Entry::Agent(_)
            | Entry::Thought(_)
            | Entry::Tool(_)
            | Entry::Wake(_) => true,
            Entry::Notice(_)
            | Entry::Compaction(_)
            | Entry::Handoff(_)
            | Entry::Surface(_)
            | Entry::Child(_) => false,
        })
    }

    /// What came after the latest handoff that finished, or all of it
    /// without one, newest first.
    fn since_handoff(&self) -> impl Iterator<Item = &Entry> {
        self.entries().iter().rev().take_while(|entry| {
            !matches!(
                entry,
                Entry::Handoff(handoff) if matches!(handoff.state, HandoffState::Done(_))
            )
        })
    }
}
