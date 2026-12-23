//! Linking a machine with the others: with the one that vouches for it
//! ([`Links::via`]) first, then with each machine that one is linked with,
//! which the new machine's daemon asks it for (`Daemon::link_all`, rho
//! 3.19), so each daemon applies its own restrictions. One the vouching
//! machine isn't linked with is linked directly, while Rho UI reaches it.
//! A machine asleep, or that didn't answer, is asked again once a read of
//! the vouching machine's links ([`Machines::read_links`]) finds it online
//! since a time it wasn't asked at. [`Setups`] keeps what still waits
//! across runs. What a round makes shows in a toast ([`JoinToast`]), but
//! for the first of the Set up step, which its own page shows.

use gpui_kit::{App, AsyncApp, Context, Task};
use rho_ui_core::{
    Daemon, DaemonError, DaemonId, Grant, LinkAllOutcome, LinkError, LinkSide, LinkState,
    LinkedWith, ListenRefusal, MachineLink, MeshError, VouchRefusal,
};
use serde::{Deserialize, Serialize};

use super::joins::JoinToast;
use super::setup::{machine_id, Setup, Setups};
use super::{KnownDaemons, MachineId, Machines};

/// The links one machine is to have.
#[derive(Serialize, Deserialize)]
pub(crate) struct Links {
    pub(crate) via: Via,
    /// The link with `via`, which the rest wait for.
    pub(crate) step: Step,
    /// Whether that link was read, so its going is the person's unlinking.
    seen: bool,
    pub(crate) peers: Vec<Peer>,
    /// Since when that link was online as it was last asked through, and
    /// found down: the peers are asked again once it is back.
    #[serde(skip)]
    down_at: Option<u64>,
    /// The request on its way: it ends with these links, so its answer is
    /// never taken for that of others.
    #[serde(skip)]
    running: Option<Task<()>>,
    /// The connections that closed as a request ran: not asked again until
    /// one is another.
    #[serde(skip)]
    closed: Vec<[Daemon; 2]>,
    #[serde(skip)]
    tell: Tell,
}

/// The machine that vouches for the new one.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Via {
    #[serde(with = "machine_id")]
    pub(crate) machine: MachineId,
    pub(crate) daemon: DaemonId,
}

/// Another machine to link the new one with.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Peer {
    pub(crate) id: DaemonId,
    pub(crate) name: String,
    pub(crate) step: Step,
    route: Route,
    #[serde(skip)]
    asked: Asked,
}

/// How a machine is linked with. It stays as offered: one the vouching
/// machine unlinks meanwhile isn't linked past it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Route {
    /// The vouching machine, linked with it, asks it.
    Through,
    /// Rho UI, which reaches both.
    Direct,
}

/// When a machine was last asked for its link, this run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Asked {
    #[default]
    Never,
    /// While the vouching machine didn't say it was online.
    Away,
    /// While it was online since this time, as the vouching machine said.
    OnlineSince(u64),
}

impl Asked {
    fn at(online_since: Option<u64>) -> Self {
        online_since.map_or(Self::Away, Self::OnlineSince)
    }
}

impl Peer {
    /// One the vouching machine is linked with.
    pub(crate) fn waiting(id: DaemonId, name: String) -> Self {
        Self {
            id,
            name,
            step: Step::Waiting,
            route: Route::Through,
            asked: Asked::Never,
        }
    }

    pub(crate) fn was_asked(&self) -> bool {
        self.asked != Asked::Never
    }
}

/// Where a link is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Step {
    Waiting,
    Linked,
    /// `by` lets `whom` do less there than a new link may, so it isn't
    /// linked.
    Restricted {
        by: String,
        whom: String,
    },
    /// It accepts no device a linked machine vouches for.
    NotAccepted,
    /// This machine is on no network the others reach it over.
    NoNetwork(String),
    /// It failed, in words for the person.
    Failed(String),
}

impl Step {
    /// Whether there is nothing to wait for or to do again.
    fn is_settled(&self) -> bool {
        matches!(
            self,
            Self::Linked | Self::Restricted { .. } | Self::NotAccepted
        )
    }
}

