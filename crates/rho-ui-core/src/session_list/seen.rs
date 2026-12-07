//! Which sessions are Done: what their daemons say
//! ([`SessionSeen::ended_unseen`]), less those this client told its daemon
//! the user saw, from the telling until the daemon's word moves on.

use std::collections::HashMap;

use crate::{MachineId, SessionKey, SessionSeen};

/// Each session's [`SessionSeen`] as its daemon last said, and the turn
/// end this client told the daemon the user saw, for each session it did.
#[derive(Debug, Default)]
pub(super) struct Seen {
    /// The daemons' word, as their jobs last said it, never edited here.
    daemon: HashMap<SessionKey, SessionSeen>,
    /// Each session the client told its daemon was seen, by the turn end it
    /// saw. It holds while the daemon still says that turn's end unseen,
    /// as until its answer arrives with the jobs.
    told: HashMap<SessionKey, u64>,
}

impl Seen {
    /// Whether session `id` is Done.
    pub(super) fn is_done(&self, id: &SessionKey) -> bool {
        self.daemon.get(id).is_some_and(|seen| {
            seen.ended_unseen() && seen.turn_ended_at_ms != self.told.get(id).copied()
        })
    }

    /// Replaces what `machine`'s daemon says. Returns whether that changed.
    pub(super) fn set(
        &mut self,
        machine: &MachineId,
        seen: HashMap<SessionKey, SessionSeen>,
    ) -> bool {
        let before = self
            .daemon
            .keys()
            .filter(|id| id.machine == *machine)
            .count();
        if before == seen.len()
            && seen
                .iter()
                .all(|(id, new)| self.daemon.get(id) == Some(new))
        {
            return false;
        }
        self.daemon.retain(|id, _| id.machine != *machine);
        self.daemon.extend(seen);
        let daemon = &self.daemon;
        self.told.retain(|id, ended| {
            daemon
                .get(id)
                .is_some_and(|seen| seen.ended_unseen() && seen.turn_ended_at_ms == Some(*ended))
        });
        true
    }

    /// Notes that the client tells session `id`'s daemon the user saw it,
    /// if it is Done. Returns whether it was.
    pub(super) fn tell(&mut self, id: &SessionKey) -> bool {
        if !self.is_done(id) {
            return false;
        }
        let ended = self.daemon.get(id).and_then(|seen| seen.turn_ended_at_ms);
        if let Some(ended) = ended {
            self.told.insert(id.clone(), ended);
        }
        true
    }

    /// Forgets telling session `id`'s daemon, which didn't hear.
    pub(super) fn untell(&mut self, id: &SessionKey) {
        self.told.remove(id);
    }

    /// Forgets session `id`.
    pub(super) fn remove(&mut self, id: &SessionKey) {
        self.daemon.remove(id);
        self.told.remove(id);
    }

    /// Forgets every session of `machine`.
    pub(super) fn remove_machine(&mut self, machine: &MachineId) {
        self.daemon.retain(|id, _| id.machine != *machine);
        self.told.retain(|id, _| id.machine != *machine);
    }
}
