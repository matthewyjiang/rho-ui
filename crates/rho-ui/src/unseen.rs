//! Sessions whose turn finished since they were last on screen, which the
//! sidebar marks Done until they are opened. rho-ui-core's
//! [`SessionList`](rho_ui_core::session_list::SessionList) decides when a
//! session joins or leaves; this keeps the set in the state database's
//! `unseen` table (see [`StateDb`]), so Done outlives a restart.

use rho_ui_core::{session_list::UnseenChange, SessionId};

use crate::{
    machines::{MachineId, SessionKey},
    store::StateDb,
};

#[derive(Debug)]
pub(crate) struct Unseen {
    db: StateDb,
}

impl Unseen {
    pub(crate) fn load(db: &StateDb) -> Self {
        Self { db: db.clone() }
    }

    /// The sessions saved as Done, for the list to start from.
    pub(crate) fn keys(&self) -> Vec<SessionKey> {
        self.db
            .query("SELECT machine, session_id FROM unseen", [], |row| {
                let machine = MachineId::from(row.get::<_, String>(0)?.as_str());
                let id = SessionId::from(row.get::<_, String>(1)?.as_str());
                Ok(SessionKey::new(machine, id))
            })
    }

    /// Saves what the list changed, in order.
    pub(crate) fn save(&self, changes: Vec<UnseenChange>) {
        for change in changes {
            match change {
                UnseenChange::Added(id) => self.db.execute(
                    "INSERT OR IGNORE INTO unseen (machine, session_id) VALUES (?1, ?2)",
                    (id.machine.as_str(), id.id.as_str()),
                ),
                UnseenChange::Removed(id) => self.db.execute(
                    "DELETE FROM unseen WHERE machine = ?1 AND session_id = ?2",
                    (id.machine.as_str(), id.id.as_str()),
                ),
            }
        }
    }
}
