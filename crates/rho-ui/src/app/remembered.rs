//! The sessions each machine's daemon last listed, kept across runs in the
//! state database (`listed_sessions` in [`crate::store`]). A daemon can take
//! long to list them, so once its hello says which daemon it is, the sidebar
//! shows these, and the daemon's own list then takes their place. They say
//! nothing of what the sessions do: that is the jobs' to say.

use std::collections::{BTreeMap, HashSet};

use gpui_kit::{Context, Window};
use rho_ui_core::{Daemon, DaemonId, SessionListing, SessionSummary};

use super::RhoApp;
use crate::{
    machines::{Machine, MachineId, SessionKey},
    store::StateDb,
};

/// The remembered lists, in the database a page shares with the desktop app.
#[derive(Debug)]
pub(super) struct Remembered {
    db: StateDb,
}

impl Remembered {
    pub(super) fn new(db: StateDb) -> Self {
        Self { db }
    }

    /// What is kept of `daemon`'s list on `machine`, by
    /// [`SessionListing::to_kept`]'s keys.
    fn entries(&self, machine: &MachineId, daemon: &DaemonId) -> BTreeMap<String, String> {
        self.db
            .query(
                "SELECT session, entry FROM listed_sessions WHERE machine = ?1 AND daemon = ?2",
                (machine.as_str(), daemon.as_str()),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .into_iter()
            .collect()
    }

    /// Keeps `entries`. One statement, as a page sends each to its server.
    fn write(&self, machine: &MachineId, daemon: &DaemonId, entries: &BTreeMap<String, String>) {
        if entries.is_empty() {
            return;
        }
        let entries = serde_json::to_string(entries).expect("a map of text is plain JSON");
        self.db.execute(
            "INSERT OR REPLACE INTO listed_sessions (machine, daemon, session, entry) \
             SELECT ?1, ?2, key, value FROM json_each(?3)",
            (machine.as_str(), daemon.as_str(), entries),
        );
    }

    /// Keeps `listing`, which `daemon` answered on `machine`, in place of
    /// what was kept there, writing only what differs.
    fn keep(&self, machine: &MachineId, daemon: &DaemonId, listing: &SessionListing) {
        let mut before = self.entries(machine, daemon);
        let mut changed = listing.to_kept();
        changed.retain(|session, entry| before.remove(session).as_ref() != Some(entry));
        self.write(machine, daemon, &changed);
        if !before.is_empty() {
            let gone: Vec<&String> = before.keys().collect();
            let gone = serde_json::to_string(&gone).expect("a list of text is plain JSON");
            self.db.execute(
                "DELETE FROM listed_sessions WHERE machine = ?1 AND daemon = ?2 \
                 AND session IN (SELECT value FROM json_each(?3))",
                (machine.as_str(), daemon.as_str(), gone),
            );
        }
        let others = self.db.query(
            "SELECT 1 FROM listed_sessions WHERE machine = ?1 AND daemon <> ?2 LIMIT 1",
            (machine.as_str(), daemon.as_str()),
            |_| Ok(()),
        );
        if !others.is_empty() {
            self.db.execute(
                "DELETE FROM listed_sessions WHERE machine = ?1 AND daemon <> ?2",
                (machine.as_str(), daemon.as_str()),
            );
        }
    }

    /// Makes `change` to session `id`, which `daemon` just saved, as its
    /// next list may come after the app is gone.
    pub(super) fn change(
        &self,
        id: &SessionKey,
        daemon: &Daemon,
        change: impl FnOnce(&mut SessionSummary),
    ) {
        let Some(identity) = daemon.info().identity() else {
            return;
        };
        let entries = self.entries(&id.machine, &identity.id);
        let kept = entries.get(id.id.as_str()).map(String::as_str);
        let mut listing = SessionListing::from_kept(kept);
        if let Some(session) = listing.sessions.first_mut() {
            change(session);
            self.write(&id.machine, &identity.id, &listing.to_kept());
        }
    }

    /// Forgets session `id`, deleted from its daemon.
    pub(super) fn forget(&self, id: &SessionKey) {
        self.db.execute(
            "DELETE FROM listed_sessions WHERE machine = ?1 AND session = ?2",
            (id.machine.as_str(), id.id.as_str()),
        );
    }

    /// Forgets the lists of machines not among `wanted`, gone from the
    /// settings in this run or before it.
    pub(super) fn keep_machines(&self, wanted: &[Machine]) {
        let kept: HashSet<String> = self
            .db
            .query("SELECT DISTINCT machine FROM listed_sessions", [], |row| {
                row.get(0)
            })
            .into_iter()
            .collect();
        for machine in kept {
            if !wanted.iter().any(|wanted| wanted.id.as_str() == machine) {
                self.db
                    .execute("DELETE FROM listed_sessions WHERE machine = ?1", [machine]);
            }
        }
    }
}

impl RhoApp {
    /// Shows what is remembered of `daemon`'s list on `machine`, which just
    /// connected, unless the sidebar has that daemon's sessions already, and
    /// takes up the session last on screen if it is among them.
    pub(super) fn show_remembered(
        &mut self,
        machine: &MachineId,
        daemon: &Daemon,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let id = daemon.info().identity().map(|identity| identity.id.clone());
        let Some(connection) = self.connection_mut(machine) else {
            return;
        };
        let was = std::mem::replace(&mut connection.lists_from, id.clone());
        let Some(id) = id else {
            return;
        };
        if was.as_ref() == Some(&id) {
            return;
        }
        let kept = self.remembered.entries(machine, &id);
        // Another daemon's rows go, though nothing takes their place.
        if kept.is_empty() && was.is_none() {
            return;
        }
        let listing = SessionListing::from_kept(kept.values().map(String::as_str));
        let restores = self.restores_from(machine, &listing);
        let pending = restores
            .then(|| self.listed_for_restore(machine, Some(&listing)))
            .flatten();
        self.sidebar.update(cx, |sidebar, cx| {
            sidebar.set_remembered(machine, listing, cx);
        });
        if let Some(pending) = pending {
            self.reopen(pending, window, cx);
        }
    }

