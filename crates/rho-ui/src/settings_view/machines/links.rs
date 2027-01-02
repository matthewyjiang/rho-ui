//! The links between machines, on the Machines page: what each connected
//! machine's daemon lists of the machines linked with it, as
//! [`Machines::links_of`] keeps it, put together into one picture of who
//! is linked with whom ([`Mesh`]), and the changes the page makes there:
//! link two machines ([`super::link_dialog`]), change what a linked
//! machine may do on one ([`super::link_inspector`]), unlink them, and
//! rename a machine.
//!
//! A daemon says nothing when a link comes up, drops or changes, so while
//! Settings is open each connected machine that links machines is read at
//! once, then every [`IDLE`], and again after each change the page makes.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, Context, Entity, Subscription, Task, Window};
use rho_ui_core::{
    Daemon, DaemonId, Grant, GrantChange, LinkPath, LinkState, MachineLink, PermissionMode,
    SessionKey,
};

use super::graph::{item_label, Item};
use super::SettingsView;
use crate::{
    machines::{KnownDaemons, MachineId, Machines, Presence, RemoteMachine},
    rho_settings::RhoSettings,
    settings::Settings,
    sidebar::SidebarView,
};

/// How often each machine's links are read while Settings is open, 5
/// seconds: rho's link supervisor reads its link store and redials on the
/// same beat (`STORE_POLL` and `MIN_BACKOFF` in rho's
/// `app/mesh/supervisor.rs`, 5 and 2 seconds), so a link made, dropped or
/// back shows within one more read.
const IDLE: Duration = Duration::from_secs(5);

/// The page's hold on the machines' links: the daemons it reads them
/// through, the record they are read into, and the sessions, for those
/// one machine's started on another.
pub(super) struct LinkFields {
    rho_settings: Entity<RhoSettings>,
    machine_list: Entity<Machines>,
    sidebar: Entity<SidebarView>,
    _poll: Task<()>,
    _subscriptions: [Subscription; 3],
}

/// One link, as the machines at its ends list it.
#[derive(Clone, Debug)]
pub(super) struct Linked {
    /// Its ends, in the graph's order: a machine in Rho UI first.
    pub(super) ends: [Item; 2],
    /// What each end keeps of the other, from that end's own list; `None`
    /// for an end Rho UI doesn't reach now, or doesn't have.
    pub(super) halves: [Option<Half>; 2],
}

/// One end's record of a link: the machine keeping it, and what it keeps.
#[derive(Clone, Debug)]
pub(super) struct Half {
    pub(super) keeper: MachineId,
    pub(super) link: MachineLink,
    /// Whether the keeper's Rho changes only the parts of a grant a change
    /// names ([`rho_ui_core::DaemonInfo::updates_grants`]).
    pub(super) updates_grants: bool,
}

/// A grant as the page knows it: from the machine that keeps it, or as
/// that machine last reported it to the other end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Kept {
    /// Read from its keeper, which Rho UI reaches: it can be changed.
    Here {
        keeper: MachineId,
        /// The other end.
        peer: DaemonId,
        grant: Grant,
    },
    /// Read from its keeper, whose Rho sets only whole grants, but with a
    /// mode a newer Rho names, which Rho UI can't send back: it can't be
    /// changed here. A Rho that changes only the parts named keeps it
    /// [`Self::Here`], with the mode alone read-only.
    Newer(Grant),
    /// As the keeper last reported it; `None` before it has.
    Reported(Option<Grant>),
}

impl Kept {
    /// The grant, as read or reported; `None` before its keeper has
    /// reported one.
    pub(super) fn grant(self) -> Option<Grant> {
        match self {
            Self::Here { grant, .. } | Self::Newer(grant) | Self::Reported(Some(grant)) => {
                Some(grant)
            }
            Self::Reported(None) => None,
        }
    }
}

impl Linked {
    /// The end whose half Rho UI reaches, the first if both.
    pub(super) fn reached_index(&self) -> Option<usize> {
        self.halves.iter().position(Option::is_some)
    }

    /// How the link is doing, as an end Rho UI reaches sees it.
    pub(super) fn state(&self) -> &LinkState {
        self.reached()
            .map_or(&LinkState::Unknown, |half| &half.link.state)
    }

    /// What the link says of the machine at its far end, as every other
    /// surface reads it ([`Presence::of_link`]).
    pub(super) fn presence(&self) -> Option<Presence> {
        Presence::of_link(self.state())
    }

