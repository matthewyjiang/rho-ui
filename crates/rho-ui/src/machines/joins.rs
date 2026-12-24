//! Adding linked machines selected in Settings or requested while pairing.
//! rho-ui-core's [`Join`] says which machines to
//! try as the machine's links are read ([`Machines::read_links`], every
//! `LINKS_POLL`), and `add_through` adds each, one after another, whose
//! token is then kept as any bridge machine's, in the keychain and the
//! settings.
//!
//! A machine asleep, or on a Rho that takes no vouch, waits, across runs:
//! [`JoinStore`] keeps those under [`Key::PendingJoins`].
//!
//! Each round that adds a machine says so in a toast ([`JoinToast`]),
//! naming only the machines it added, then those it still waits on.

use std::collections::{BTreeMap, HashMap};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{notification::NotificationType, v_flex, WindowExt as _};
use gpui_kit::{
    div, App, Context, EventEmitter, Global, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{
    BridgeRefusal, Daemon, DaemonId, DaemonIdentity, Join, JoinStep, LocalNetwork, MachineLink,
    NotAdded,
};

use super::{KnownDaemons, MachineId, Machines};
use crate::failure;
use crate::store::{Key, StateDb};

/// The machines each join waits on, kept across runs under
/// [`Key::PendingJoins`], a line per machine waited on: the machine added
/// through, a tab, the waited one's daemon id, a tab, then its name. A
/// global, loaded at start.
#[derive(Debug)]
pub(crate) struct JoinStore {
    saved: BTreeMap<MachineId, Vec<DaemonIdentity>>,
    db: StateDb,
}

impl Global for JoinStore {}

impl JoinStore {
    /// Loads what `db` keeps.
    pub(crate) fn load(db: &StateDb) -> Self {
        let mut saved: BTreeMap<MachineId, Vec<DaemonIdentity>> = BTreeMap::new();
        for line in db.get(Key::PendingJoins).unwrap_or_default().lines() {
            let mut parts = line.splitn(3, '\t');
            let (Some(via), Some(id), Some(name)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let Ok(id) = DaemonId::new(id) else {
                continue;
            };
            saved
                .entry(MachineId::remote(via))
                .or_default()
                .push(DaemonIdentity::new(id, name));
        }
        Self {
            saved,
            db: db.clone(),
        }
    }

    /// Forgets the join through `via`, a machine removed.
    pub(crate) fn forget(via: &MachineId, cx: &mut App) {
        Self::save(via, Vec::new(), cx);
    }

    /// A source that hasn't connected since startup has no running join yet.
    fn retire(machine: &DaemonId, cx: &mut App) {
        let Some(store) = cx.try_global::<Self>() else {
            return;
        };
        let sources: Vec<_> = store
            .saved
            .iter()
            .filter(|(_, waiting)| waiting.iter().any(|peer| peer.id == *machine))
            .map(|(via, _)| via.clone())
            .collect();
        for via in sources {
            let mut waiting = Self::saved(&via, cx);
            waiting.retain(|peer| peer.id != *machine);
            Self::save(&via, waiting, cx);
        }
    }

    /// The machines a join through `via` waited on as rho-ui last ran.
    fn saved(via: &MachineId, cx: &App) -> Vec<DaemonIdentity> {
        cx.try_global::<Self>()
            .and_then(|this| this.saved.get(via).cloned())
            .unwrap_or_default()
    }

    /// Keeps `waiting` as the machines the join through `via` waits on.
    /// Their names hold no tab or line break: the join cleans them.
    fn save(via: &MachineId, waiting: Vec<DaemonIdentity>, cx: &mut App) {
        let Some(this) = cx.try_global::<Self>() else {
            return;
        };
        let unchanged = this
            .saved
            .get(via)
            .map_or(waiting.is_empty(), |saved| *saved == waiting);
        if unchanged {
            return;
        }
        let mut saved = this.saved.clone();
        if waiting.is_empty() {
            saved.remove(via);
        } else {
            saved.insert(via.clone(), waiting);
        }
        let text: Vec<String> = saved
            .iter()
            .flat_map(|(via, machines)| {
                machines
                    .iter()
                    .map(move |machine| format!("{via}\t{}\t{}", machine.id, machine.name))
            })
            .collect();
        this.db.set(Key::PendingJoins, &text.join("\n"));
        cx.global_mut::<Self>().saved = saved;
    }
}

/// A toast saying what a round of joining did: the machines a pairing's
/// join added through a machine, or a machine's link-all linked it with
/// ([`super::link_all`]), then a line for each still to come or refused;
/// or that a machine listens for others now.
/// [`Machines`] emits it for [`crate::app::RhoApp`], which shows it.
#[derive(Clone, Debug)]
pub(crate) struct JoinToast {
    /// Its element's id, for tests to find it by.
    id: SharedString,
    title: String,
    lines: Vec<String>,
    tone: NotificationType,
}

impl EventEmitter<JoinToast> for Machines {}

/// `names` in a title: "mac", "mac and vps", or "3 machines".
fn names_or_count(names: &[String]) -> String {
    match names {
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        many => format!("{} machines", many.len()),
    }
}

impl JoinToast {
    /// What `join` through `via`, called `label`, added of `added` this
    /// round, with what it waits on; `None` when it added none.
    #[cfg_attr(
        target_family = "wasm",
        expect(dead_code, reason = "a browser pairs with no bridge, so joins none")
    )]
    fn added(via: &MachineId, label: &str, join: &Join, added: &[String]) -> Option<Self> {
        if added.is_empty() {
            return None;
        }
        let waiting = |why: NotAdded, line: &str| -> Vec<String> {
            join.rows()
                .iter()
                .filter(|row| row.step == JoinStep::NotAdded(why.clone()))
                .map(|row| format!("{} {line}", row.machine.name))
                .collect()
        };
        let mut lines = waiting(NotAdded::Asleep, "adds when it connects.");
        lines.extend(waiting(
            NotAdded::NeedsUpdate,
            "adds once it runs Rho 3.19.",
        ));
        Some(Self {
            id: format!("join-added-{via}").into(),
            title: format!("Added {} through {label}", names_or_count(added)),
            lines,
            tone: NotificationType::Success,
        })
    }

    /// What a round of `newcomer`'s link-all, `label` here, did: the
    /// machines it `linked` with, then a line for each machine it waits on
    /// (`later`) and each that `refused`; a warning where one refused.
    pub(super) fn linked(
        newcomer: &MachineId,
        label: &str,
        linked: &[String],
        later: Vec<String>,
        refused: Vec<String>,
    ) -> Self {
        let title = match (linked, later.is_empty()) {
            ([], true) => format!("Couldn't link {label} with the rest"),
            ([], false) => format!("Linking {label} with the rest"),
            (linked, _) => format!("Linked {label} with {}", names_or_count(linked)),
        };
        let tone = if refused.is_empty() {
            NotificationType::Success
        } else {
            NotificationType::Warning
        };
        Self {
            id: format!("link-all-{newcomer}").into(),
            title,
            lines: later.into_iter().chain(refused).collect(),
            tone,
        }
    }

    /// `newcomer`'s link-all failed as a whole, as `title` and `lines` say.
    pub(super) fn failed(newcomer: &MachineId, title: String, lines: Vec<String>) -> Self {
        Self {
            id: format!("link-all-{newcomer}").into(),
            title,
            lines,
            tone: NotificationType::Warning,
        }
    }

    /// Linking had Rho on `machines` listen for others, or say something of
    /// how it does ([`super::listen_notes`]): it stays until closed.
    pub(crate) fn listening(machines: &str, notes: Vec<String>) -> Self {
        Self {
            id: format!("listening-{machines}").into(),
            title: "Machine connections".to_owned(),
            lines: notes,
            tone: NotificationType::Info,
        }
    }

    /// Shows it in `window`'s toasts.
    pub(crate) fn tell(&self, window: &mut Window, cx: &mut App) {
        // Kit's toast says nothing to assistive tech itself: its lines
        // carry its whole.
        let said: SharedString = std::iter::once(self.title.clone())
            .chain(self.lines.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ")
            .into();
        let (id, lines) = (self.id.clone(), self.lines.clone());
        let title = self.title.clone();
        let notification = failure::closed_by_tap(self.tone, title, None, move |_, _| {
            let lines = v_flex()
                .id(id.clone())
                .test_support()
                .aria_label(said.clone())
                .text_sm()
                .children(lines.iter().map(|line| div().child(line.clone())));
            Some(lines.into_any_element())
        })
        // One that says what went wrong stays, as other failures do
        // ([`crate::failure`]), and so does one that says a machine
        // accepts connections now.
        .autohide(matches!(self.tone, NotificationType::Success));
        window.push_notification(notification, cx);
    }
}

/// Adding the machines one machine is linked with, through it.
#[derive(Debug)]
pub(crate) enum ViaJoin {
    /// Waiting for the machine's links to be read.
    Starting,
    /// Its Rho vouches for no device: update it there.
    NeedsUpdate,
    /// Under way.
    Running(Join, HashMap<DaemonId, JoinIssue>),
}

#[derive(Debug)]
#[cfg_attr(
    target_family = "wasm",
    expect(dead_code, reason = "a browser starts no join")
)]
pub(crate) enum JoinIssue {
    Network(BridgeRefusal),
    HostOff,
    PeerOff,
}

