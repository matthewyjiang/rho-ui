//! Sessions another machine's sessions started, which fold under their
//! starters as a machine's own do: each daemon names a session of another
//! machine by its [`SessionAddress`], the machine by its daemon's id, which
//! [`SessionList::set_daemon`] maps to the machine rho-ui knows it as. The
//! daemon of a starting machine lists what it last heard of the sessions
//! its own started elsewhere ([`SessionList::set_remote`]); those merge
//! with the rows of their own machine's daemon by address, the live row
//! winning, and give a row of their own to a session no daemon rho-ui
//! reaches lists, as one on a machine asleep or seen only through a link.

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

use super::{Activity, Family, FamilyMarks, Parent, Row, SessionList, Shelf, UNTITLED};
use crate::{Child, DaemonId, Kind, MachineId, SessionAddress, SessionKey};

/// A session of another machine that a session of `parent`'s machine
/// started, as that machine's daemon last heard of it
/// ([`crate::RemoteSessionSummary`]), whether or not rho-ui reaches the
/// session's own machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteSession {
    /// The session, on its machine.
    pub address: SessionAddress,
    /// What the starting machine calls the session's machine.
    pub machine: Arc<str>,
    /// The session that started it.
    pub parent: SessionKey,
    /// Its workspace, on its machine.
    pub cwd: PathBuf,
    /// Index into the app's workspaces.
    pub workspace: usize,
    /// Its title, as last heard.
    pub title: Option<Arc<str>>,
    /// When the starting machine last heard of it, in Unix seconds.
    pub updated: i64,
    /// Since when, in Unix seconds, the starting machine hears no more of
    /// it, as the two machines were unlinked; `None` while they are linked.
    pub detached_since: Option<i64>,
}

/// What the daemon of the session that started a row's session on another
/// machine says of it ([`SessionList::set_remote`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heard {
    /// What the starting machine calls the session's machine.
    pub machine: Arc<str>,
    /// Since when, in Unix seconds, the starting machine hears no more of
    /// it, as the two machines were unlinked; `None` while they are linked.
    pub detached_since: Option<i64>,
    /// Only the starting machine lists it: rho-ui doesn't reach the
    /// session's own machine, or that one hasn't listed it. Its row is that
    /// listing alone, unsaved ([`Row::saved`]), so it offers no move, and
    /// what follows a session's own row passes it by
    /// ([`SessionList::own_row`]).
    pub only: bool,
}

impl SessionList {
    /// The machine rho-ui knows daemon `daemon` as: one it reaches, else
    /// one seen through a link ([`MachineId::linked`]).
    pub fn machine_of(&self, daemon: &DaemonId) -> MachineId {
        self.daemons
            .get(daemon)
            .cloned()
            .unwrap_or_else(|| MachineId::linked(daemon))
    }

    /// The listed sessions on daemon `on`'s machine that sessions on daemon
    /// `from`'s started, newest first, one row each: one that opens before
    /// one only heard of. `resolve` says which daemon each machine rho-ui
    /// reaches is; one seen through a link is its own. A session two
    /// entries of one machine both list, as one added over ssh and over its
    /// bridge, counts once.
    pub fn started_on(
        &self,
        from: &DaemonId,
        on: &DaemonId,
        resolve: impl Fn(&MachineId) -> Option<DaemonId>,
    ) -> Vec<&Row> {
        let daemon_of = |machine: &MachineId| machine.linked_daemon().or_else(|| resolve(machine));
        let mut started: Vec<&Row> = self
            .rows()
            .filter(|row| daemon_of(&row.id.machine).as_ref() == Some(on))
            .filter(|row| {
                row.parent
                    .as_ref()
                    .is_some_and(|parent| daemon_of(&parent.id.machine).as_ref() == Some(from))
            })
            .collect();
        // One row per session: one that opens before one only heard of.
        started.sort_by_key(|row| (row.only_heard(), Reverse(row.updated)));
        let mut seen = HashSet::new();
        started.retain(|row| seen.insert(&row.id.id));
        started.sort_by_key(|row| Reverse(row.updated));
        started
    }

    /// The session `address` names, on the machine rho-ui knows its daemon
    /// as.
    pub(super) fn key(&self, address: &SessionAddress) -> SessionKey {
        SessionKey::new(
            self.machine_of(&address.machine),
            address.session.clone().into(),
        )
    }