/// Which rounds a toast tells of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tell {
    /// None, while the Done step shows the first.
    Nothing,
    /// The first, whatever it made.
    First,
    /// Those that made something.
    #[default]
    Changes,
}

/// Which link a request makes.
#[derive(Clone)]
enum End {
    Via,
    Peer(DaemonId),
}

impl Links {
    pub(super) fn is_settled(&self) -> bool {
        match self.step {
            Step::Linked => self.peers.iter().all(|peer| peer.step.is_settled()),
            _ => self.step.is_settled(),
        }
    }

    /// Whether they link the machine with nothing it isn't linked with.
    fn is_empty(&self) -> bool {
        self.step == Step::Linked && self.peers.is_empty()
    }

    /// What is left of them once `machine`, whose daemon is `daemon`, is
    /// gone from Rho UI: none it was still to vouch for, or be linked with.
    pub(super) fn without(
        mut self,
        machine: &MachineId,
        daemon: Option<&DaemonId>,
    ) -> Option<Self> {
        let vouches = self.via.machine == *machine;
        if vouches && !self.step.is_settled() {
            return None;
        }
        self.peers
            .retain(|peer| peer.step.is_settled() || !(vouches || Some(&peer.id) == daemon));
        Some(self)
    }

    /// Whether a request is on its way.
    pub(crate) fn is_busy(&self) -> bool {
        self.running.is_some()
    }

    /// Whether `peer` waits for `newcomer` and the vouching machine to
    /// reach each other, as `machines` last read.
    pub(crate) fn waits_for_via(
        &self,
        newcomer: &MachineId,
        peer: &Peer,
        machines: &Machines,
    ) -> bool {
        let links = machines.live_links(newcomer);
        let with_via = live(&links, &self.via.daemon);
        peer.route == Route::Through
            && self.seen
            && with_via.is_none_or(|link| online_since(link).is_none())
    }

    fn is_closed(&self, ends: [&Daemon; 2]) -> bool {
        self.closed
            .iter()
            .any(|[a, b]| a.is_same_connection(ends[0]) && b.is_same_connection(ends[1]))
    }

    /// Has each machine still waited for asked anew once it can be.
    fn ask_again(&mut self) {
        self.down_at = None;
        for peer in &mut self.peers {
            if peer.step == Step::Waiting {
                peer.asked = Asked::Never;
            }
        }
    }

    fn peer_mut(&mut self, id: &DaemonId) -> Option<&mut Peer> {
        self.peers.iter_mut().find(|peer| peer.id == *id)
    }
}

/// Whether `link` stands: one side didn't unlink the other.
fn is_live(link: &MachineLink) -> bool {
    !matches!(link.state, LinkState::Unlinked { .. })
}

/// The link of `links` with `machine`, while it stands.
fn live<'a>(links: &'a [MachineLink], machine: &DaemonId) -> Option<&'a MachineLink> {
    (links.iter()).find(|link| link.machine == *machine && is_live(link))
}

/// Since when `link` is online.
fn online_since(link: &MachineLink) -> Option<u64> {
    match link.state {
        LinkState::Online { since, .. } => Some(since),
        _ => None,
    }
}

/// Where the link with `link`'s machine starts, as the vouching machine,
/// called `via`, says: not one either of the two restricts.
fn start_of(link: &MachineLink, via: &str) -> Step {
    let restricted = |by: &str, whom: &str| Step::Restricted {
        by: by.to_owned(),
        whom: whom.to_owned(),
    };
    let lowered = |grant: &Grant| *grant != Grant::default();
    if link.may_there.as_ref().is_some_and(lowered) {
        restricted(&link.name, via)
    } else if lowered(&link.may_here) {
        restricted(via, &link.name)
    } else if link.vouch_accepted == Some(false) {
        Step::NotAccepted
    } else {
        Step::Waiting
    }
}

/// What linking came to: `None` when a connection closed meanwhile.
type Came = Option<Step>;