impl ViaJoin {
    fn running(join: Join) -> Self {
        Self::Running(join, HashMap::new())
    }

    pub(crate) fn issue(&self, id: &DaemonId) -> Option<&JoinIssue> {
        match self {
            Self::Running(_, refusals) => refusals.get(id),
            _ => None,
        }
    }
}

impl Machines {
    /// A successful addition ends any outstanding requests through other machines.
    pub(crate) fn retire_joins(&mut self, machine: &DaemonId, cx: &mut App) {
        #[cfg(not(target_family = "wasm"))]
        self.unkept.remove(machine);
        JoinStore::retire(machine, cx);
        for entry in self.joins.values_mut() {
            if let ViaJoin::Running(join, refusals) = entry {
                join.retire(machine);
                refusals.remove(machine);
            }
        }
    }

    /// A link doesn't report a restarted listener. Offer Add again when
    /// the person reopens Add machine, not a background loop minting codes.
    pub(crate) fn refresh_join_choices(&mut self, cx: &mut Context<'_, Self>) {
        for entry in self.joins.values_mut() {
            if let ViaJoin::Running(join, issues) = entry {
                issues.retain(|machine, issue| {
                    if matches!(issue, JoinIssue::PeerOff) {
                        join.retire(machine);
                        return false;
                    }
                    true
                });
            }
        }
        cx.notify();
    }