    /// Whether the machine at its far end is asleep, which a stopped one
    /// isn't.
    pub(super) fn asleep(&self) -> bool {
        matches!(self.presence(), Some(Presence::Asleep(_)))
    }

    /// The half Rho UI reaches, if any, for unlinking.
    pub(super) fn reached(&self) -> Option<&Half> {
        self.halves[self.reached_index()?].as_ref()
    }

    /// The grant kept by end `index`, saying what the other end may do
    /// there.
    pub(super) fn kept(&self, index: usize) -> Kept {
        if let Some(half) = &self.halves[index] {
            let grant = half.link.may_here.clone();
            if grant.up_to.is_none() && !half.updates_grants {
                return Kept::Newer(grant);
            }
            return Kept::Here {
                keeper: half.keeper.clone(),
                peer: half.link.machine.clone(),
                grant,
            };
        }
        let other = &self.halves[1 - index];
        Kept::Reported(other.as_ref().and_then(|half| half.link.may_there.clone()))
    }

    /// Whether the link joins `a` and `b`, in either order.
    pub(super) fn joins(&self, a: &Item, b: &Item) -> bool {
        (self.ends[0] == *a && self.ends[1] == *b) || (self.ends[0] == *b && self.ends[1] == *a)
    }
}

/// What a link's chip says: how it crosses the network and how far apart
/// its ends are while it is up, else why it is down.
pub(super) fn chip_words(link: &Linked, mesh: &Mesh, cx: &App) -> String {
    // The end the state is about: the one Rho UI doesn't reach, as the
    // other reports it.
    let reached = link.reached_index().unwrap_or(0);
    let far = || item_label(&link.ends[1 - reached], mesh, cx);
    match link.state() {
        LinkState::Online { rtt_ms, .. } => {
            let path = match link.reached().and_then(|half| half.link.path) {
                Some(LinkPath::Direct) => Some("Direct"),
                Some(LinkPath::Relayed) => Some("Relayed"),
                _ => None,
            };
            let rtt = rtt_ms.map(|ms| format!("{ms} ms"));
            match (path, rtt) {
                (Some(path), Some(rtt)) => format!("{path} · {rtt}"),
                (Some(path), None) => path.to_owned(),
                (None, Some(rtt)) => rtt,
                (None, None) => "Online".to_owned(),
            }
        }
        LinkState::Connecting => "Connecting".to_owned(),
        LinkState::NeedsUpdate { .. } => {
            let update_here = link.reached().is_some_and(|half| half.link.update_here);
            let older = if update_here { reached } else { 1 - reached };
            format!("Update {}", item_label(&link.ends[older], mesh, cx))
        }
        LinkState::Unlinked { .. } => format!("Unlinked by {}", far()),
        _ if link.asleep() => format!("Waits for {}", far()),
        _ if matches!(link.presence(), Some(Presence::UnreachableSince(_))) => {
            "Unreachable".to_owned()
        }
        _ => "Unknown".to_owned(),
    }
}

/// Who is linked with whom, put together from every machine's list.
#[derive(Clone, Debug, Default)]
pub(super) struct Mesh {
    /// The machines linked with one in Rho UI that Rho UI doesn't have,
    /// and what that one calls each.
    pub(super) peers: Vec<(DaemonId, String)>,
    pub(super) links: Vec<Linked>,
    /// The node of each machine in Rho UI that another of one daemon
    /// doesn't stand for, as one added over ssh and over its bridge.
    nodes: HashMap<MachineId, MachineId>,
}

impl Mesh {
    /// The node that stands for `item`: for a machine of a daemon added
    /// twice, the first.
    fn node(&self, item: &Item) -> Item {
        match item {
            Item::Machine(id) => Item::Machine(self.nodes.get(id).unwrap_or(id).clone()),
            other => other.clone(),
        }
    }

    /// Whether `a` and `b` are one machine, as one added twice.
    pub(super) fn same_machine(&self, a: &MachineId, b: &MachineId) -> bool {
        self.node(&Item::Machine(a.clone())) == self.node(&Item::Machine(b.clone()))
    }

    /// The link between `a` and `b`, if any.
    pub(super) fn between(&self, a: &Item, b: &Item) -> Option<&Linked> {
        let (a, b) = (self.node(a), self.node(b));
        self.links.iter().find(|link| link.joins(&a, &b))
    }

    /// Whether `item` is a machine of a daemon another machine before it
    /// stands for, as one added twice: it has no links of its own.
    pub(super) fn is_duplicate(&self, item: &Item) -> bool {
        matches!(item, Item::Machine(id) if self.nodes.contains_key(id))
    }