    /// Remembers `listing`, which `machine`'s daemon just answered.
    pub(super) fn remember_listing(&self, machine: &MachineId, listing: &SessionListing) {
        let identity = self
            .daemon(machine)
            .and_then(|daemon| daemon.info().identity());
        if let Some(identity) = identity {
            self.remembered.keep(machine, &identity.id, listing);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;

    /// Session `id`, saved later the earlier its letter.
    fn entry(id: &str, title: &str) -> String {
        let updated = 200 - u32::from(id.as_bytes()[0]);
        format!(
            r#"{{"session":{{"session":"{id}","cwd":"/w/it's","added_dirs":[],"title":"{title}","updated_at":{updated}}}}}"#
        )
    }

    fn listing(entries: &[(&str, &str)]) -> SessionListing {
        let entries: Vec<String> = (entries.iter())
            .map(|(id, title)| entry(id, title))
            .collect();
        SessionListing::from_kept(entries.iter().map(String::as_str))
    }

    /// A page sends each write to its server, on every list: one that says
    /// the same sends nothing, and a change sends its session alone, which
    /// leaves the server with the page's rows.
    #[test]
    fn only_what_changed_is_written() {
        let server = StateDb::in_memory();
        let sent = Rc::new(RefCell::new(Vec::new()));
        let page = Remembered::new(StateDb::in_memory().forwarding({
            let (server, sent) = (server.clone(), Rc::clone(&sent));
            move |sql| {
                server.execute(&sql, []);
                sent.borrow_mut().push(sql);
            }
        }));
        let server = Remembered::new(server);
        let machine = MachineId::local();
        let daemon = DaemonId::new("00000000-0000-4000-8000-000000000001").expect("a UUID");
        let lists: [(&[(&str, &str)], usize); 5] = [
            (&[("a", "One"), ("b", "It's\\n?1"), ("c", "Three")], 1),
            (&[("a", "One"), ("b", "It's\\n?1"), ("c", "Three")], 0),
            (&[("a", "One"), ("b", "Two"), ("c", "Three")], 1),
            (&[("b", "Two")], 1),
            (&[], 1),
        ];
        for (list, writes) in lists {
            sent.borrow_mut().clear();
            let list = listing(list);
            page.keep(&machine, &daemon, &list);
            assert_eq!(sent.borrow().len(), writes, "{list:?}");
            let kept = page.entries(&machine, &daemon);
            assert_eq!(kept, list.to_kept());
            assert_eq!(server.entries(&machine, &daemon), kept);
            if kept.len() == 3 && kept["b"].contains("Two") {
                assert!(!sent.borrow()[0].contains("One"), "{:?}", sent.borrow());
            }
        }
    }

    /// Two tabs keep one list through their own copies: the one that hears
    /// of a change last still leaves the server with what the daemon said.
    #[test]
    fn two_tabs_leave_the_server_with_the_last_list() {
        let server = StateDb::in_memory();
        let tab = || {
            let server = server.clone();
            let own = StateDb::in_memory();
            Remembered::new(own.forwarding(move |sql| server.execute(&sql, [])))
        };
        let (first, second) = (tab(), tab());
        let machine = MachineId::local();
        let daemon = DaemonId::new("00000000-0000-4000-8000-000000000001").expect("a UUID");
        let old = listing(&[("a", "One"), ("gone", "Gone")]);
        let new = listing(&[("a", "Two"), ("b", "New")]);
        for (tab, list) in [
            (&first, &old),
            (&second, &old),
            (&second, &new),
            (&first, &new),
        ] {
            tab.keep(&machine, &daemon, list);
        }
        let kept = Remembered::new(server).entries(&machine, &daemon);
        assert_eq!(kept, new.to_kept());
    }
}