/// Links `other` with `newcomer`, called `names`, unless `other` restricts
/// `via`, the machine that vouches for `newcomer`, by its daemon and name.
async fn link(
    [other, newcomer]: [Daemon; 2],
    names: [String; 2],
    via: Option<(DaemonId, String)>,
) -> Came {
    if let Some((via, whom)) = via {
        match other.links().await {
            Ok(links) => {
                let link = live(&links, &via);
                if link.is_some_and(|link| link.may_here != Grant::default()) {
                    let [by, _] = names;
                    return Some(Step::Restricted { by, whom });
                }
            }
            Err(DaemonError::Closed) => return None,
            Err(why) => return Some(Step::Failed(why.to_string())),
        }
    }
    let mut refusal = None;
    let linked = other
        .link_with_listen(&newcomer, |_, reply| refusal = reply.err())
        .await;
    let Err(error) = linked else {
        return Some(Step::Linked);
    };
    let [other_name, newcomer_name] = &names;
    match error.error {
        MeshError::Daemon(DaemonError::Closed) => return None,
        MeshError::AlreadyLinked => {
            let id = |daemon: &Daemon| daemon.info().identity().map(|known| known.id.clone());
            let lists = async |daemon: &Daemon, id: Option<DaemonId>| {
                let links = daemon.links().await.unwrap_or_default();
                id.is_some_and(|id| live(&links, &id).is_some())
            };
            if lists(&other, id(&newcomer)).await && lists(&newcomer, id(&other)).await {
                return Some(Step::Linked);
            }
            let words = format!("Unlink {other_name} and {newcomer_name} on both machines first.");
            return Some(Step::Failed(words));
        }
        MeshError::CannotListen(_)
            if matches!(refusal, Some(ListenRefusal::NoOverlayAddress { .. })) =>
        {
            let which = match error.side {
                LinkSide::From => other_name,
                LinkSide::To | LinkSide::Either => newcomer_name,
            };
            return Some(Step::NoNetwork(which.clone()));
        }
        _ => {}
    }
    let (said, details) = link_problem(&error, other_name, newcomer_name, refusal.as_ref());
    Some(Step::Failed(match details {
        Some(details) => format!("{said} {details}"),
        None => said,
    }))
}

impl Setups {
    /// The links `newcomer`'s Set up step offers: with the first connected
    /// machine that links machines, those it is linked with, and the others
    /// in Rho UI. One known to restrict it is listed as such. `None` when it
    /// can't link, or is linked with all of them.
    pub(crate) fn offered_links(&self, newcomer: &MachineId, cx: &App) -> Option<Links> {
        let setup = self.get(newcomer)?;
        let daemon = self.reached(newcomer, setup.daemon.as_ref(), cx)?;
        let id = daemon.info().identity()?.id.clone();
        if !daemon.info().links_machines() {
            return None;
        }
        let (machine, via, via_id) = (self.others(newcomer, cx).into_iter())
            .filter(|(_, other)| other.info().links_machines())
            .find_map(|(machine, other)| {
                let other_id = other.info().identity()?.id.clone();
                (other_id != id).then_some((machine, other, other_id))
            })?;
        let machines = self.machines.read(cx);
        let already = machines.live_links(newcomer);
        let is_linked = |id: &DaemonId| live(&already, id).is_some();
        let step = if is_linked(&via_id) {
            Step::Linked
        } else {
            Step::Waiting
        };
        let mut peers = Vec::new();
        let listed = machines.live_links(&machine);
        if daemon.info().joins_once() && via.info().joins_once() {
            let name = machines.label(&machine);
            peers.extend(listed.iter().map(|link| Peer {
                step: start_of(link, &name),
                ..Peer::waiting(link.machine.clone(), link.name.clone())
            }));
        }
        for (other, other_id) in KnownDaemons::all(cx) {
            let known = other_id == via_id || live(&listed, &other_id).is_some();
            if !known && machines.get(&other).is_some() {
                peers.push(Peer {
                    route: Route::Direct,
                    ..Peer::waiting(other_id, machines.label(&other).into())
                });
            }
        }
        peers.retain(|peer| peer.id != id && !is_linked(&peer.id));
        let links = Links {
            via: Via {
                machine,
                daemon: via_id,
            },
            step,
            seen: false,
            peers,
            running: None,
            down_at: None,
            closed: Vec::new(),
            tell: Tell::Nothing,
        };
        (!links.is_empty()).then_some(links)
    }