    /// Each link of `item`, with the index of its other end.
    pub(super) fn links_of(&self, item: &Item) -> impl Iterator<Item = (&Linked, usize)> {
        let node = self.node(item);
        self.links.iter().filter_map(move |link| {
            let here = link.ends.iter().position(|end| *end == node)?;
            Some((link, 1 - here))
        })
    }

    /// The link `keeper` keeps by the name `name`, as a token of its MCP
    /// server names a machine, with the index of its other end.
    pub(super) fn linked_as(&self, keeper: &Item, name: &str) -> Option<(&Linked, usize)> {
        self.links_of(keeper).find(|(link, far)| {
            link.halves[1 - far]
                .as_ref()
                .is_some_and(|half| half.link.name == name)
        })
    }
}

impl LinkFields {
    pub(super) fn new(
        rho_settings: &Entity<RhoSettings>,
        machine_list: &Entity<Machines>,
        sidebar: &Entity<SidebarView>,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let connected = cx.observe(rho_settings, |this, _, cx| this.read_all_links(cx));
        let sessions = cx.observe(sidebar, |_, _, cx| cx.notify());
        let read = cx.observe(machine_list, |this, _, cx| {
            this.sync_graph(cx);
            cx.notify();
        });
        let poll = cx.spawn(async move |this, cx| loop {
            if this.update(cx, SettingsView::read_all_links).is_err() {
                break;
            }
            cx.background_executor().timer(IDLE).await;
        });
        Self {
            rho_settings: rho_settings.clone(),
            machine_list: machine_list.clone(),
            sidebar: sidebar.clone(),
            _poll: poll,
            _subscriptions: [connected, read, sessions],
        }
    }

    /// The daemon `item` is.
    fn daemon_of(&self, item: &Item, cx: &App) -> Option<DaemonId> {
        match item {
            Item::Machine(id) => self.daemon_id(id, cx),
            Item::Peer(daemon) => Some(daemon.clone()),
            Item::Devices(_) | Item::Client(..) | Item::MoreClients(_) => None,
        }
    }

    /// Each half of a link between `a` and `b` as an earlier link's
    /// failures are kept: by every machine in Rho UI that is one end, as
    /// one added twice is, and the daemon of the other.
    fn halves(&self, a: &Item, b: &Item, cx: &App) -> Vec<(MachineId, DaemonId)> {
        let (Some(a), Some(b)) = (self.daemon_of(a, cx), self.daemon_of(b, cx)) else {
            return Vec::new();
        };
        machine_ids(cx)
            .into_iter()
            .filter_map(|id| {
                let daemon = self.daemon_id(&id, cx)?;
                let other = if daemon == a {
                    &b
                } else if daemon == b {
                    &a
                } else {
                    return None;
                };
                Some((id, other.clone()))
            })
            .collect()
    }

    /// The sessions on `on` that sessions on `from` started, newest first,
    /// each with the session that started it.
    pub(super) fn started(
        &self,
        from: &Item,
        on: &Item,
        cx: &App,
    ) -> Vec<(SessionKey, SessionKey)> {
        let (Some(from), Some(on)) = (self.daemon_of(from, cx), self.daemon_of(on, cx)) else {
            return Vec::new();
        };
        self.sidebar
            .read(cx)
            .list()
            .started_on(&from, &on, |machine| self.daemon_id(machine, cx))
            .into_iter()
            .filter_map(|row| Some((row.id.clone(), row.parent.as_ref()?.id.clone())))
            .collect()
    }

    pub(super) fn daemon(&self, machine: &MachineId, cx: &App) -> Option<Daemon> {
        self.rho_settings.read(cx).daemon(machine)
    }

    /// Whether `machine` is connected and its Rho links machines.
    pub(super) fn links_machines(&self, machine: &MachineId, cx: &App) -> bool {
        self.daemon(machine, cx)
            .is_some_and(|daemon| daemon.info().links_machines())
    }

    /// Whether any connected machine's Rho links machines.
    pub(super) fn any_links_machines(&self, cx: &App) -> bool {
        let rho_settings = self.rho_settings.read(cx);
        rho_settings
            .machines()
            .filter_map(|machine| rho_settings.daemon(machine))
            .any(|daemon| daemon.info().links_machines())
    }

