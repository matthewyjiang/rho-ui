//! The children a session's calls start: a subagent an `agent` call runs,
//! and a session a `sessions` call names first, as `new` starts one. Each
//! shows as a card after its call ([`Entry::Child`]). A subagent's result,
//! which rho delivers later as a card, joins its child's card instead of
//! showing apart.
//!
//! rho's [`rho_protocol::SessionRef`] doesn't say whether the call started
//! the session it names, so the first call naming any session places a
//! card, and a view shows it only for a session it knows this one started.
//! A `started` mark there would let only those be placed.

use rho_protocol::display::NotificationSubject;

use super::{Entry, Notice, NoticeTone, Session};
use crate::SessionId;

/// What a call links to, as rho names it once the call finished.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallLink {
    /// The subagent an `agent` call runs: its run, and its own session,
    /// when the daemon knew it.
    Subagent {
        /// The run, as the session's background work names it.
        run: String,
        /// Its own session; none from a daemon before 3.10 for a run on
        /// Claude Code or Antigravity.
        session: Option<SessionId>,
    },
    /// The one session a `sessions` call named or started.
    Session(SessionId),
}

impl CallLink {
    /// The session it names, if any.
    pub fn session(&self) -> Option<&SessionId> {
        match self {
            Self::Subagent { session, .. } => session.as_ref(),
            Self::Session(session) => Some(session),
        }
    }

    /// Whether `other` names the same child: the same run, or the same
    /// session.
    fn same_child(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Subagent { run: a, .. }, Self::Subagent { run: b, .. }) => a == b,
            (Self::Session(a), Self::Session(b)) => a == b,
            _ => false,
        }
    }
}

/// A child a call started, as its card in the parent's transcript shows
/// it. What the child is doing now comes from the job list; this holds
/// what the transcript knows: the call, the link, and a subagent's result
/// once it returned.
#[derive(Clone, Debug, PartialEq)]
pub struct ChildCall {
    link: CallLink,
    label: String,
    result: Option<ChildResult>,
}

impl ChildCall {
    /// The call that started it, in one line ([`super::ToolCall::label`]),
    /// to title it while nothing else does.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// What the call links to.
    pub fn link(&self) -> &CallLink {
        &self.link
    }

    /// Whether it is a subagent, whose result returns into its parent's
    /// turn; else a session the parent named, kept on its own.
    pub fn is_subagent(&self) -> bool {
        matches!(self.link, CallLink::Subagent { .. })
    }

    /// What a subagent returned, once its result came.
    pub fn result(&self) -> Option<&ChildResult> {
        self.result.as_ref()
    }
}

/// What a subagent returned, from the card that delivered it.
#[derive(Clone, Debug, PartialEq)]
pub struct ChildResult {
    /// What it returned, in Markdown, if anything.
    pub text: Option<String>,
    /// How the card read: a failed run's reads as an error.
    pub tone: NoticeTone,
}

impl Session {
    /// Places a card for the child a call links, `label` in one line, after
    /// it, unless one shows that child already: a lead prompts and waits on
    /// the same worker many times, and its first call names it.
    pub(super) fn place_child(&mut self, link: CallLink, label: String) {
        let placed = self
            .entries
            .iter()
            .any(|entry| matches!(entry, Entry::Child(child) if child.link.same_child(&link)));
        if !placed {
            self.entries.push(Entry::Child(ChildCall {
                link,
                label,
                result: None,
            }));
        }
    }

    /// Joins `card`, a result rho delivered, to the card of the subagent it
    /// is about, which then shows it: the card stays in the transcript, as
    /// it opens the turn that reads it, but draws nothing of its own.
    pub(super) fn absorb_result(&mut self, card: &mut Notice) {
        let Some(NotificationSubject::Subagent { run, .. }) = card.subject() else {
            return;
        };
        let child = self.entries.iter_mut().rev().find_map(|entry| match entry {
            Entry::Child(child)
                if matches!(&child.link, CallLink::Subagent { run: ran, .. } if ran == run) =>
            {
                Some(child)
            }
            _ => None,
        });
        if let Some(child) = child {
            child.result = Some(ChildResult {
                text: card.description().map(str::to_owned),
                tone: card.tone(),
            });
            card.absorbed = true;
        }
    }
}