    /// Records that `machine`'s daemon is `daemon`, as its hello named it,
    /// or none, as before rho 3.16: a session another machine's sessions
    /// name by its address is then this machine's. Returns whether that
    /// changed; the list needs a rebuild after one.
    pub fn set_daemon(&mut self, machine: &MachineId, daemon: Option<&DaemonId>) -> bool {
        let was = self
            .daemons
            .iter()
            .find(|(_, known)| *known == machine)
            .map(|(id, _)| id.clone());
        if was.as_ref() == daemon {
            return false;
        }
        if let Some(was) = was {
            self.daemons.remove(&was);
        }
        if let Some(daemon) = daemon {
            self.daemons.insert(daemon.clone(), machine.clone());
        }
        // The sessions it started on other machines fold under it from now.
        for ix in 0..self.rows.len() {
            let Some(address) = self.rows[ix].parent_address.clone() else {
                continue;
            };
            let key = self.key(&address);
            if let Some(parent) = &mut self.rows[ix].parent {
                parent.id = key;
            }
        }
        true
    }

    /// Replaces the sessions `machine`'s sessions started on other
    /// machines, as its daemon listed them. Each folds under the session
    /// that started it: as the row of its own machine's daemon where rho-ui
    /// reaches that one and it lists the session, else as this listing.
    /// They stay while the machine's connection is gone, as its saved
    /// sessions do. The list needs a rebuild after it.
    pub fn set_remote(&mut self, machine: &MachineId, remote: Vec<RemoteSession>) {
        if remote.is_empty() {
            self.remote.remove(machine);
        } else {
            self.remote.insert(machine.clone(), remote);
        }
    }

