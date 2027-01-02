//! The session list: rho-ui-core's [`SessionList`], every machine's
//! sessions in one, fed from each daemon as rho-ui's desktop feeds its
//! sidebar, and laid out for the app as records ([`SessionListing`]): the
//! leads first, then active sessions, then the Snoozed and Settled
//! shelves. A session's agents, as rho-ui's
//! desktop lists them in its Agents tab, come of the same list
//! ([`AgentsListing`]).
//!
//! Each connection follows its daemon's jobs ([`follow`]) as rho-ui-core's
//! `JobFeed` asks: refresh, list the saved sessions again when the
//! sessions at work changed, or when a mark changed, hand both over, then
//! wait as [`JobFeed::next_wait`] says. A read that fails keeps the list as last
//! read, says it is stale ([`ListState::Stale`]), and is tried again.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use rho_ui_core::{
    session_list::{
        Activity, Filter, JobSession, LiveSession, RemoteSession, Row, SavedSession, Section,
        SessionList, StartedBy, UNTITLED,
    },
    DaemonIdentity, GitFolder, Kind, MachineId, NewSessionMark, Runtime, SessionId, SessionKey,
    SessionMark, SessionPullRequests, TurnInstant,
};

use crate::bot::Bots;

mod agents;
mod follow;
mod listing;
mod moves;
mod workspaces;

use agents::agents;
pub use agents::{AgentItem, AgentLine, AgentPart, AgentsListing, AgentsPart};
pub(crate) use follow::{follow, PullRequestList, Read, Relist};
use listing::listing;
pub use listing::{
    Heard, InboxActivity, ListBotKind, ListFold, ListItem, ListLine, ListRow, ListSection,
    ListToggle, Mark, MarkKind, SectionHeader, SessionListing, SessionOrigin, UnderMark,
};
pub use moves::{SessionMove, Snooze};
use workspaces::Workspaces;

/// Every machine's sessions in rho-ui-core's [`SessionList`], with what
/// the app last saw of it.
#[derive(Debug, Default)]
pub(crate) struct Sessions {
    list: SessionList,
    workspaces: Workspaces,
    /// Every session's pull requests as its machine's daemon last said,
    /// replaced whole by each answer or event, never merged.
    // rho-ui-core: rho-ui's desktop keeps and forgets these by machine
    // (`pull_requests.rs`, `PullRequests`); rho-ui-core reads a session's,
    // but has no GUI-free store of every machine's yet.
    pull_requests: HashMap<SessionKey, SessionPullRequests>,
    /// The machine the person keeps the list to, if any.
    only: Option<String>,
    shown: SessionListing,
    /// The agents of the sessions followed as last rebuilt, which can
    /// change while the listing doesn't: a worker's question it doesn't
    /// draw.
    agents_shown: HashMap<SessionKey, Option<AgentsListing>>,
}

impl Sessions {
    /// The listing as last rebuilt.
    pub(crate) fn listing(&self) -> &SessionListing {
        &self.shown
    }

    /// Takes a read of `machine`'s daemon, as rho-ui's desktop feeds its
    /// sidebar: what its children are and which sessions are Done, then
    /// its jobs, then its saved sessions.
    // rho-ui-core: making `JobSession`s of a daemon's `Jobs` and
    // `SavedSession`s of its `SessionSummary`s is rho-ui's (`sidebar.rs`
    // `set_jobs`, `set_saved`), restated here and below.
    pub(crate) fn read(&mut self, machine: &str, read: Read) {
        let machine = MachineId::from(machine);
        let key = |id: &SessionId| SessionKey::new(machine.clone(), id.clone());
        let Read {
            jobs,
            saved,
            failed: _,
        } = read;
        let children = jobs
            .children
            .iter()
            .map(|(id, child)| (key(id), child.clone()))
            .collect();
        self.list.set_children(&machine, children);
        let turns = jobs
            .last_turns
            .iter()
            .map(|(id, turn)| (key(id), *turn))
            .collect();
        self.list.set_last_turns(&machine, turns);
        if !jobs.bot_channels.is_empty() {
            let channels = jobs
                .bot_channels
                .iter()
                .map(|(id, channel)| (key(id), channel.clone()));
            self.list.note_bot_channels(channels);
        }
        let active = jobs
            .active
            .iter()
            .map(|job| JobSession {
                kind: job.kind(),
                workspace: self.workspaces.index(&machine, job.cwd()),
                id: key(job.session()),
                cwd: job.cwd().to_path_buf(),
                title: job.title().map(Arc::from),
                activity: job.activity(),
                turn_elapsed: job.turn_elapsed(),
                waits_since: job.waits_since(),
                parent: job.parent().map(key),
                parent_address: job.parent_address().cloned(),
                started_by: job.started_by_machine().cloned(),
                runtime: job.runtime(),
                updated: job.updated(),
                asks: job.person_requests().to_vec(),
            })
            .collect();
        self.list
            .set_jobs(&machine, active, TurnInstant::now(), now_unix());
        if let Some(saved) = saved {
            self.set_saved(&machine, saved);
        }
    }