    /// Links `newcomer`, whose daemon is `daemon`, with each of `peers`,
    /// machines `via` is linked with, now that it is linked with `via`.
    pub(crate) fn link_rest(
        &mut self,
        newcomer: &MachineId,
        daemon: DaemonId,
        via: Via,
        peers: Vec<Peer>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.get(newcomer).is_none() {
            let setup = Setup::new(newcomer.clone(), Some(daemon), via.machine.clone());
            self.list.push(setup);
        }
        if let Some(setup) = self.get_mut(newcomer) {
            setup.links = Some(Links {
                via,
                step: Step::Linked,
                seen: false,
                peers,
                running: None,
                down_at: None,
                closed: Vec::new(),
                tell: Tell::First,
            });
        }
        self.drive_links(newcomer, cx);
        self.changed(cx);
    }

    /// Tries `newcomer`'s link with `peer` again, or with `None` the one
    /// with the machine that vouches for it.
    pub(crate) fn retry_link(
        &mut self,
        newcomer: &MachineId,
        peer: Option<&DaemonId>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(links) = self
            .get_mut(newcomer)
            .and_then(|setup| setup.links.as_mut())
        else {
            return;
        };
        links.closed.clear();
        links.down_at = None;
        match peer {
            Some(id) => {
                if let Some(peer) = links.peer_mut(id) {
                    peer.step = Step::Waiting;
                    peer.asked = Asked::Never;
                }
            }
            None => links.step = Step::Waiting,
        }
        self.drive_links(newcomer, cx);
        self.changed(cx);
    }

    /// Asks for the next of `newcomer`'s links that can be made now, one
    /// request at a time: with the machine that vouches for it, then those
    /// through it, then the rest.
    pub(super) fn drive_links(&mut self, newcomer: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(setup) = self.get(newcomer) else {
            return;
        };
        let Some(links) = setup.links.as_ref().filter(|links| !links.is_busy()) else {
            return;
        };
        let Some(daemon) = self.reached(newcomer, setup.daemon.as_ref(), cx) else {
            return;
        };
        let via = links.via.clone();
        match links.step {
            Step::Waiting => {
                let other = self.reached(&via.machine, Some(&via.daemon), cx);
                if let Some(other) = other.filter(|other| !links.is_closed([other, &daemon])) {
                    self.link_with(newcomer, End::Via, [other, daemon], cx);
                }
                return;
            }
            Step::Linked => {}
            _ => return,
        }
        let machines = self.machines.read(cx);
        let Some(read) = machines.mesh.get(newcomer) else {
            return;
        };
        let with_via = live(&read.links, &via.daemon);
        let is_online = with_via.is_some_and(|link| online_since(link).is_some());
        let is_back = links.down_at.is_some()
            && with_via.is_some_and(|link| {
                let since = online_since(link);
                since.is_some() && since != links.down_at
            });
        let unlinked = with_via.is_none() && links.seen;
        // What another daemon now at its address lists says nothing.
        let listed = (KnownDaemons::of(&via.machine, cx).as_ref() == Some(&via.daemon))
            .then(|| machines.mesh.get(&via.machine))
            .flatten()
            .map(|mesh| mesh.links.as_slice());
        let known = KnownDaemons::all(cx);
        let in_rho_ui = |id: &DaemonId| {
            (known.iter())
                .find(|(machine, daemon)| daemon == id && machines.get(machine).is_some())
                .map(|(machine, _)| machine)
        };
        let mut gone = Vec::new();
        let mut through = Vec::new();
        let mut direct = None;
        for peer in links.peers.iter().filter(|peer| peer.step == Step::Waiting) {
            match (peer.route, listed) {
                // The person unlinked the two.
                _ if unlinked => gone.push(peer.id.clone()),
                (Route::Through, None) => {}
                (Route::Through, Some(listed)) => match live(listed, &peer.id) {
                    None => gone.push(peer.id.clone()),
                    Some(link) => {
                        let since = online_since(link);
                        let due = is_back
                            || peer.asked == Asked::Never
                            || (since.is_some() && peer.asked != Asked::at(since));
                        if due && is_online {
                            through.push((peer.id.clone(), since));
                        }
                    }
                },
                (Route::Direct, _) => match in_rho_ui(&peer.id) {
                    None => gone.push(peer.id.clone()),
                    Some(machine) => {
                        let other = (self.reached(machine, Some(&peer.id), cx))
                            .filter(|other| !links.is_closed([other, &daemon]));
                        direct = direct.or(other.map(|other| (peer.id.clone(), other)));
                    }
                },
            }
        }
        if links.is_closed([&daemon, &daemon]) {
            through.clear();
        }
        let is_read = with_via.is_some();
        // The first round is over: the rest wait for a machine to wake.
        let waits = is_online && listed.is_some() && through.is_empty() && direct.is_none();
        let Some(links) = self
            .get_mut(newcomer)
            .and_then(|setup| setup.links.as_mut())
        else {
            return;
        };
        links.seen |= is_read;
        if is_back {
            links.ask_again();
        }
        links.peers.retain(|peer| !gone.contains(&peer.id));
        if waits && links.tell == Tell::Nothing {
            links.tell = Tell::Changes;
        }
        if !through.is_empty() {
            self.ask(newcomer, daemon, via.daemon, through, cx);
        } else if let Some((peer, other)) = direct {
            self.link_with(newcomer, End::Peer(peer), [other, daemon], cx);
        }
    }

