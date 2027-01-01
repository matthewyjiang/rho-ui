//! Sessions started on other machines join their starters' families as a
//! machine's own do: each daemon names a session of another
//! machine by its [`SessionAddress`], the machine by its daemon's id, which
//! [`SessionList::set_daemon`] maps to the machine rho-ui knows it as. The
//! daemon of a starting machine lists what it last heard of the sessions
//! its own started elsewhere ([`SessionList::set_remote`]); those merge
//! with the rows of their own machine's daemon by address, the live row
//! winning, and give a row of their own to a session whose own daemon
//! hasn't listed its sessions to rho-ui, as one on a machine asleep or seen
//! only through a link. Once that daemon listed them all, one it lacks is
//! gone, whatever its starter's still names.
//!
//! An outside agent of a machine's, such as an MCP client of its `rho mcp
//! serve`, starts sessions on linked machines with no session of its own:
//! each heads its own family. Group moves use their common holder, the MCP
//! server token the client called with ([`Row::holder`]).

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

use super::{Listed, Parent, Row, SessionList, Shelf};
use crate::{Child, DaemonId, MachineId, SessionAddress, SessionKey};

/// A session of another machine that a session or an outside agent of the
/// starting machine started, as that machine's daemon last heard of it
/// ([`crate::RemoteSessionSummary`], [`crate::HolderRemoteSession`]),
/// whether or not rho-ui reaches the session's own machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteSession {
    /// The session, on its machine.
    pub address: SessionAddress,
    /// What the starting machine calls the session's machine.
    pub machine: Arc<str>,
    /// Who on the starting machine started it.
    pub by: StartedBy,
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

/// Where a session a linked machine started for an outside agent there came
/// from ([`SessionList::origin`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    /// The machine that started it, as rho-ui knows it
    /// ([`SessionList::machine_of`]).
    pub machine: MachineId,
    /// That machine's daemon.
    pub daemon: DaemonId,
    /// The name that daemon gave itself as rho-ui connected to it
    /// ([`SessionList::name_daemon`]); `None` for one rho-ui hasn't reached.
    pub name: Option<Arc<str>>,
    /// The MCP server token the agent called with, if that machine named it.
    pub via: Option<Arc<str>>,
}

/// Who on the starting machine started a session on another machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartedBy {
    /// One of its sessions.
    Session(SessionKey),
    /// One of its outside agents, holding no session there: by the name of
    /// the MCP server token it called with.
    Holder(Arc<str>),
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
    /// session's own machine, or that one hasn't listed all its own. Its row is that
    /// listing alone, unsaved ([`Row::saved`]), so it offers no move, and
    /// what follows a session's own row passes it by
    /// ([`SessionList::own_row`]).
    pub only: bool,
}

impl SessionList {
    /// The machine rho-ui knows daemon `daemon` as: the one it reached it
    /// as last, else one seen through a link ([`MachineId::linked`]).
    pub fn machine_of(&self, daemon: &DaemonId) -> MachineId {
        self.machines_of(daemon)
            .next_back()
            .cloned()
            .unwrap_or_else(|| MachineId::linked(daemon))
    }