    /// A socket host which didn't recognise the client may have just updated.
    pub(super) fn resume_socket_join(&mut self, via: &MachineId) {
        #[cfg(not(target_family = "wasm"))]
        if matches!(
            self.get(via).map(|machine| &machine.target),
            Some(rho_ui_core::DaemonTarget::Bridge(_))
        ) {
            return;
        }
        if let Some(ViaJoin::Running(join, _)) = self.joins.get_mut(via) {
            let retry: Vec<_> = join
                .rows()
                .iter()
                .filter(|row| row.step == JoinStep::NotAdded(NotAdded::PairDirectly))
                .map(|row| row.machine.id.clone())
                .collect();
            for machine in retry {
                join.try_again(&machine);
            }
        }
    }

    /// Adds the machines `via` is linked with, through it, once its links
    /// are read, as the person asked as they paired with it.
    pub(crate) fn start_join(&mut self, via: &MachineId, cx: &mut Context<'_, Self>) {
        self.joins.insert(via.clone(), ViaJoin::Starting);
        cx.notify();
    }

    pub(crate) fn listener_result(
        &mut self,
        via: &MachineId,
        daemon: &Daemon,
        failure: Option<&str>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(ViaJoin::Running(join, issues)) = self.joins.get_mut(via) else {
            return;
        };
        for (peer, issue) in issues.iter() {
            if matches!(issue, JoinIssue::HostOff) {
                if let Some(why) = failure {
                    join.finish(peer, Err(NotAdded::Failed(why.to_owned())));
                } else {
                    join.try_again(peer);
                }
            }
        }
        if failure.is_some() {
            issues.retain(|_, issue| !matches!(issue, JoinIssue::HostOff));
        }
        self.drive_join(via, daemon, cx);
    }

    /// The join through `via`, if one is under way or was this run.
    pub(crate) fn join_through(&self, via: &MachineId) -> Option<&ViaJoin> {
        self.joins.get(via)
    }

    /// Only the machines named in the confirmation, even if more have linked since.
    pub(crate) fn add_linked(
        &mut self,
        via: &MachineId,
        selected: Vec<DaemonIdentity>,
        daemon: &Daemon,
        cx: &mut Context<'_, Self>,
    ) {
        let entry = self
            .joins
            .entry(via.clone())
            .or_insert_with(|| ViaJoin::running(Join::resume(JoinStore::saved(via, cx))));
        if matches!(entry, ViaJoin::NeedsUpdate) {
            *entry = ViaJoin::running(Join::default());
        }
        if let ViaJoin::Running(join, _) = entry {
            join.include(selected);
        }
        self.drive_join(via, daemon, cx);
    }