    /// Links `newcomer` with the machine at `end`: `ends` are that one's
    /// daemon and its own.
    fn link_with(
        &mut self,
        newcomer: &MachineId,
        end: End,
        ends: [Daemon; 2],
        cx: &mut Context<'_, Self>,
    ) {
        let label = self.machines.read(cx).label(newcomer).to_string();
        let machines = self.machines.clone();
        let Some(links) = self
            .get_mut(newcomer)
            .and_then(|setup| setup.links.as_mut())
        else {
            return;
        };
        let via_name = machines.read(cx).label(&links.via.machine).to_string();
        let (name, via) = match &end {
            End::Via => (via_name, None),
            End::Peer(id) => (
                (links.peer_mut(id)).map_or_else(String::new, |peer| peer.name.clone()),
                Some((links.via.daemon.clone(), via_name)),
            ),
        };
        let machine = newcomer.clone();
        links.running = Some(cx.spawn(async move |this, cx: &mut AsyncApp| {
            let came = link(ends.clone(), [name, label], via).await;
            let _ = this.update(cx, |this, cx| {
                this.came(&machine, &end, &ends, came, cx);
            });
        }));
    }

    /// Takes in what linking `newcomer` with the machine at `end` came to,
    /// and reads both machines' links.
    fn came(
        &mut self,
        newcomer: &MachineId,
        end: &End,
        ends: &[Daemon; 2],
        came: Came,
        cx: &mut Context<'_, Self>,
    ) {
        let label = self.machines.read(cx).label(newcomer);
        let Some(links) = self
            .get_mut(newcomer)
            .and_then(|setup| setup.links.as_mut())
        else {
            return;
        };
        links.running = None;
        let linked = came == Some(Step::Linked);
        let mut toast = None;
        match (came, end) {
            (None, _) => links.closed.push(ends.clone()),
            (Some(step), End::Via) => links.step = step,
            (Some(step), End::Peer(id)) => {
                let tell = links.tell;
                if let Some(peer) = links.peer_mut(id) {
                    peer.step = step;
                    if linked && tell != Tell::Nothing {
                        let names = [peer.name.clone()];
                        toast = Some(JoinToast::linked(
                            newcomer,
                            &label,
                            &names,
                            Vec::new(),
                            Vec::new(),
                        ));
                    }
                }
            }
        }
        let other = match end {
            End::Via => Some(links.via.machine.clone()),
            End::Peer(id) => (KnownDaemons::all(cx).into_iter())
                .find(|(_, daemon)| daemon == id)
                .map(|(machine, _)| machine),
        };
        if linked {
            let [there, here] = ends;
            self.machines.update(cx, |machines, cx| {
                machines.links_changed();
                drop(machines.read_links(newcomer, here, cx));
                if let Some(other) = &other {
                    drop(machines.read_links(other, there, cx));
                }
            });
        }
        if let Some(toast) = toast {
            self.machines.update(cx, |_, cx| cx.emit(toast));
        }
        self.drive_links(newcomer, cx);
        self.changed(cx);
    }