    /// Replaces `machine`'s saved sessions with a fresh listing. A session
    /// one of another machine's started folds under that one while its own
    /// daemon's job names it (`parent_address`); the sessions `machine`'s
    /// started elsewhere lay over their own daemons' rows as rho-ui-core's
    /// `set_remote` merges them.
    fn set_saved(&mut self, machine: &MachineId, listing: rho_ui_core::SessionListing) {
        let rho_ui_core::SessionListing {
            sessions,
            remote,
            by_holder,
        } = listing;
        let key = |id: &SessionId| SessionKey::new(machine.clone(), id.clone());
        let mut remote: Vec<_> = remote
            .into_iter()
            .map(|session| {
                let there = self.list.machine_of(&session.address.machine);
                RemoteSession {
                    workspace: self.workspaces.index(&there, &session.cwd),
                    by: StartedBy::Session(key(&SessionId::from(session.parent.clone()))),
                    machine: Arc::from(session.machine.as_str()),
                    title: session.title.as_deref().map(Arc::from),
                    updated: i64::try_from(session.updated_at).unwrap_or(i64::MAX),
                    detached_since: session
                        .detached_since
                        .map(|since| i64::try_from(since).unwrap_or(i64::MAX)),
                    address: session.address,
                    cwd: session.cwd,
                }
            })
            .collect();
        remote.extend(by_holder.into_iter().map(|session| {
            let there = self.list.machine_of(&session.address.machine);
            RemoteSession {
                workspace: self.workspaces.index(&there, &session.cwd),
                by: StartedBy::Holder(session.holder.into()),
                machine: session.machine.into(),
                title: session.title.map(Into::into),
                updated: i64::try_from(session.updated_at).unwrap_or(i64::MAX),
                detached_since: session
                    .detached_since
                    .map(|x| i64::try_from(x).unwrap_or(i64::MAX)),
                address: session.address,
                cwd: session.cwd,
            }
        }));
        self.list.set_remote(machine, remote);
        let saved = sessions
            .into_iter()
            .map(|session| SavedSession {
                place: session.place().cloned(),
                created: session.created(),
                id: key(session.id()),
                workspace: self.workspaces.index(machine, session.cwd()),
                added: (session.added_dirs().iter())
                    .map(|dir| self.workspaces.index(machine, dir))
                    .collect(),
                cwd: session.cwd().to_path_buf(),
                title: session.title().map(Arc::from),
                updated: i64::try_from(session.updated_at()).unwrap_or(i64::MAX),
                mark: session.mark(),
                parent: session.parent().map(key),
                parent_address: session.parent_address().cloned(),
                started_by: session.started_by_machine().cloned(),
                kind: session.agent().map_or(Kind::Session, Kind::of),
                runtime: session.runtime(),
                agent: session.agent().map(str::to_owned),
            })
            .collect();
        self.list.set_saved(machine, saved);
    }

    /// Takes the pull requests `read` of `machine`'s sessions answered,
    /// each replacing what the machine said of that session, never merged.
    pub(crate) fn read_pull_requests(&mut self, machine: &MachineId, read: PullRequestList) {
        for (session, set) in read.sets {
            let key = SessionKey::new(machine.clone(), session);
            if self.pull_requests.get(&key) != Some(&set) {
                self.pull_requests.insert(key, set);
            }
        }
    }