    /// Every machine that is daemon `daemon`, the one named last at the end.
    fn machines_of<'a>(
        &'a self,
        daemon: &'a DaemonId,
    ) -> impl DoubleEndedIterator<Item = &'a MachineId> {
        self.daemons
            .iter()
            .filter(move |(_, known)| known == daemon)
            .map(|(machine, _)| machine)
    }

    /// Whether daemon `daemon` listed all its saved sessions, as any of its
    /// machines.
    fn listed_whole(&self, daemon: &DaemonId) -> bool {
        self.machines_of(daemon)
            .any(|machine| self.listed.get(machine) == Some(&Listed::Whole))
    }

    /// The MCP client that started `row`, as its holder's daemon names it
    /// or, if it isn't connected, as the session's own daemon says.
    pub fn client<'a>(&'a self, row: &'a Row) -> Option<&'a str> {
        row.parent_id()
            .and_then(|id| self.holders.get(id))
            .and_then(Row::holder)
            .or_else(|| row.started_by.as_ref()?.via.as_deref())
    }
    /// Where `row`'s session came from, when a linked machine started it for
    /// an outside agent there.
    pub fn origin(&self, row: &Row) -> Option<Origin> {
        let starter = row.started_by.as_ref()?;
        Some(Origin {
            machine: self.machine_of(&starter.machine),
            daemon: starter.machine.clone(),
            name: self.names.get(&starter.machine).cloned(),
            via: starter.via.as_deref().map(Arc::from),
        })
    }

    /// Records that daemon `daemon` named itself `name` as rho-ui
    /// connected to it, which [`Self::origin`] names it by. Returns whether
    /// that changed.
    pub fn name_daemon(&mut self, daemon: &DaemonId, name: &str) -> bool {
        if self.names.get(daemon).is_some_and(|known| **known == *name) {
            return false;
        }
        self.names.insert(daemon.clone(), name.into());
        true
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
    /// name by its address is then this machine's. What another daemon
    /// listed as `machine` no longer counts as its list. Returns whether
    /// that changed; the list needs a rebuild after one.
    pub fn set_daemon(&mut self, machine: &MachineId, daemon: Option<&DaemonId>) -> bool {
        let was = self
            .daemons
            .iter()
            .find(|(known, _)| known == machine)
            .map(|(_, id)| id.clone());
        if was.as_ref() != daemon {
            self.listed.remove(machine);
        } else if daemon.is_none_or(|daemon| self.machine_of(daemon) == *machine) {
            return false;
        }
        self.daemons.retain(|(known, _)| known != machine);
        if let Some(daemon) = daemon {
            self.daemons.push((machine.clone(), daemon.clone()));
        }
        // Relink sessions started on other machines.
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
    /// machines, as its daemon listed them. Each joins the family of the
    /// session that started it: as its own daemon's row where rho-ui
    /// reaches that one and it lists the session, else as this listing,
    /// unless that one listed all its sessions without it.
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
    /// starter if that row names none. One without gets a row of what its
    /// starter heard, unless its own daemon's whole list lacks it: newest
    /// among the saved rows, and idle, as what a machine rho-ui doesn't
    /// reach was last heard doing may be long over. Two
    /// machines that are one daemon list it twice; it gets one row, as the
    /// latest heard. Holders stay separate for lookup and group moves.
    pub(super) fn merge_remote(&mut self) {
        self.rows.retain(|row| !row.only_heard());
        for row in &mut self.rows {
            row.heard = None;
            // Laid by the last merge: the holder may list it no more.
            if row
                .parent_id()
                .is_some_and(|parent| self.holders.contains_key(parent))
            {
                row.parent = None;
            }
        }
        let remote = self.remote.values().flatten();
        let named: HashSet<_> = remote.map(|it| it.address.session.as_str()).collect();
        let rowed: HashMap<SessionKey, usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| named.contains(row.id.id.as_str()))
            .map(|(ix, row)| (row.id.clone(), ix))
            .collect();
        let mut only = Vec::new();
        let mut held: HashMap<SessionKey, Row> = HashMap::new();
        let mut placed = HashSet::new();
        // The latest heard first, which wins where two list it.
        let mut remotes: Vec<(&MachineId, &RemoteSession)> = self
            .remote
            .iter()
            .flat_map(|(from, remote)| remote.iter().map(move |remote| (from, remote)))
            .collect();
        remotes.sort_by_key(|(_, remote)| Reverse(remote.updated));
        for (from, remote) in remotes {
            let id = self.key(&remote.address);
            if !placed.insert(id.clone()) {
                continue;
            }
            // Of two entries of one machine, the latest may not have it yet.
            let own = self
                .machines_of(&remote.address.machine)
                .rev()
                .find_map(|on| {
                    rowed
                        .get(&SessionKey::new(on.clone(), id.id.clone()))
                        .copied()
                });
            if own.is_none() && self.listed_whole(&remote.address.machine) {
                continue;
            }
            let starter = match &remote.by {
                StartedBy::Session(parent) => parent.clone(),
                StartedBy::Holder(name) => {
                    let key = holder_key(from, name);
                    held.entry(key.clone())
                        .or_insert_with(|| holder_row(key.clone(), name, remote));
                    key
                }
            };
            let parent = Parent {
                id: starter,
                child: Child::started(None),
            };
            let mut heard = Heard {
                machine: Arc::clone(&remote.machine),
                detached_since: remote.detached_since,
                only: false,
            };
            if let Some(ix) = own {
                let row = &mut self.rows[ix];
                row.heard = Some(heard);
                row.parent.get_or_insert(parent);
                continue;
            }
            heard.only = true;
            let element_id = format!("session-{id}").into();
            only.push(Row {
                parent: Some(parent),
                heard: Some(heard),
                title: remote.title.clone(),
                ..heard_row(id, element_id, remote)
            });
        }
        self.holders = held;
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

/// The key of holder `name`'s row on machine `from`: no session's, as rho
/// names a session by a UUID, which holds no colon.
fn holder_key(from: &MachineId, name: &str) -> SessionKey {
    SessionKey::new(from.clone(), format!("holder:{name}").as_str().into())
}

/// Row `key` of holder `name`, as `newest`, the latest heard of the
/// sessions it started, dates it; it works in that one's workspace, for no
/// project ([`Row::holder`]).
fn holder_row(key: SessionKey, name: &Arc<str>, newest: &RemoteSession) -> Row {
    let element_id = format!("holder-{}-{name}", key.machine).into();
    Row {
        title: Some(Arc::clone(name)),
        holder: Some(Arc::clone(name)),
        // As families join, the least shelved one wins.
        shelf: Shelf::Settled,
        ..heard_row(key, element_id, newest)
    }
}

/// Row `id`, `element_id`, of what the starting machine last heard of
/// `remote`: idle, unsaved, so it offers no move, untitled and under none.
fn heard_row(id: SessionKey, element_id: Arc<str>, remote: &RemoteSession) -> Row {
    Row {
        cwd: remote.cwd.clone(),
        workspace: remote.workspace,
        updated: super::known(remote.updated),
        ..Row::bare(id, element_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_list::{
        tests::{job, rebuild, saved, shown},
        Filter, JobSession, Part, SavedSession,
    };
    use crate::{JobActivity, Kind, MachineStarter, TurnInstant};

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
            by: StartedBy::Session(on(&workstation(), "lead")),
            cwd: PathBuf::from("/Users/m/app"),
            workspace: 0,
            title: Some("Swift build".into()),
            updated: 15,
            detached_since,
        }
    }

    /// The worker joins its family once the starter's machine is known,
    /// whichever machine connected first, and leaves it when that machine goes.
    #[test]
    fn a_worker_on_another_machine_joins_its_family() {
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
        assert_eq!(shown(&list), ["Mesh links"]);
        assert_eq!(
            list.family(&on(&workstation(), "lead")),
            [on(&workstation(), "lead"), on(&mac(), "worker")]
        );
        let row = list.row(&on(&mac(), "worker")).expect("listed");
        assert_eq!(row.parent_id(), Some(&on(&workstation(), "lead")));

        list.remove_machine(&workstation());
        rebuild(&mut list, 30);
        assert_eq!(shown(&list), ["Build the Swift app"]);
    }

    /// What a starter's machine hears of a session names no agent, so a
    /// lead on another machine folds under its starter until its own
    /// machine lists it. From then on it heads a family of its own.
    #[test]
    fn a_lead_on_another_machine_is_its_own_once_that_machine_lists_it() {
        let mut list = SessionList::default();
        list.set_daemon(&workstation(), Some(&daemon(1)));
        list.set_daemon(&mac(), Some(&daemon(2)));
        list.set_saved(&workstation(), vec![lead()]);
        list.set_remote(&workstation(), vec![heard_worker(None)]);
        rebuild(&mut list, 30);
        assert_eq!(shown(&list), ["Mesh links"]);

        let there = SavedSession {
            kind: Kind::Lead,
            ..worker()
        };
        list.set_saved(&mac(), vec![there]);
        rebuild(&mut list, 30);
        let listed = ["[Leads]", "Build the Swift app", "[Sessions]", "Mesh links"];
        assert_eq!(shown(&list), listed);
        let starter = on(&workstation(), "lead");
        assert_eq!(list.family(&starter), std::slice::from_ref(&starter));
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

    /// An older list of its own daemon's keeps a worker renamed or marked
    /// that only its starter's daemon names, as it is. Once that daemon
    /// listed all, a deleted worker goes at once, though still named, and
    /// an older list doesn't bring it back.
    #[test]
    fn an_older_list_keeps_a_worker_another_machine_names_unless_deleted() {
        use crate::SessionMark;
        let mut list = SessionList::default();
        list.set_daemon(&workstation(), Some(&daemon(1)));
        list.set_daemon(&mac(), Some(&daemon(2)));
        list.set_saved(&workstation(), vec![lead()]);
        list.set_remote(&workstation(), vec![heard_worker(None)]);
        let id = on(&mac(), "worker");
        let pinned = Some(SessionMark::Pinned { at: 11 });
        let before = || {
            vec![SavedSession {
                mark: pinned,
                ..worker()
            }]
        };
        let (this, none) = (HashSet::from([id.clone()]), HashSet::new());

        rebuild(&mut list, 30);
        assert!(list.row(&id).expect("named").only_heard());
        let mut saved = before();
        list.keep_changed(&this, &none, &mut saved);
        let said = (saved[0].title.as_deref(), saved[0].mark);
        assert_eq!(said, (Some("Build the Swift app"), pinned));

        list.set_saved(&mac(), vec![worker()]);
        list.remove(&id);
        rebuild(&mut list, 30);
        assert!(list.row(&id).is_none(), "gone at once, though still named");
        let mut saved = before();
        list.keep_changed(&none, &this, &mut saved);
        assert!(saved.is_empty(), "deleted");
    }

    /// The lead's daemon lists its worker on the mac while rho-ui can't
    /// reach the mac: the worker belongs to its family as heard. Once the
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
        list.set_query("swift");
        rebuild(&mut list, 30);
        assert_eq!(shown(&list), ["Swift build"]);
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
        assert!(list.missing(&mac()).is_empty(), "nor may its list have it");

        // The mac's jobs name it before its list does.
        let job = JobSession {
            id: on(&mac(), "worker"),
            ..job("worker", JobActivity::Working, None)
        };
        list.set_jobs(&mac(), vec![job], TurnInstant::now(), 30);
        rebuild(&mut list, 30);
        assert_eq!(list.missing(&mac()), [on(&mac(), "worker")].into());
        list.set_jobs(&mac(), Vec::new(), TurnInstant::now(), 30);

        list.set_saved(&mac(), vec![worker()]);
        rebuild(&mut list, 30);
        assert_eq!(
            shown(&list),
            ["Build the Swift app"],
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

    /// Only a whole list of the mac's own says that a session its starter
    /// still names is gone, and says so until the mac is another daemon or
    /// is removed: a page, a refusal or a lost connection changes nothing.
    /// One started since shows by its job.
    #[test]
    fn a_whole_list_drops_what_only_a_starter_names() {
        use crate::session_list::{tests::job, JobSession};
        use crate::{JobActivity, TurnInstant};

        let mut list = SessionList::default();
        list.set_daemon(&workstation(), Some(&daemon(1)));
        list.set_daemon(&mac(), Some(&daemon(2)));
        list.set_saved(&workstation(), vec![lead()]);
        let named = || vec![heard_worker(None), held("w1", "Run", 15)];
        list.set_remote(&workstation(), named());
        let id = on(&mac(), "worker");
        let holder = holder_key(&workstation(), "grok");
        let shows = |list: &mut SessionList| {
            rebuild(list, 30);
            let row = list.row(&id).is_some();
            assert_eq!(list.shelf_row(&holder).is_some(), row, "no empty group");
            row
        };
        assert!(shows(&mut list), "the mac never answered");
        assert!(list.list_refused(&mac()));
        assert!(shows(&mut list), "refused");
        list.add_saved(vec![SavedSession {
            id: on(&mac(), "other"),
            ..worker()
        }]);
        assert!(shows(&mut list), "a first page");

        list.set_saved(&mac(), Vec::new());
        assert!(!shows(&mut list), "the whole list lacks it");
        list.clear_live(&mac());
        assert!(!list.list_refused(&mac()));
        list.set_remote(&workstation(), named());
        assert!(!shows(&mut list), "the mac's last whole list still counts");

        let run = JobSession {
            id: id.clone(),
            parent_address: worker().parent_address,
            ..job("worker", JobActivity::Working, None)
        };
        list.set_jobs(&mac(), vec![run], TurnInstant::now(), 30);
        rebuild(&mut list, 30);
        let row = list.row(&id).expect("started again");
        assert!(!row.only_heard());
        assert_eq!(row.parent_id(), Some(&on(&workstation(), "lead")));
        list.clear_live(&mac());

        list.set_daemon(&mac(), Some(&daemon(3)));
        list.set_daemon(&mac(), Some(&daemon(2)));
        assert!(shows(&mut list), "another daemon answered there since");
        list.set_saved(&mac(), Vec::new());
        assert!(!shows(&mut list));
        list.remove_machine(&mac());
        list.set_daemon(&mac(), Some(&daemon(2)));
        assert!(shows(&mut list), "added anew");
    }

    /// Two entries of one machine share a daemon: what either listed counts,
    /// whichever connected last, and once the other is removed. A session
    /// that one lists keeps its row and its MCP client, and gets no second.
    #[test]
    fn a_whole_list_counts_through_every_entry_of_its_machine() {
        let mut list = SessionList::default();
        let again = MachineId::remote("mac-bridge");
        list.set_daemon(&workstation(), Some(&daemon(1)));
        list.set_saved(&workstation(), vec![lead()]);
        list.set_remote(
            &workstation(),
            vec![
                heard_worker(None),
                held("w1", "Run", 15),
                held("gone", "Build", 15),
            ],
        );
        list.set_daemon(&mac(), Some(&daemon(2)));
        list.set_saved(&mac(), vec![worker(), started_for_grok("w1", "Run", 15)]);
        let family = [on(&workstation(), "lead"), on(&mac(), "worker")];
        let group = holder_key(&workstation(), "grok");

        assert!(list.set_daemon(&again, Some(&daemon(2))));
        assert_eq!(list.machine_of(&daemon(2)), again);
        rebuild(&mut list, 30);
        assert_eq!(list.rows().count(), 3);
        assert_eq!(list.family(&family[0]), family);
        assert_eq!(list.family(&group), [on(&mac(), "w1")]);

        list.remove_machine(&again);
        assert_eq!(list.machine_of(&daemon(2)), mac());
        rebuild(&mut list, 30);
        assert_eq!(list.rows().count(), 3);
        assert_eq!(list.family(&family[0]), family);
        assert_eq!(list.family(&group), [on(&mac(), "w1")]);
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

    /// What the workstation's daemon last heard of session `id` on the mac,
    /// which its outside agent calling with token "grok" started there.
    fn held(id: &str, title: &str, updated: i64) -> RemoteSession {
        RemoteSession {
            address: SessionAddress::new(daemon(2), rho_protocol::SessionId::new(id)),
            machine: "mac".into(),
            by: StartedBy::Holder("grok".into()),
            cwd: PathBuf::from("/Users/m/app"),
            workspace: 0,
            title: Some(title.into()),
            updated,
            detached_since: None,
        }
    }

    /// Session `id` as the mac's own daemon lists it: the workstation
    /// started it for its outside agent with token "grok".
    fn started_for_grok(id: &str, title: &str, updated: i64) -> SavedSession {
        SavedSession {
            id: on(&mac(), id),
            started_by: Some(MachineStarter::new(daemon(1), Some("grok".into()))),
            ..saved(id, Some(title), updated)
        }
    }

    /// Both the mac's own session and one only heard of interleave with
    /// other sessions by their own date. They keep their client identity
    /// for actions and search, even when only one machine lists a session.
    #[test]
    fn an_outside_agents_sessions_list_independently() {
        let mut list = SessionList::default();
        list.set_daemon(&workstation(), Some(&daemon(1)));
        list.set_daemon(&mac(), Some(&daemon(2)));
        // Of the mac's list, only the first page came yet.
        list.add_saved(vec![started_for_grok("w1", "Run the e2e", 20)]);
        list.set_saved(
            &workstation(),
            vec![SavedSession {
                title: Some("Other".into()),
                updated: 19,
                ..lead()
            }],
        );
        list.set_remote(
            &workstation(),
            vec![held("w1", "e2e", 18), held("w2", "Bump deps", 15)],
        );
        rebuild(&mut list, 30);
        assert_eq!(shown(&list), ["Run the e2e", "Other", "Bump deps"]);
        assert_eq!(list.rows().count(), 3);
        assert!(list.row(&holder_key(&workstation(), "grok")).is_none());
        let w1 = list.row(&on(&mac(), "w1")).expect("listed");
        assert_eq!(w1.parent_id(), Some(&holder_key(&workstation(), "grok")));
        assert_eq!(list.client(w1), Some("grok"));
        list.set_query("grok");
        rebuild(&mut list, 30);
        assert_eq!(shown(&list), ["Run the e2e", "Bump deps"]);
        list.set_query("");

        // As the app hears a listing: the workstation's sessions, then
        // what they and its agents started elsewhere.
        list.set_saved(&workstation(), Vec::new());
        list.set_remote(&workstation(), Vec::new());
        rebuild(&mut list, 30);
        assert_eq!(shown(&list), ["Run the e2e"]);
        let w1 = list.row(&on(&mac(), "w1")).expect("listed");
        let origin = Origin {
            machine: workstation(),
            daemon: daemon(1),
            name: None,
            via: Some("grok".into()),
        };
        assert!(w1.parent.is_none(), "under no holder");
        assert_eq!(list.origin(w1), Some(origin));

        // Named as its daemon named itself, once rho-ui reaches it.
        assert!(list.name_daemon(&daemon(1), "node0"));
        assert!(!list.name_daemon(&daemon(1), "node0"));
        let w1 = list.row(&on(&mac(), "w1")).expect("listed");
        let name = list.origin(w1).and_then(|origin| origin.name);
        assert_eq!(name.as_deref(), Some("node0"));
    }

    /// Moving a client's other sessions must not unpin a family or move
    /// its children out from under it. With only pins there is no move.
    #[test]
    fn group_moves_skip_pinned_families() {
        use crate::SessionMark;

        let mut list = SessionList::default();
        list.set_daemon(&mac(), Some(&daemon(2)));
        let holder = holder_key(&workstation(), "grok");
        let first = on(&mac(), "w1");
        let second = on(&mac(), "w2");
        list.set_saved(
            &mac(),
            vec![
                started_for_grok("w1", "Run", 20),
                started_for_grok("w2", "Build", 15),
                SavedSession {
                    id: on(&mac(), "test"),
                    parent: Some(first.clone()),
                    ..saved("test", Some("Test"), 10)
                },
            ],
        );
        list.set_remote(
            &workstation(),
            vec![held("w1", "Run", 20), held("w2", "Build", 15)],
        );
        list.set_mark(&first, SessionMark::Pinned { at: 21 });
        rebuild(&mut list, 22);
        assert_eq!(list.family(&holder), std::slice::from_ref(&second));
        assert!(list.shelf_row(&holder).expect("group").movable());
        list.set_mark(&second, SessionMark::Pinned { at: 23 });
        rebuild(&mut list, 24);
        assert_eq!(list.family(&holder), Vec::<SessionKey>::new());
        assert!(!list.shelf_row(&holder).expect("group").movable());
    }

    /// A holder has no stored mark. Even without another listing, waking
    /// one session changes both the shelf and which sessions move with it.
    #[test]
    fn a_holder_follows_its_sessions_as_they_wake() {
        use crate::SessionMark;

        let mut list = SessionList::default();
        list.set_daemon(&workstation(), Some(&daemon(1)));
        list.set_daemon(&mac(), Some(&daemon(2)));
        let holder = holder_key(&workstation(), "grok");
        let first = on(&mac(), "w1");
        let second = on(&mac(), "w2");
        list.set_saved(
            &mac(),
            vec![
                started_for_grok("w1", "Run", 20),
                started_for_grok("w2", "Build", 15),
            ],
        );
        list.set_remote(
            &workstation(),
            vec![held("w1", "Run", 20), held("w2", "Build", 15)],
        );
        list.set_mark(&first, SessionMark::Done { at: 21 });
        list.set_mark(&second, SessionMark::Snoozed { until: 40 });
        rebuild(&mut list, 38);
        assert_eq!(list.count(Part::Snoozed), 1);
        assert_eq!(list.count(Part::Settled), 1);
        assert_eq!(list.family(&holder), std::slice::from_ref(&second));
        list.set_mark(&first, SessionMark::Snoozed { until: 50 });
        rebuild(&mut list, 39);
        assert_eq!(list.family(&holder), [first.clone(), second.clone()]);
        rebuild(&mut list, 40);
        assert_eq!(list.count(Part::Active), 1);
        assert_eq!(list.family(&holder), std::slice::from_ref(&second));
        list.set_mark(&first, SessionMark::Done { at: 21 });
        list.set_mark(&second, SessionMark::Done { at: 41 });
        rebuild(&mut list, 41);
        assert_eq!(list.count(Part::Settled), 2);
        assert_eq!(list.family(&holder), [first.clone(), second.clone()]);

        let resumed = SavedSession {
            mark: Some(SessionMark::Done { at: 21 }),
            ..started_for_grok("w1", "Run", 42)
        };
        let done = SavedSession {
            mark: Some(SessionMark::Done { at: 41 }),
            ..started_for_grok("w2", "Build", 15)
        };
        list.set_saved(&mac(), vec![resumed, done]);
        rebuild(&mut list, 42);
        assert_eq!(list.count(Part::Active), 1);
        assert_eq!(list.count(Part::Settled), 1);
        assert_eq!(list.family(&holder), [first]);
        assert_eq!(list.family(&second), std::slice::from_ref(&second));
        list.set_remote(&workstation(), Vec::new());
        rebuild(&mut list, 43);
        assert!(
            list.family(&holder).is_empty(),
            "no synthetic mark from a stale menu"
        );
    }

    /// A busy child wakes its own family, not the holder's other sessions.
    /// A finished subagent isn't a third session to settle.
    #[test]
    fn a_subagent_wakes_only_the_session_that_started_it() {
        use crate::session_list::{tests::job, JobSession};
        use crate::TurnInstant;
        use crate::{JobActivity, RunEnd, SessionMark};

        let mut list = SessionList::default();
        list.set_daemon(&mac(), Some(&daemon(2)));
        let first = on(&mac(), "w1");
        let second = on(&mac(), "w2");
        list.set_saved(
            &mac(),
            vec![
                started_for_grok("w1", "Run", 20),
                started_for_grok("w2", "Build", 15),
            ],
        );
        list.set_remote(
            &workstation(),
            vec![held("w1", "Run", 20), held("w2", "Build", 15)],
        );
        for key in [&first, &second] {
            list.set_mark(key, SessionMark::Done { at: 21 });
        }
        let agent = on(&mac(), "sub");
        list.set_children(
            &mac(),
            [(agent.clone(), Child::subagent("explorer"))].into(),
        );
        let run = |activity| JobSession {
            id: agent.clone(),
            parent: Some(first.clone()),
            ..job("sub", activity, None)
        };
        list.set_jobs(
            &mac(),
            vec![run(JobActivity::Working)],
            TurnInstant::now(),
            25,
        );
        rebuild(&mut list, 25);
        assert_eq!(list.count(Part::Working), 1);
        assert_eq!(list.count(Part::Settled), 1);
        assert!(list
            .shelf_row(&holder_key(&workstation(), "grok"))
            .expect("group")
            .busy());
        list.set_jobs(
            &mac(),
            vec![run(JobActivity::Ended(RunEnd::Done))],
            TurnInstant::now(),
            26,
        );
        rebuild(&mut list, 26);
        // The turn ended after the mark. The client can move the active session again.
        let group = holder_key(&workstation(), "grok");
        assert!(!list.shelf_row(&group).expect("group").busy());
        assert_eq!(list.family(&group), std::slice::from_ref(&first));
        list.set_mark(&first, SessionMark::Done { at: 27 });
        rebuild(&mut list, 27);
        assert_eq!(list.count(Part::Settled), 2);
        assert_eq!(
            list.family(&holder_key(&workstation(), "grok")),
            [first, second]
        );
    }

    /// The session's machine, not its client's, decides its visibility.
    #[test]
    fn the_filter_follows_the_machine_that_runs_an_mcp_session() {
        let mut list = SessionList::default();
        list.set_daemon(&workstation(), Some(&daemon(1)));
        list.set_daemon(&mac(), Some(&daemon(2)));
        list.set_saved(&mac(), vec![started_for_grok("w1", "Run the e2e", 20)]);
        list.set_remote(&workstation(), vec![held("w1", "e2e", 18)]);

        let mut filter = Filter::default();
        filter.toggle_machine(&workstation());
        list.set_filter(filter.clone());
        rebuild(&mut list, 30);
        assert_eq!(shown(&list), ["Run the e2e"]);

        filter.toggle_machine(&workstation());
        filter.toggle_machine(&mac());
        list.set_filter(filter);
        rebuild(&mut list, 30);
        assert!(shown(&list).is_empty(), "{:?}", shown(&list));
    }
}