    /// Has `newcomer` ask `via` to link it with each of `due`, each with
    /// since when it is online.
    fn ask(
        &mut self,
        newcomer: &MachineId,
        daemon: Daemon,
        via: DaemonId,
        due: Vec<(DaemonId, Option<u64>)>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(links) = self
            .get_mut(newcomer)
            .and_then(|setup| setup.links.as_mut())
        else {
            return;
        };
        for (id, since) in &due {
            if let Some(peer) = links.peer_mut(id) {
                peer.asked = Asked::at(*since);
            }
        }
        let due: Vec<DaemonId> = due.into_iter().map(|(id, _)| id).collect();
        let machine = newcomer.clone();
        links.running = Some(cx.spawn(async move |this, cx: &mut AsyncApp| {
            let answered = daemon.link_all(&via, Some(due.clone())).await;
            let _ = this.update(cx, |this, cx| {
                this.answered(&machine, &daemon, &due, answered, cx);
            });
        }));
    }

    /// Takes in what a round of `newcomer`'s, asking for `due`, came to,
    /// says so, and reads the links it changed.
    fn answered(
        &mut self,
        newcomer: &MachineId,
        daemon: &Daemon,
        due: &[DaemonId],
        answered: Result<Vec<LinkedWith>, MeshError>,
        cx: &mut Context<'_, Self>,
    ) {
        let machines = self.machines.clone();
        let label = machines.read(cx).label(newcomer);
        let mesh = machines.read(cx).live_links(newcomer);
        let Some(links) = self
            .get_mut(newcomer)
            .and_then(|setup| setup.links.as_mut())
        else {
            return;
        };
        links.running = None;
        let with_via = live(&mesh, &links.via.daemon).and_then(online_since);
        let via = machines.read(cx).label(&links.via.machine).to_string();
        let mut toast = None;
        match answered {
            Err(MeshError::Daemon(DaemonError::Closed)) => {
                links.closed.push([daemon.clone(), daemon.clone()]);
                for peer in &mut links.peers {
                    if due.contains(&peer.id) {
                        peer.asked = Asked::Never;
                    }
                }
            }
            // The two aren't connected after all, or one was slow.
            Err(MeshError::Refused {
                refusal: VouchRefusal::Unavailable { .. } | VouchRefusal::NoAnswer,
                ..
            }) => match with_via {
                Some(since) => links.down_at = Some(since),
                // Read as down already: they are due once it is online.
                None => links.ask_again(),
            },
            Err(why) => {
                // The new machine itself lets the vouching one do less.
                let step = match &why {
                    MeshError::Refused {
                        refusal: VouchRefusal::GrantLowered,
                        ..
                    } => Step::Restricted {
                        by: label.to_string(),
                        whom: via,
                    },
                    _ => Step::Failed(why.to_string()),
                };
                for peer in &mut links.peers {
                    if due.contains(&peer.id) {
                        peer.step = step.clone();
                    }
                }
                if links.tell != Tell::Nothing {
                    let title = format!("Couldn't link {label} with the rest");
                    toast = Some(JoinToast::failed(newcomer, title, vec![why.to_string()]));
                }
            }
            Ok(each) => {
                let mut linked = Vec::new();
                let mut refused = Vec::new();
                for with in &each {
                    let Some(peer) = links.peer_mut(&with.machine.id) else {
                        continue;
                    };
                    let (step, why) = step_of(&with.outcome, &peer.name, &via);
                    if step == Step::Linked {
                        linked.push(peer.name.clone());
                    } else if step != Step::Waiting {
                        refused.push(format!("{}: {}", peer.name, why.unwrap_or_default()));
                    }
                    peer.step = step;
                }
                let later: Vec<String> = (links.peers.iter())
                    .filter(|peer| peer.step == Step::Waiting)
                    .map(|peer| format!("{} links once it's online.", peer.name))
                    .collect();
                let made = !linked.is_empty() || !refused.is_empty();
                if links.tell == Tell::First || (links.tell == Tell::Changes && made) {
                    toast = Some(JoinToast::linked(newcomer, &label, &linked, later, refused));
                    links.tell = Tell::Changes;
                }
            }
        }
        self.machines.update(cx, |machines, cx| {
            if let Some(toast) = toast {
                cx.emit(toast);
            }
            drop(machines.read_links(newcomer, daemon, cx));
        });
        self.drive_links(newcomer, cx);
        self.changed(cx);
    }
}