    /// A person asks to try `machine` again in the join through `via`,
    /// whose daemon is `daemon`.
    pub(crate) fn retry_join(
        &mut self,
        via: &MachineId,
        machine: &DaemonId,
        trust: Option<LocalNetwork>,
        daemon: &Daemon,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(ViaJoin::Running(join, _)) = self.joins.get_mut(via) {
            join.try_again(machine);
            self.drive_join_trusting(
                via,
                daemon,
                trust.map(|network| (machine.clone(), network)),
                cx,
            );
        }
    }

    /// Goes on with the join through `via` as its links were just read
    /// through `daemon`: tries each machine due, and saves what waits. A
    /// machine rho-ui reaches already, by any machine, is left as it is.
    pub(super) fn drive_join(
        &mut self,
        via: &MachineId,
        daemon: &Daemon,
        cx: &mut Context<'_, Self>,
    ) {
        self.drive_join_trusting(via, daemon, None, cx);
    }

    fn drive_join_trusting(
        &mut self,
        via: &MachineId,
        daemon: &Daemon,
        trust: Option<(DaemonId, LocalNetwork)>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(links) = self.mesh.get(via).map(|mesh| mesh.links.clone()) else {
            return;
        };
        if !self.joins.contains_key(via) {
            // One rho-ui last ran with, taken up again.
            let saved = JoinStore::saved(via, cx);
            if saved.is_empty() {
                return;
            }
            self.joins
                .insert(via.clone(), ViaJoin::running(Join::resume(saved)));
        }
        let known: Vec<DaemonId> = KnownDaemons::all(cx)
            .into_iter()
            .map(|(_, daemon)| daemon)
            .collect();
        // Two linked machines can both list the same peer before its first hello.
        let mut busy = Vec::new();
        for (other, entry) in &self.joins {
            if let ViaJoin::Running(join, _) = entry {
                if other != via {
                    busy.extend(
                        join.rows()
                            .iter()
                            .filter(|row| row.step == JoinStep::Adding)
                            .map(|row| row.machine.id.clone()),
                    );
                }
            }
        }
        let Some(entry) = self.joins.get_mut(via) else {
            return;
        };
        if matches!(entry, ViaJoin::Starting) {
            let join = Join::new(&links, &known);
            if !join.rows().is_empty() && !daemon.info().joins_once() {
                *entry = ViaJoin::NeedsUpdate;
                cx.notify();
                return;
            }
            *entry = ViaJoin::running(join);
        }
        let ViaJoin::Running(join, _) = entry else {
            return;
        };
        let due = join.due_except(&links, &known, &busy);
        let waiting = join.waiting();
        // A machine linked with none rho-ui lacks has nothing to add.
        if join.rows().is_empty() {
            self.joins.remove(via);
        }
        JoinStore::save(via, waiting, cx);
        add(via, daemon, due, trust, cx);
        cx.notify();
    }
}

/// Before rho#2708 an unpaired socket client cannot get a code even
/// by turning on the host's listener.
#[cfg(not(target_family = "wasm"))]
fn needs_socket_update(version: &str) -> bool {
    const SOCKET_INTRODUCTIONS: semver::Version = semver::Version::new(3, 32, 0);
    semver::Version::parse(version).is_ok_and(|v| v < SOCKET_INTRODUCTIONS)
}

#[cfg(not(target_family = "wasm"))]
async fn join_failure(
    error: rho_ui_core::AddFailure,
    daemon: &Daemon,
    socket_version: Option<&str>,
    name: &str,
) -> (NotAdded, Option<JoinIssue>) {
    use rho_ui_core::AddFailure;
    let why = match error {
        AddFailure::TooOld(_) => NotAdded::Failed("Rho update required".to_owned()),
        AddFailure::Registered(address) => {
            NotAdded::Failed(format!("Another machine already uses {address}"))
        }
        AddFailure::NoBridge(_) if socket_version.is_some_and(needs_socket_update) => {
            NotAdded::PairDirectly
        }
        AddFailure::NoBridge(_) => {
            let issue = match daemon.devices().await {
                Err(rho_ui_core::DeviceError::NoBridge(_)) => Some(JoinIssue::HostOff),
                Ok(_) => Some(JoinIssue::PeerOff),
                Err(_) => None,
            };
            return (NotAdded::Failed(format!("Can't reach {name}")), issue);
        }
        AddFailure::Refused(address, refusal) => {
            let why = NotAdded::Unreachable {
                address: *address,
                why: refusal.to_string(),
            };
            return (why, Some(JoinIssue::Network(refusal)));
        }
        AddFailure::Other(NotAdded::Failed(_)) => {
            NotAdded::Failed(format!("Couldn't add {name} through this link"))
        }
        AddFailure::Other(other) => other,
    };
    (why, None)
}