    /// Takes what an event says session `key`'s pull requests are now,
    /// replacing what its machine said, never merging it.
    pub(crate) fn replace_pull_requests(&mut self, key: &SessionKey, set: SessionPullRequests) {
        if self.pull_requests.get(key) != Some(&set) {
            self.pull_requests.insert(key.clone(), set);
        }
    }

    /// Every session whose agent watches a pull request, as the daemons
    /// last said.
    fn watching(&self) -> HashSet<SessionKey> {
        self.pull_requests
            .iter()
            .filter(|(_, set)| set.linked.iter().any(|linked| linked.watched))
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Drops what `machine`'s last connection read of pull requests, as
    /// rho-ui's desktop does when one ends.
    pub(crate) fn disconnected(&mut self, machine: &str) {
        let machine = MachineId::from(machine);
        self.pull_requests.retain(|key, _| key.machine != machine);
    }

    /// Drops every session of `machine`, removed from the app.
    pub(crate) fn remove_machine(&mut self, machine: &str) {
        let machine = MachineId::from(machine);
        self.list.remove_machine(&machine);
        self.pull_requests.retain(|key, _| key.machine != machine);
    }

    /// Feeds the current per-machine bot state into `SessionList` so each
    /// bot's row pins at the top and its channel sessions fold under it.
    pub(crate) fn sync_bots(&mut self, bots: &Bots) -> bool {
        let mut changed = self.list.await_bots(bots.asked());
        for (machine, bot) in bots.known() {
            changed |= self.list.set_bots(&machine, bot);
        }
        changed
    }

    /// Opens, folds or pages what `toggle` names.
    pub(crate) fn toggle(&mut self, toggle: &ListToggle) {
        match toggle {
            ListToggle::Leads => self.list.toggle_section(Section::Leads),
            ListToggle::Shelf { shelf } => self.list.toggle(*shelf),
            ListToggle::More { shelf } => self.list.show_more(*shelf),
        }
    }

    /// The marks that make `step` of session `id` of `machine` now
    /// ([`moves::marks`]), grouped by the machine whose daemon keeps them:
    /// a family folds sessions of several machines.
    // rho-ui-core: marking a family on each of its machines is rho-ui's
    // (`app.rs` `mark_sessions`), restated here.
    pub(crate) fn marks(
        &self,
        machine: &str,
        id: &str,
        step: SessionMove,
    ) -> Vec<(String, Vec<(SessionId, NewSessionMark)>)> {
        let now = u64::try_from(now_unix()).unwrap_or(0);
        let marks = moves::marks(&self.list, &session_key(machine, id), step, now);
        let mut by_machine: Vec<(String, Vec<(SessionId, NewSessionMark)>)> = Vec::new();
        for (key, mark) in marks {
            let machine = key.machine.as_str();
            match by_machine.iter_mut().find(|(each, _)| each == machine) {
                Some((_, marks)) => marks.push((key.id, mark)),
                None => by_machine.push((machine.to_owned(), vec![(key.id, mark)])),
            }
        }
        by_machine
    }

    pub(crate) fn mark(&self, key: &SessionKey) -> Option<SessionMark> {
        self.list.row(key)?.mark
    }

    /// Show the move only once every machine in the family can take it.
    pub(crate) fn show_marks(&mut self, machine: &str, marks: &[(SessionId, NewSessionMark)]) {
        let now = u64::try_from(now_unix()).unwrap_or(0);
        for (id, mark) in marks {
            if let Some(shown) = SessionMark::stamped(mark, now) {
                self.list
                    .set_mark(&session_key(machine, id.as_str()), shown);
            }
        }
    }

    /// Session `session` of `machine`'s agents, as of the last rebuild;
    /// `None` for one with none to list (see `agents.rs`).
    pub(crate) fn agents(&self, machine: &str, session: &str) -> Option<AgentsListing> {
        agents(
            &self.list,
            self.workspaces.named(),
            &self.pull_requests,
            &session_key(machine, session),
        )
    }

    pub(crate) fn agent_questions(&self, machine: &str, session: &str) -> Option<Vec<String>> {
        let row = self.list.row(&session_key(machine, session))?;
        if row.bot.is_some() || row.in_channel || !matches!(row.activity, Activity::Waiting(_)) {
            return None;
        }
        Some(
            row.asks
                .iter()
                .filter(|ask| {
                    !ask.from_bot() && !ask.from_subagent() && !ask.title().trim().is_empty()
                })
                .map(|ask| ask.title().to_owned())
                .collect(),
        )
    }

    /// The folder of a session the machine listed. A row that only stands
    /// in for a bot's session has none.
    pub(crate) fn folder(&self, machine: &str, session: &str) -> Option<std::path::PathBuf> {
        let cwd = &self.list.row(&session_key(machine, session))?.cwd;
        (!cwd.as_os_str().is_empty()).then(|| cwd.clone())
    }

    /// Whether session `session` of `machine` is a subagent's, as the list
    /// last read it: rho-ui's desktop observes one rather than attach to
    /// it (`app.rs` `open_subagent`), as its run writes it.
    pub(crate) fn is_subagent(&self, machine: &str, session: &str) -> bool {
        (self.list.row(&session_key(machine, session))).is_some_and(Row::is_delegated)
    }

    pub(crate) fn in_channel(&self, machine: &str, session: &str) -> bool {
        let key = session_key(machine, session);
        self.list.bot_channel(&key).is_some() || self.list.row(&key).is_some_and(|r| r.in_channel)
    }

    /// Whether rho continues session `session` of `machine`, a subagent's
    /// whose run ended, as its row says: only its own loop does, and one
    /// whose runtime the row doesn't say yet counts as one that doesn't, as
    /// rho-ui's desktop has it (`subagent.rs` `continuable`).
    pub(crate) fn continues(&self, machine: &str, session: &str) -> bool {
        (self.list.row(&session_key(machine, session)))
            .is_some_and(|row| row.runtime == Some(Runtime::Rho))
    }

    /// Puts session `key` on screen, the one the person sees, whose Done
    /// [`Self::see_on_screen`] clears, or with `None` none. Putting the one
    /// there on screen again changes nothing, so a fold the person closed
    /// stays closed.
    pub(crate) fn show(&mut self, key: Option<&SessionKey>) {
        if self.list.on_screen() != key {
            self.list.set_on_screen(key);
        }
    }

    /// The session on screen.
    pub(crate) fn on_screen(&self) -> Option<&SessionKey> {
        self.list.on_screen()
    }

    /// Clears the Done of the session on screen, as the person sees it, and
    /// returns that session if it was Done, for its daemon to be told
    /// ([`rho_ui_core::Daemon::see_session`]), which keeps Done for every
    /// client: once per turn's end.
    pub(crate) fn see_on_screen(&mut self) -> Option<SessionKey> {
        self.list.mark_on_screen_seen()
    }

    /// Shows session `key` Done again, as its daemon still says, once
    /// telling it the person saw the session failed.
    pub(crate) fn unheard(&mut self, key: &SessionKey) {
        self.list.unheard_seen(key);
    }

    /// The folders of `machine` its daemon wasn't asked yet which project
    /// each is in, which are asked now ([`Self::learn`]).
    pub(crate) fn take_unasked(&mut self, machine: &str) -> Vec<PathBuf> {
        self.workspaces.take_unasked(&MachineId::from(machine))
    }

    /// Takes a connection to `machine`, whose daemon's hello named it
    /// `daemon` (none before rho 3.16), as rho-ui's desktop does on each:
    /// a session another machine's sessions started folds under its
    /// starter by the daemon that one names, a session it started for an
    /// outside agent names it as it named itself ([`ListRow::origin`]),
    /// and every folder of `machine` is asked about again.
    pub(crate) fn connected(&mut self, machine: &str, daemon: Option<&DaemonIdentity>) {
        let machine = MachineId::from(machine);
        if let Some(daemon) = daemon {
            self.list.name_daemon(&daemon.id, &daemon.name);
        }
        self.list
            .set_daemon(&machine, daemon.map(|daemon| &daemon.id));
        self.workspaces.ask_anew(&machine);
        // What an earlier connection read went with it, as on the desktop:
        // this one's first list answers afresh.
        self.pull_requests.retain(|key, _| key.machine != machine);
    }

    /// Names `machine`'s `folders` by their projects, as its daemon read
    /// them (`read`, in their order).
    pub(crate) fn learn(&mut self, machine: &str, folders: &[PathBuf], read: &[GitFolder]) {
        let machine = MachineId::from(machine);
        for (folder, read) in folders.iter().zip(read) {
            self.workspaces.learn(&machine, folder, read);
        }
    }

    /// Takes where `machine` keeps the folders of sessions in no project.
    pub(crate) fn set_scratch_root(&mut self, machine: &str, root: PathBuf) {
        self.workspaces
            .set_scratch_root(&MachineId::from(machine), root);
    }

    /// Records what an open session says of itself, which is newer than
    /// its machine's jobs: its title, what it is doing, and the folders it
    /// works in. Returns whether that changed the list; `None` for a
    /// session the list doesn't have, which it leaves out, as the phone
    /// opens only listed ones.
    pub(crate) fn set_live(&mut self, machine: &str, id: &str, live: Live) -> Option<bool> {
        let key = session_key(machine, id);
        let row = self.list.row(&key)?;
        let (cwd, workspace) = (row.cwd.clone(), row.workspace);
        let added = (live.added_dirs.as_deref()).map(|dirs| {
            dirs.iter()
                .map(|dir| self.workspaces.index(&key.machine, dir))
                .collect()
        });
        let live = LiveSession {
            typing: false,
            id: key,
            cwd,
            title: live.title,
            // A listed session is saved.
            placeholder: UNTITLED,
            activity: live.activity,
            kind: live.kind,
            added_dirs: live.added_dirs,
            runtime: live.runtime,
        };
        Some(self.list.set_live(live, workspace, added, now_unix()))
    }

    /// Forgets what open session `id` of `machine` said of itself, once
    /// nothing follows it: its row shows what the daemon's jobs say again.
    pub(crate) fn forget_live(&mut self, machine: &str, id: &str) {
        self.list.forget_live(&session_key(machine, id));
    }

    /// Searches for `query` from the next rebuild: titles, and the names
    /// of the projects sessions work in.
    pub(crate) fn search(&mut self, query: &str) {
        self.list.set_query(query);
    }

    /// Keeps the list to `machine`'s sessions, or with `None`, every
    /// machine's, from the next rebuild.
    pub(crate) fn keep_to(&mut self, machine: Option<String>) {
        self.only = machine;
    }

    /// Rebuilds the list of `machines`, every machine the app has, and
    /// returns the listing if it changed, or the agents of a session in
    /// `followed` did since they were last sent; one followed no more
    /// sends nothing.
    pub(crate) fn rebuild<'m>(
        &mut self,
        machines: impl IntoIterator<Item = &'m str>,
        followed: &HashSet<SessionKey>,
    ) -> Option<SessionListing> {
        let mut filter = Filter::default();
        if let Some(only) = &self.only {
            let machines: Vec<MachineId> = machines.into_iter().map(MachineId::from).collect();
            filter.only_machine(&MachineId::from(only.as_str()), &machines);
        }
        self.list.set_filter(filter);
        let named = self.workspaces.named();
        let watching = self.watching();
        self.list
            .rebuild(now_unix(), TurnInstant::now(), &watching, named);
        let prs = &self.pull_requests;
        let listing = listing(&self.list, named, prs);
        self.agents_shown.retain(|key, _| followed.contains(key));
        let agents: HashMap<_, _> = (followed.iter())
            .map(|key| (key.clone(), agents(&self.list, named, prs, key)))
            .collect();
        if listing == self.shown && agents == self.agents_shown {
            return None;
        }
        self.shown = listing.clone();
        self.agents_shown = agents;
        Some(listing)
    }
}

/// What an open session says of itself, for its row
/// ([`Sessions::set_live`]): rho-ui-core's `LiveSession` but for what the
/// list already knows of the row.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Live {
    /// The agent's title; `None` leaves the saved list's.
    pub(crate) title: Option<Arc<str>>,
    pub(crate) activity: Activity,
    /// By the agent it runs as, once the session says.
    pub(crate) kind: Option<Kind>,
    /// The folders its tools reach besides its own, once it says.
    pub(crate) added_dirs: Option<Vec<PathBuf>>,
    pub(crate) runtime: Option<Runtime>,
}

/// The time now, in Unix seconds.
fn now_unix() -> i64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
}

/// Session `session` of `machine`, as rho-ui-core keys it.
pub(crate) fn session_key(machine: &str, session: &str) -> SessionKey {
    SessionKey::new(MachineId::from(machine), SessionId::from(session))
}