/// What `outcome` makes of the link with the machine called `name`, which
/// `via` vouched to, with the daemon's words where it refused.
fn step_of(outcome: &LinkAllOutcome, name: &str, via: &str) -> (Step, Option<String>) {
    let (refusal, message) = match outcome {
        LinkAllOutcome::Linked(_) => return (Step::Linked, None),
        LinkAllOutcome::Failed(why) => return (Step::Failed(why.clone()), Some(why.clone())),
        LinkAllOutcome::Refused { refusal, message } => (refusal, message),
    };
    let step = match refusal {
        VouchRefusal::AlreadyLinked => Step::Linked,
        VouchRefusal::Unavailable { .. } | VouchRefusal::NoAnswer => Step::Waiting,
        VouchRefusal::GrantLowered => Step::Restricted {
            by: name.to_owned(),
            whom: via.to_owned(),
        },
        VouchRefusal::NotAccepted => Step::NotAccepted,
        _ => Step::Failed(message.clone()),
    };
    (step, Some(message.clone()))
}

/// What to say of `error`, linking `from` with `to`: what failed
/// on which machine and what to do, then the daemon's own words, where
/// they add to that.
pub(crate) fn link_problem(
    error: &LinkError,
    from: &str,
    to: &str,
    refusal: Option<&ListenRefusal>,
) -> (String, Option<String>) {
    let side = match error.side {
        LinkSide::From => from,
        LinkSide::To | LinkSide::Either => to,
    };
    match &error.error {
        MeshError::NeedsUpdate(why) if error.side == LinkSide::Either => {
            ("Update Rho to link machines.".to_owned(), Some(why.clone()))
        }
        MeshError::NeedsUpdate(_) => (format!("Update Rho on {side} to link machines."), None),
        MeshError::LinkFailed(why) => (format!("{to} couldn't reach {from}."), Some(why.clone())),
        MeshError::CannotListen(why)
            if matches!(refusal, Some(ListenRefusal::NoOverlayAddress { .. })) =>
        {
            (
                format!("{side} needs Tailscale or NetBird."),
                Some(why.clone()),
            )
        }
        MeshError::CannotListen(why) => (
            format!("{side} can't listen for other machines."),
            Some(why.clone()),
        ),
        MeshError::AlreadyLinked => (
            format!("{side} still has this link."),
            Some("To link again, unlink on both machines first.".into()),
        ),
        MeshError::SameMachine => (format!("{from} and {to} are one machine."), None),
        why @ (MeshError::NotLinked(_) | MeshError::Refused { .. } | MeshError::Daemon(_)) => {
            (format!("Couldn't link on {side}."), Some(why.to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each way linking fails says on which machine, and what to do there.
    #[test]
    fn a_failed_link_says_where_and_why() {
        let failed =
            |side, error| link_problem(&LinkError { side, error }, "workstation", "mac", None);
        assert_eq!(
            failed(LinkSide::To, MeshError::NeedsUpdate("old".into())).0,
            "Update Rho on mac to link machines."
        );
        assert_eq!(
            failed(
                LinkSide::Either,
                MeshError::NeedsUpdate("update Rho on mac".into())
            ),
            (
                "Update Rho to link machines.".to_owned(),
                Some("update Rho on mac".to_owned())
            ),
            "the daemon names which"
        );
        assert_eq!(
            failed(LinkSide::To, MeshError::LinkFailed("timed out".into())),
            (
                "mac couldn't reach workstation.".to_owned(),
                Some("timed out".to_owned())
            )
        );
        let listen = MeshError::CannotListen("connect NetBird or Tailscale".into());
        assert_eq!(
            failed(LinkSide::From, listen),
            (
                "workstation can't listen for other machines.".to_owned(),
                Some("connect NetBird or Tailscale".to_owned())
            )
        );
    }
}