#[cfg(not(target_family = "wasm"))]
fn registered_addresses(cx: &App) -> Vec<rho_ui_core::BridgeAddress> {
    use super::Reach;

    cx.global::<crate::settings::Settings>()
        .machines
        .iter()
        .filter_map(|machine| match &machine.reach {
            Reach::Bridge { address, .. } => Some(address.clone()),
            Reach::Ssh { .. } => None,
        })
        .collect()
}

/// Adds each machine of `due` through `via`'s `daemon`, one after
/// another, keeps its token, and says how it went in the join through
/// `via`.
#[cfg(not(target_family = "wasm"))]
fn add(
    via: &MachineId,
    daemon: &Daemon,
    due: Vec<MachineLink>,
    trust: Option<(DaemonId, LocalNetwork)>,
    cx: &mut Context<'_, Machines>,
) {
    use rho_ui_core::add_through_checked;

    use super::{ClientId, Reach, RemoteMachine};
    use crate::settings::Settings;

    if due.is_empty() {
        return;
    }
    let client = ClientId::get(cx);
    let (trusted, socket_version) = match cx.global::<Settings>().machine(via.as_str()) {
        Some(RemoteMachine {
            reach: Reach::Bridge { trusted, .. },
            ..
        }) => (trusted.clone(), None),
        _ => (Vec::new(), Some(daemon.info().version().to_owned())),
    };
    let (via, daemon) = (via.clone(), daemon.clone());
    cx.spawn(async move |this, cx| {
        let name = super::hostname();
        let mut added_now = Vec::new();
        for link in due {
            let mut networks = trusted.clone();
            if let Some((_, network)) = trust.as_ref().filter(|(id, _)| *id == link.machine) {
                networks.push(network.clone());
            }
            let Ok(unkept) = this.update(cx, |this, _| this.unkept.remove(&link.machine)) else {
                return;
            };
            let added = if let Some((added, original)) = unkept {
                networks = original;
                Ok(added)
            } else if daemon.info().joins_once() {
                let registered = cx.update(|cx| registered_addresses(cx));
                add_through_checked(&daemon, &link, &client, &name, &networks, &registered).await
            } else {
                Err(NotAdded::PairDirectly.into())
            };
            let mut issue = None;
            let outcome = match added {
                Ok(added) => {
                    let kept = cx
                        .update(|cx| keep(added.clone(), networks.clone(), cx))
                        .await;
                    if kept.is_err() {
                        let _ = this.update(cx, |this, _| {
                            this.unkept.insert(link.machine.clone(), (added, networks))
                        });
                    }
                    kept
                }
                Err(error) => {
                    let (why, detail) =
                        join_failure(error, &daemon, socket_version.as_deref(), &link.name).await;
                    issue = detail;
                    Err(why)
                }
            };
            let went = this.update(cx, |this, cx| {
                let success = outcome.is_ok();
                if let Some(ViaJoin::Running(join, refusals)) = this.joins.get_mut(&via) {
                    if let Some(refusal) = issue {
                        refusals.insert(link.machine.clone(), refusal);
                    } else {
                        refusals.remove(&link.machine);
                    }
                    join.finish(&link.machine, outcome);
                    let row = join
                        .rows()
                        .iter()
                        .find(|row| row.machine.id == link.machine);
                    if let Some(row) = row.filter(|row| row.step == JoinStep::Added) {
                        added_now.push(row.machine.name.clone());
                    }
                    let waiting = join.waiting();
                    JoinStore::save(&via, waiting, cx);
                    cx.notify();
                }
                if success {
                    this.retire_joins(&link.machine, cx);
                }
            });
            if went.is_err() {
                return;
            }
        }
        let _ = this.update(cx, |this, cx| {
            let Some(ViaJoin::Running(join, _)) = this.joins.get(&via) else {
                return;
            };
            let label = this.label(&via);
            if let Some(toast) = JoinToast::added(&via, &label, join, &added_now) {
                cx.emit(toast);
            }
        });
    })
    .detach();
}