    /// Lays each listed remote session ([`Self::set_remote`]) over its own
    /// machine's row, which rho-ui follows live and which wins, under its
    /// starter if that row names none, or gives it a row of what its
    /// starter heard, newest among the saved rows: idle, as what a machine
    /// rho-ui doesn't reach was last heard doing may be long over. Two
    /// machines that are one daemon list it twice; it gets one row, as the
    /// latest heard.
    pub(super) fn merge_remote(&mut self) {
        self.rows.retain(|row| !row.only_heard());
        for row in &mut self.rows {
            row.heard = None;
        }
        let rowed: HashMap<SessionKey, usize> = self
            .rows
            .iter()
            .enumerate()
            .map(|(ix, row)| (row.id.clone(), ix))
            .collect();
        let mut only = Vec::new();
        let mut placed = HashSet::new();
        // The latest heard first, which wins where two list it.
        let mut remotes: Vec<&RemoteSession> = self.remote.values().flatten().collect();
        remotes.sort_by_key(|remote| Reverse(remote.updated));
        for remote in remotes {
            let id = self.key(&remote.address);
            if !placed.insert(id.clone()) {
                continue;
            }
            let mut heard = Heard {
                machine: Arc::clone(&remote.machine),
                detached_since: remote.detached_since,
                only: false,
            };
            if let Some(&ix) = rowed.get(&id) {
                let row = &mut self.rows[ix];
                row.heard = Some(heard);
                row.parent.get_or_insert_with(|| Parent {
                    id: remote.parent.clone(),
                    child: Child::started(None),
                });
                continue;
            }
            heard.only = true;
            only.push(Row {
                element_id: format!("session-{id}").into(),
                parent: Some(Parent {
                    id: remote.parent.clone(),
                    child: Child::started(None),
                }),
                parent_address: None,
                heard: Some(heard),
                id,
                title: remote.title.clone(),
                placeholder: UNTITLED,
                cwd: remote.cwd.clone(),
                workspace: remote.workspace,
                added: Vec::new(),
                updated: remote.updated,
                activity: Activity::Idle,
                mark: None,
                shelf: Shelf::Active,
                saved: false,
                pinned: None,
                done: false,
                watching: false,
                family: Family::Top(FamilyMarks::default()),
                apart: None,
                kind: Kind::Session,
                runtime: None,
                asks: Vec::new(),
            });
        }
        for row in only {
            let at = self
                .rows
                .iter()
                .position(|other| other.saved && other.updated < row.updated)
                .unwrap_or(self.rows.len());
            self.rows.insert(at, row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_list::{
        tests::{rebuild, saved, shown},
        SavedSession,
    };

    /// The workstation, where the lead runs, and the mac, where it started
    /// a worker.
    fn workstation() -> MachineId {
        MachineId::remote("workstation")
    }

    fn mac() -> MachineId {
        MachineId::remote("mac")
    }

    fn daemon(n: u8) -> DaemonId {
        DaemonId::new(format!("00000000-0000-4000-8000-0000000000{n:02}")).expect("a UUID")
    }

    fn on(machine: &MachineId, text: &str) -> SessionKey {
        SessionKey::new(machine.clone(), text.into())
    }

    /// The workstation's lead, as its daemon lists it.
    fn lead() -> SavedSession {
        SavedSession {
            id: on(&workstation(), "lead"),
            ..saved("lead", Some("Mesh links"), 10)
        }
    }

    /// The mac's worker, as its own daemon lists it: started by the lead,
    /// named by its address.
    fn worker() -> SavedSession {
        SavedSession {
            id: on(&mac(), "worker"),
            parent_address: Some(SessionAddress::new(
                daemon(1),
                rho_protocol::SessionId::new("lead"),
            )),
            ..saved("worker", Some("Build the Swift app"), 20)
        }
    }

    /// The worker as the workstation's daemon last heard of it.
    fn heard_worker(detached_since: Option<i64>) -> RemoteSession {
        RemoteSession {
            address: SessionAddress::new(daemon(2), rho_protocol::SessionId::new("worker")),
            machine: "mac".into(),
            parent: on(&workstation(), "lead"),
            cwd: PathBuf::from("/Users/m/app"),
            workspace: 0,
            title: Some("Swift build".into()),
            updated: 15,
            detached_since,
        }
    }

    /// A session another machine's lead started folds under the lead once
    /// rho-ui knows which daemon is the lead's machine, whichever machine
    /// connected first, and leaves it when that machine is gone.
    #[test]
    fn a_worker_on_another_machine_folds_under_its_lead() {
        let mut list = SessionList::default();
        list.set_daemon(&mac(), Some(&daemon(2)));
        list.set_saved(&mac(), vec![worker()]);
        rebuild(&mut list, 30);
        assert_eq!(shown(&list), ["Build the Swift app"], "no lead listed yet");

        list.set_saved(&workstation(), vec![lead()]);
        rebuild(&mut list, 30);
        assert_eq!(
            shown(&list),
            ["Build the Swift app", "Mesh links"],
            "the workstation's daemon isn't known to be the lead's machine"
        );

        assert!(list.set_daemon(&workstation(), Some(&daemon(1))));
        assert!(!list.set_daemon(&workstation(), Some(&daemon(1))));
        rebuild(&mut list, 30);
        assert_eq!(
            shown(&list),
            ["Mesh links", "› 1 agents"],
            "it folds under the lead"
        );
        let row = list.row(&on(&mac(), "worker")).expect("listed");
        assert_eq!(row.parent_id(), Some(&on(&workstation(), "lead")));

        list.remove_machine(&workstation());
        rebuild(&mut list, 30);
        assert_eq!(shown(&list), ["Build the Swift app"]);
    }

    /// The sessions one machine's started on another are found by daemon,
    /// in that direction only, and once though the machine is added twice.
    #[test]
    fn the_sessions_one_machine_started_on_another() {
        let mut list = SessionList::default();
        list.set_daemon(&workstation(), Some(&daemon(1)));
        list.set_daemon(&mac(), Some(&daemon(2)));
        list.set_saved(&workstation(), vec![lead()]);
        list.set_saved(&mac(), vec![worker()]);
        let again = MachineId::remote("mac-bridge");
        let worker_again = SavedSession {
            id: on(&again, "worker"),
            ..worker()
        };
        // Only the entry the list keeps no daemon for lists this one.
        let tester = SavedSession {
            id: on(&again, "tester"),
            updated: 25,
            ..worker()
        };
        list.set_saved(&again, vec![worker_again, tester]);
        rebuild(&mut list, 30);
        let daemon_of = |machine: &MachineId| {
            Some(if *machine == workstation() {
                daemon(1)
            } else {
                daemon(2)
            })
        };
        let started = list.started_on(&daemon(1), &daemon(2), daemon_of);
        let ids: Vec<&str> = started.iter().map(|row| row.id.id.as_str()).collect();
        assert_eq!(ids, ["tester", "worker"], "each once, through either entry");
        assert!(
            list.started_on(&daemon(2), &daemon(1), daemon_of)
                .is_empty(),
            "the mac started none"
        );
    }

    /// Of two rows of one session, the one that opens is kept, though the
    /// other, only heard of, is newer.
    #[test]
    fn a_session_started_elsewhere_keeps_the_row_that_opens() {
        let mut list = SessionList::default();
        list.set_daemon(&workstation(), Some(&daemon(1)));
        list.set_saved(&workstation(), vec![lead()]);
        list.set_saved(&mac(), vec![worker()]);
        // The mac's daemon is known by its other entry, which doesn't list
        // the worker: what the workstation heard is a row of its own.
        let again = MachineId::remote("mac-bridge");
        list.set_daemon(&again, Some(&daemon(2)));
        let heard = RemoteSession {
            updated: 40,
            ..heard_worker(None)
        };
        list.set_remote(&workstation(), vec![heard]);
        rebuild(&mut list, 50);
        let resolve = |machine: &MachineId| {
            Some(if *machine == workstation() {
                daemon(1)
            } else {
                daemon(2)
            })
        };
        let started = list.started_on(&daemon(1), &daemon(2), resolve);
        let ids: Vec<SessionKey> = started.iter().map(|row| row.id.clone()).collect();
        assert_eq!(ids, [on(&mac(), "worker")]);
    }

    /// The lead's daemon lists its worker on the mac while rho-ui can't
    /// reach the mac: the worker folds under the lead as heard. Once the
    /// mac's daemon lists it, its row is that one, the live one, with what
    /// the lead's daemon heard laid over it: one row, never two.
    #[test]
    fn a_heard_worker_and_its_own_row_are_one_row() {
        let mut list = SessionList::default();
        list.set_daemon(&workstation(), Some(&daemon(1)));
        list.set_saved(&workstation(), vec![lead()]);
        list.set_remote(&workstation(), vec![heard_worker(None)]);
        // The workstation's daemon reached as a second machine too, as
        // `local` and `ssh localhost` are, lists the worker again.
        let again = MachineId::remote("loopback");
        list.set_remote(&again, vec![heard_worker(None)]);
        list.toggle_fold(&on(&workstation(), "lead"));
        rebuild(&mut list, 30);
        assert_eq!(shown(&list), ["Mesh links", "⌄ 1 agents", "  Swift build"]);
        let unknown = SessionKey::new(MachineId::linked(&daemon(2)), "worker".into());
        let row = list
            .row(&unknown)
            .expect("the heard row, on a machine seen through a link");
        assert!(row.only_heard());
        assert!(!row.saved, "no daemon rho-ui reaches keeps its mark");

        list.set_daemon(&mac(), Some(&daemon(2)));
        rebuild(&mut list, 30);
        assert!(list.row(&unknown).is_none());
        let heard = list.row(&on(&mac(), "worker")).expect("on the mac now");
        assert!(heard.only_heard(), "the mac's daemon hasn't listed it");

        list.set_saved(&mac(), vec![worker()]);
        rebuild(&mut list, 30);
        assert_eq!(
            shown(&list),
            ["Mesh links", "⌄ 1 agents", "  Build the Swift app"],
            "the mac's own row, with its own title"
        );
        let row = list.row(&on(&mac(), "worker")).expect("listed");
        assert!(row.saved);
        assert_eq!(
            row.heard,
            Some(Heard {
                machine: "mac".into(),
                detached_since: None,
                only: false,
            })
        );

        // The mac's connection goes; its saved row stays, and so the one.
        list.clear_live(&mac());
        rebuild(&mut list, 30);
        assert_eq!(
            list.rows()
                .filter(|row| row.title().contains("Swift"))
                .count(),
            1
        );
    }

    /// Once the two machines are unlinked, the lead's daemon hears no more
    /// of its worker, and says since when.
    #[test]
    fn an_unlinked_worker_says_since_when() {
        let mut list = SessionList::default();
        list.set_daemon(&workstation(), Some(&daemon(1)));
        list.set_saved(&workstation(), vec![lead()]);
        list.set_remote(&workstation(), vec![heard_worker(Some(25))]);
        rebuild(&mut list, 30);
        let unknown = SessionKey::new(MachineId::linked(&daemon(2)), "worker".into());
        let heard = list.row(&unknown).and_then(|row| row.heard.clone());
        assert_eq!(heard.and_then(|heard| heard.detached_since), Some(25));

        list.set_remote(&workstation(), Vec::new());
        rebuild(&mut list, 30);
        assert!(
            list.row(&unknown).is_none(),
            "the lead's daemon lists it no more"
        );
    }
}