    /// The name `machine`'s daemon gave itself as it connected.
    pub(super) fn daemon_name(&self, machine: &MachineId, cx: &App) -> Option<String> {
        let daemon = self.daemon(machine, cx)?;
        Some(daemon.info().identity()?.name.clone())
    }

    /// Why the last change to what `keeper` lets `peer` do failed.
    pub(super) fn failure(&self, keeper: &MachineId, peer: &DaemonId, cx: &App) -> Option<String> {
        let machines = self.machine_list.read(cx);
        machines.link_failure(keeper, peer).map(ToString::to_string)
    }

    /// The daemon `machine` is: as its connection says, or, while it has
    /// none, as its hello last named.
    fn daemon_id(&self, machine: &MachineId, cx: &App) -> Option<DaemonId> {
        match self.daemon(machine, cx) {
            Some(daemon) => daemon.info().identity().map(|identity| identity.id.clone()),
            None => KnownDaemons::of(machine, cx),
        }
    }

    /// Who is linked with whom, as last read: the machines of `ids`, in
    /// Rho UI's order, then the machines linked with them that Rho UI
    /// doesn't have. A machine Rho UI doesn't reach now is known by the
    /// daemon its hello last named.
    pub(super) fn mesh(&self, ids: &[MachineId], cx: &App) -> Mesh {
        // Each daemon is the first machine in `ids` that is it: one daemon
        // added twice, as over ssh and its bridge, is one node, and its
        // links are read through whichever is connected.
        let daemons: Vec<(&MachineId, Option<DaemonId>)> =
            ids.iter().map(|id| (id, self.daemon_id(id, cx))).collect();
        let mut machines: HashMap<DaemonId, MachineId> = HashMap::new();
        for (id, daemon) in &daemons {
            if let Some(daemon) = daemon {
                machines
                    .entry(daemon.clone())
                    .or_insert_with(|| (*id).clone());
            }
        }
        let item_of = |daemon: &DaemonId| {
            machines.get(daemon).map_or_else(
                || Item::Peer(daemon.clone()),
                |machine| Item::Machine(machine.clone()),
            )
        };
        let record = self.machine_list.read(cx);
        let mut listed = HashSet::new();
        let lists: Vec<(&MachineId, Item, bool, Vec<MachineLink>)> = daemons
            .iter()
            .filter(|(id, _)| self.links_machines(id, cx))
            .filter_map(|(id, daemon)| {
                let this = match daemon {
                    Some(daemon) if !listed.insert(daemon.clone()) => return None,
                    Some(daemon) => item_of(daemon),
                    None => Item::Machine((*id).clone()),
                };
                let updates_grants = self
                    .daemon(id, cx)
                    .is_some_and(|daemon| daemon.info().updates_grants());
                Some((*id, this, updates_grants, record.links_of(id)?))
            })
            .collect();
        let mut mesh = Mesh {
            nodes: daemons
                .iter()
                .filter_map(|(id, daemon)| {
                    let node = machines.get(daemon.as_ref()?)?;
                    (node != *id).then(|| ((*id).clone(), node.clone()))
                })
                .collect(),
            ..Mesh::default()
        };
        for (keeper, this, updates_grants, list) in lists {
            for link in list {
                let other = item_of(&link.machine);
                if let Item::Peer(id) = &other {
                    if !mesh.peers.iter().any(|(peer, _)| peer == id) {
                        mesh.peers.push((id.clone(), link.name.clone()));
                    }
                }
                let half = Half {
                    keeper: keeper.clone(),
                    link,
                    updates_grants,
                };
                if let Some(known) = mesh
                    .links
                    .iter_mut()
                    .find(|known| known.joins(&this, &other))
                {
                    let index = usize::from(known.ends[1] == this);
                    known.halves[index] = Some(half);
                } else {
                    mesh.links.push(Linked {
                        ends: [this.clone(), other],
                        halves: [Some(half), None],
                    });
                }
            }
        }
        mesh
    }
}

impl SettingsView {
    /// Reads every connected machine's links that Rho links machines, as
    /// after a change, and each one's MCP server. One read runs on each
    /// machine at a time.
    pub(super) fn read_all_links(&mut self, cx: &mut Context<'_, Self>) {
        let links = &self.machines.links;
        let due: Vec<(MachineId, Daemon)> = links
            .rho_settings
            .read(cx)
            .machines()
            .filter_map(|machine| Some((machine.clone(), links.daemon(machine, cx)?)))
            .filter(|(_, daemon)| daemon.info().links_machines())
            .collect();
        links.machine_list.update(cx, |machines, cx| {
            for (machine, daemon) in &due {
                drop(machines.read_links(machine, daemon, cx));
            }
        });
        self.read_all_mcp(cx);
    }