/// A browser pairs with no bridge, so starts no join.
#[cfg(target_family = "wasm")]
fn add(
    _: &MachineId,
    _: &Daemon,
    _: Vec<MachineLink>,
    _: Option<(DaemonId, LocalNetwork)>,
    _: &mut Context<'_, Machines>,
) {
}

/// Keeps `added`'s token in the keychain, then the machine in the settings,
/// reached at its bridge with `ws://` crossing the `trusted` networks.
#[cfg(not(target_family = "wasm"))]
fn keep(
    added: rho_ui_core::Added,
    trusted: Vec<rho_ui_core::LocalNetwork>,
    cx: &mut App,
) -> gpui_kit::Task<Result<(), rho_ui_core::NotAdded>> {
    use rho_ui_core::NotAdded;

    use super::RemoteMachine;
    use crate::settings::Settings;

    let rho_ui_core::Added {
        machine,
        address,
        token,
    } = added;
    let settings = cx.global::<Settings>();
    if settings.bridge_machine_at(&address).is_some() {
        return gpui_kit::Task::ready(Err(NotAdded::Failed(format!(
            "Another machine already uses {address}"
        ))));
    }
    // Two joins can be writing keys before either appears in settings.
    // Names can coincide, but the daemon ids confirmed by the user cannot.
    let id = settings.new_machine_id(machine.id.as_str());
    let verified = super::Verified {
        machine: RemoteMachine {
            label: machine.name,
            ..RemoteMachine::bridge(id, address, trusted)
        },
        token: Some(token),
        daemon: Some(machine.id),
    };
    let saved = verified.save(None, cx);
    cx.spawn(async move |_| {
        use super::AddError;
        use rho_ui_core::KeychainError;
        saved.await.map(|_| ()).map_err(|error| {
            let why = match error {
                AddError::Duplicate => "That machine is on the list.",
                AddError::Keychain(KeychainError::Missing) => {
                    "No keychain. Install gnome-keyring or KWallet."
                }
                AddError::Keychain(KeychainError::Locked) => "Unlock the keychain and retry.",
                AddError::Keychain(KeychainError::Failed(_)) => {
                    "The keychain couldn't save the key."
                }
            };
            NotAdded::Failed(why.to_owned())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_older_socket_host_needs_an_update_when_no_bridge_is_set_up() {
        assert!(needs_socket_update("3.31.0"));
        assert!(!needs_socket_update("3.32.0"));
    }

    fn identity(n: u8, name: &str) -> DaemonIdentity {
        let id =
            DaemonId::new(format!("00000000-0000-4000-8000-0000000000{n:02x}")).expect("a UUID");
        DaemonIdentity::new(id, name)
    }

    /// What a join waits on outlives the run, each join's apart, and a
    /// machine removed takes its join with it.
    #[test]
    fn the_machines_a_join_waits_on_are_kept_across_runs() {
        let cx = gpui_kit::TestAppContext::single();
        let db = StateDb::in_memory();
        let (nas, vps) = (MachineId::local(), MachineId::remote("vps"));
        cx.update(|cx| {
            cx.set_global(JoinStore::load(&db));
            JoinStore::save(&nas, vec![identity(1, "lab gpu"), identity(2, "mac")], cx);
            JoinStore::save(&vps, vec![identity(3, "mini"), identity(2, "mac")], cx);
        });
        cx.update(|cx| {
            cx.set_global(JoinStore::load(&db));
            assert_eq!(
                JoinStore::saved(&nas, cx),
                [identity(1, "lab gpu"), identity(2, "mac")]
            );
            Machines::default().retire_joins(&identity(2, "mac").id, cx);
            assert_eq!(JoinStore::saved(&nas, cx), [identity(1, "lab gpu")]);
            JoinStore::forget(&nas, cx);
        });
        cx.update(|cx| {
            cx.set_global(JoinStore::load(&db));
            assert_eq!(JoinStore::saved(&nas, cx), []);
            assert_eq!(JoinStore::saved(&vps, cx), [identity(3, "mini")]);
        });
    }
}
