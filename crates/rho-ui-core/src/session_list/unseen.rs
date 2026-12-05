//! Sessions whose turn finished since they were last on screen, which the
//! list says Done until they are opened. [`super::SessionList`] decides when
//! a session joins or leaves; the app keeps the set between runs, so it
//! hands the list the set it kept and saves each change the list reports.

use std::collections::BTreeSet;

use crate::SessionKey;

/// A change to the sessions held Done, for the app to save.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnseenChange {
    /// The session's turn finished while it was not on screen.
    Added(SessionKey),
    /// The session was seen, works again, or is gone.
    Removed(SessionKey),
}

/// The sessions held Done, and the changes to them the app hasn't taken.
#[derive(Debug, Default)]
pub(super) struct Unseen {
    keys: BTreeSet<SessionKey>,
    changes: Vec<UnseenChange>,
}

impl Unseen {
    /// Holds `keys` Done, as the app kept them; no change to save yet.
    pub(super) fn new(keys: Vec<SessionKey>) -> Self {
        Self {
            keys: keys.into_iter().collect(),
            changes: Vec::new(),
        }
    }

    pub(super) fn contains(&self, id: &SessionKey) -> bool {
        self.keys.contains(id)
    }

    /// Adds `id`, noting the change if it is new.
    pub(super) fn insert(&mut self, id: &SessionKey) {
        if self.keys.insert(id.clone()) {
            self.changes.push(UnseenChange::Added(id.clone()));
        }
    }

    /// Removes `id`, noting the change. Returns whether it was there.
    pub(super) fn remove(&mut self, id: &SessionKey) -> bool {
        let removed = self.keys.remove(id);
        if removed {
            self.changes.push(UnseenChange::Removed(id.clone()));
        }
        removed
    }

    /// The changes since the last call, oldest first.
    pub(super) fn take_changes(&mut self) -> Vec<UnseenChange> {
        std::mem::take(&mut self.changes)
    }
}