    /// Two machines were linked: what failed on an earlier link between
    /// them, if any, is forgotten.
    pub(super) fn linked(&mut self, a: &MachineId, b: &MachineId, cx: &mut Context<'_, Self>) {
        let links = &self.machines.links;
        let halves = links.halves(&Item::Machine(a.clone()), &Item::Machine(b.clone()), cx);
        links
            .machine_list
            .update(cx, |machines, cx| machines.clear_link_failures(&halves, cx));
    }

    /// Shows the newest of the sessions on `on` that sessions on `from`
    /// started that can open, under its starter, or its starter, when only
    /// another machine lists it; then closes Settings.
    pub(super) fn show_started(
        &mut self,
        from: &Item,
        on: &Item,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let started = self.machines.links.started(from, on, cx);
        let opened = self.machines.links.sidebar.update(cx, |sidebar, cx| {
            started
                .iter()
                .any(|(id, parent)| sidebar.open(id, cx) || sidebar.open(parent, cx))
        });
        if opened {
            window.close_dialog(cx);
        }
    }

    /// Links changed, as after a link, unlink or rename: reads begun
    /// before are dropped, and every machine's links are read again.
    pub(super) fn links_changed(&mut self, cx: &mut Context<'_, Self>) {
        self.machines
            .links
            .machine_list
            .update(cx, |machines, _| machines.links_changed());
        self.read_all_links(cx);
    }

    /// Who is linked with whom, among every machine in Rho UI.
    pub(super) fn mesh(&self, cx: &App) -> Mesh {
        self.machines.links.mesh(&machine_ids(cx), cx)
    }

    /// Makes `change` to what the other end of a link, `peer`, may do on
    /// `keeper`, as [`Machines::change_grant`] does.
    pub(super) fn change_grant(
        &mut self,
        keeper: &MachineId,
        peer: DaemonId,
        change: GrantChange,
        cx: &mut Context<'_, Self>,
    ) {
        let links = &self.machines.links;
        let Some(daemon) = links.daemon(keeper, cx) else {
            return;
        };
        links.machine_list.update(cx, |machines, cx| {
            machines.change_grant(keeper, &daemon, peer, change, cx);
        });
    }

    /// Unlinks the link `ends` join, through the end Rho UI reaches, then
    /// shows nothing in the inspector and reads every machine's links
    /// again. It runs on after Settings closes: the user confirmed it.
    pub(super) fn unlink(&mut self, ends: &[Item; 2], cx: &mut Context<'_, Self>) {
        let mesh = self.mesh(cx);
        let Some(half) = mesh.between(&ends[0], &ends[1]).and_then(Linked::reached) else {
            return;
        };
        let Some(daemon) = self.machines.links.daemon(&half.keeper, cx) else {
            return;
        };
        let (keeper, name, peer) = (
            half.keeper.clone(),
            half.link.name.clone(),
            half.link.machine.clone(),
        );
        let halves = self.machines.links.halves(&ends[0], &ends[1], cx);
        let machine_list = self.machines.links.machine_list.clone();
        cx.spawn(async move |this, cx| {
            let unlinked = daemon.unlink_machine(&name).await;
            machine_list.update(cx, |machines, cx| match &unlinked {
                Ok(_) => machines.clear_link_failures(&halves, cx),
                Err(error) => {
                    let failure = format!("Couldn't unlink: {error}").into();
                    machines.set_link_failure(&keeper, &peer, failure, cx);
                }
            });
            let _ = this.update(cx, |this, cx| {
                if unlinked.is_ok() {
                    this.inspect(None, cx);
                }
                this.links_changed(cx);
            });
        })
        .detach();
    }
}

/// Every machine in Rho UI, this one first, as the settings list them.
pub(super) fn machine_ids(cx: &App) -> Vec<MachineId> {
    std::iter::once(MachineId::local())
        .chain(
            cx.global::<Settings>()
                .machines
                .iter()
                .map(RemoteMachine::id),
        )
        .collect()
}

/// The modes a grant may allow, from least to most permissive, as rho
/// orders them.
pub(super) const MODES: [PermissionMode; 5] = [
    PermissionMode::Plan,
    PermissionMode::Supervised,
    PermissionMode::AllowEdits,
    PermissionMode::Auto,
    PermissionMode::Bypass,
];
