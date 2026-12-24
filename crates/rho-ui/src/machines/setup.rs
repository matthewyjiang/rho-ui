//! Setting up a machine just added, one [`Setup`] each: copying settings to
//! it ([`SettingsSync::to_new_machine`]), linking it with the others
//! ([`super::link_all`]), and the sign-ins left to make there. It lives
//! with the app, not Settings, so it goes on once the page is left, and
//! what isn't finished stays across runs ([`Key::MachineSetups`]).

use std::collections::{BTreeSet, HashSet};

use gpui_kit::{App, AppContext as _, Context, Entity, Global, Subscription, Task};
use rho_ui_core::sync::{Diff, GroupKind, LeftSecrets, RowKey};
use rho_ui_core::{AuthStatus, Daemon, DaemonId, SyncId};
use serde::{Deserialize, Serialize};

use super::link_all::Links;
use super::{KnownDaemons, MachineId, Machines};
use crate::auths::{Auths, Read};
use crate::rho_settings::RhoSettings;
use crate::settings_sync::{Compare, Ran, Rest, SettingsSync};
use crate::store::{Key, StateDb};

/// Setting up one machine.
#[derive(Serialize, Deserialize)]
pub(crate) struct Setup {
    #[serde(with = "machine_id")]
    pub(crate) machine: MachineId,
    /// Its daemon, once its hello named it: at another one, the setup is
    /// another machine's and ends.
    pub(super) daemon: Option<DaemonId>,
    /// The machine its settings are copied from.
    #[serde(with = "machine_id")]
    pub(crate) from: MachineId,
    pub(crate) phase: Phase,
    pub(crate) copy: Copied,
    /// The links asked for; `None` before, or with none asked.
    pub(crate) links: Option<Links>,
    /// What the source is signed in to and couldn't copy, until it is
    /// signed in to here.
    pub(crate) sign_ins: Vec<SignIn>,
    pub(crate) picks: Picks,
    /// The sync the copy ran as, which the rest of it joins.
    copied_as: Option<SyncId>,
    /// The stored secrets that didn't come with the MCP servers copied, as
    /// this run saw.
    #[serde(skip)]
    pub(crate) left: Vec<LeftSecrets>,
    /// What the machine can sign in to, being read again after a copy.
    #[serde(skip)]
    reading: Option<Task<()>>,
    #[serde(skip)]
    copying: Option<Copying>,
}

/// Where a setup is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Phase {
    /// The person picks what it does.
    Choosing,
    /// They did.
    Started,
}

/// Whether the settings came.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Copied {
    /// Not asked for.
    Off,
    /// Asked for, and not all there yet.
    Unfinished,
    Done,
}

/// Something to sign in to on the new machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SignIn {
    /// The auth profile.
    pub(crate) auth: String,
    /// Its name for people.
    pub(crate) label: String,
}

/// What the Set up step has switched on.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(crate) struct Picks {
    pub(crate) link: bool,
    pub(crate) copy: bool,
}

impl Default for Picks {
    fn default() -> Self {
        Self {
            link: true,
            copy: true,
        }
    }
}

/// The copy itself, this run.
struct Copying {
    sync: Entity<SettingsSync>,
    /// The comparison and its checked rows as the person started it.
    asked: Option<(Diff, BTreeSet<RowKey>)>,
    /// The rest is copied once the machines are compared again.
    retrying: bool,
    _subscription: Subscription,
}

/// A [`MachineId`] as its text.
pub(super) mod machine_id {
    use serde::{Deserialize as _, Deserializer, Serializer};

    use super::MachineId;

    pub(crate) fn serialize<S: Serializer>(id: &MachineId, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(id.as_str())
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<MachineId, D::Error> {
        String::deserialize(from).map(|id| MachineId::from(id.as_str()))
    }
}

/// What `diff` lists that the new machine must sign in to itself.
pub(crate) fn sign_ins(diff: &Diff) -> Vec<SignIn> {
    diff.rows()
        .filter(|row| row.key.kind == GroupKind::SignIns && !row.is_copyable())
        .map(|row| SignIn {
            auth: row.key.id.clone(),
            label: row.label.clone(),
        })
        .collect()
}

impl Setup {
    /// One whose copy is done or not asked for.
    pub(super) fn new(machine: MachineId, daemon: Option<DaemonId>, from: MachineId) -> Self {
        Self {
            machine,
            daemon,
            from,
            phase: Phase::Started,
            copy: Copied::Off,
            links: None,
            sign_ins: Vec::new(),
            picks: Picks::default(),
            copied_as: None,
            left: Vec::new(),
            reading: None,
            copying: None,
        }
    }

    /// The copy, once this run compared the two machines.
    pub(crate) fn sync(&self) -> Option<&Entity<SettingsSync>> {
        self.copying.as_ref().map(|copying| &copying.sync)
    }

    /// Whether some of the copy landed.
    pub(crate) fn has_copied(&self) -> bool {
        self.copied_as.is_some()
    }

    /// Whether the copy can go on where it stopped: what was asked is
    /// known, as it isn't after Rho UI restarted.
    pub(crate) fn can_retry_copy(&self) -> bool {
        (self.copying.as_ref()).is_some_and(|copying| copying.asked.is_some())
    }

    /// Whether nothing is left to do, or to wait for.
    fn is_finished(&self) -> bool {
        self.phase == Phase::Started
            && self.copy != Copied::Unfinished
            && self.sign_ins.is_empty()
            && self.links.as_ref().is_none_or(Links::is_settled)
    }
}

/// Every [`Setup`], the finished ones of this run too, whose Done step may
/// still show.
pub(crate) struct Setups {
    pub(super) machines: Entity<Machines>,
    pub(super) rho_settings: Entity<RhoSettings>,
    auths: Entity<Auths>,
    pub(super) list: Vec<Setup>,
    /// What was said of how machines listen, this run.
    pub(super) listening_told: HashSet<String>,
    /// What the database holds.
    saved: String,
    db: StateDb,
    _subscriptions: [Subscription; 3],
}

/// The app's one, made with it.
struct Shared(Entity<Setups>);

impl Global for Shared {}

impl Setups {
    /// Goes on with the setups `db` keeps, for as long as the app runs.
    pub(crate) fn start_with_app(
        machines: &Entity<Machines>,
        rho_settings: &Entity<RhoSettings>,
        auths: &Entity<Auths>,
        db: &StateDb,
        cx: &mut App,
    ) {
        let saved = db.get(Key::MachineSetups).unwrap_or_default();
        let setups = cx.new(|cx| Self {
            machines: machines.clone(),
            rho_settings: rho_settings.clone(),
            auths: auths.clone(),
            list: serde_json::from_str(&saved).unwrap_or_default(),
            listening_told: HashSet::new(),
            saved,
            db: db.clone(),
            _subscriptions: [
                cx.observe(machines, |this: &mut Self, _, cx| this.go_on(cx)),
                cx.observe(rho_settings, |this, _, cx| this.go_on(cx)),
                cx.observe(auths, |this, _, cx| this.drop_signed_in(cx)),
            ],
        });
        cx.set_global(Shared(setups));
    }

    /// The app's setups.
    pub(crate) fn shared(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<Shared>().map(|shared| shared.0.clone())
    }

    /// `machine`'s setup.
    pub(crate) fn get(&self, machine: &MachineId) -> Option<&Setup> {
        self.list.iter().find(|setup| setup.machine == *machine)
    }

    pub(super) fn get_mut(&mut self, machine: &MachineId) -> Option<&mut Setup> {
        self.list.iter_mut().find(|setup| setup.machine == *machine)
    }

    /// `machine`'s setup, while something is left of it.
    pub(crate) fn unfinished(&self, machine: &MachineId) -> Option<&Setup> {
        self.get(machine).filter(|setup| !setup.is_finished())
    }

    /// `machine`'s daemon, while it is connected and `expected`, if known.
    pub(super) fn reached(
        &self,
        machine: &MachineId,
        expected: Option<&DaemonId>,
        cx: &App,
    ) -> Option<Daemon> {
        let daemon = self.rho_settings.read(cx).daemon(machine)?;
        let is = daemon.info().identity().map(|identity| &identity.id);
        (expected.is_none() || is == expected).then_some(daemon)
    }

    /// The other connected machines, this one first.
    pub(super) fn others(&self, newcomer: &MachineId, cx: &App) -> Vec<(MachineId, Daemon)> {
        let rho_settings = self.rho_settings.read(cx);
        (self.machines.read(cx).iter())
            .filter(|machine| machine.id != *newcomer)
            .filter_map(|machine| Some((machine.id.clone(), rho_settings.daemon(&machine.id)?)))
            .collect()
    }

    /// Begins setting `machine`, just added, up; `false` with no other
    /// machine connected to copy from or link with.
    pub(crate) fn begin(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) -> bool {
        let Some((from, _)) = self.others(machine, cx).into_iter().next() else {
            return false;
        };
        let mut setup = Setup::new(machine.clone(), None, from);
        setup.phase = Phase::Choosing;
        self.list.retain(|setup| setup.machine != *machine);
        self.list.push(setup);
        self.compare(machine, cx);
        self.go_on(cx);
        true
    }

    /// Compares `machine` with the one its settings come from, afresh.
    fn compare(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(setup) = self.get(machine) else {
            return;
        };
        let (from, joins) = (setup.from.clone(), setup.copied_as.clone());
        let sync = SettingsSync::to_new_machine(
            &self.machines,
            &self.rho_settings,
            from,
            machine.clone(),
            joins,
            cx,
        );
        sync.update(cx, SettingsSync::catch_up);
        let copied = machine.clone();
        let subscription = cx.observe(&sync, move |this, _, cx| this.copied(&copied, cx));
        if let Some(setup) = self.get_mut(machine) {
            setup.copying = Some(Copying {
                sync,
                asked: None,
                retrying: false,
                _subscription: subscription,
            });
        }
    }

    /// Switches a part of `machine`'s setup on or off.
    pub(crate) fn pick(
        &mut self,
        machine: &MachineId,
        pick: impl FnOnce(&mut Picks),
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(setup) = self.get_mut(machine) {
            pick(&mut setup.picks);
            self.changed(cx);
        }
    }

    /// Shows the Set up step of `machine` again, to pick what to copy.
    pub(crate) fn choose_again(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(setup) = self.get_mut(machine) else {
            return;
        };
        // To pick what is left; else what was switched off stays so.
        if setup.phase == Phase::Started {
            setup.picks.copy = true;
        }
        setup.phase = Phase::Choosing;
        self.compare(machine, cx);
        self.changed(cx);
    }

    /// Does what `machine`'s Set up step has on.
    pub(crate) fn start(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let offered = self.offered_links(machine, cx);
        let Some(setup) = self.get_mut(machine) else {
            return;
        };
        setup.phase = Phase::Started;
        if setup.links.is_none() && setup.picks.link {
            setup.links = offered;
        }
        setup.copy = Copied::Off;
        if let (true, Some(copying)) = (setup.picks.copy, &mut setup.copying) {
            let sync = copying.sync.clone();
            copying.asked = match sync.read(cx).compare() {
                Compare::Ready { diff, checked } => Some((diff.clone(), checked.clone())),
                Compare::Idle | Compare::Reading | Compare::Failed(_) => None,
            };
            if let Some((diff, checked)) = &copying.asked {
                setup.sign_ins = sign_ins(diff);
                if !checked.is_empty() {
                    setup.copy = Copied::Unfinished;
                    sync.update(cx, SettingsSync::sync);
                }
            } else {
                setup.copy = Copied::Unfinished;
            }
        }
        if setup.copy == Copied::Off {
            self.read_sign_ins(machine, cx);
        }
        self.drop_signed_in(cx);
        self.go_on(cx);
        self.changed(cx);
    }

    /// Copies what is left, or shows the Set up step again where the
    /// person should see what changed first; whether it did.
    pub(crate) fn retry_copy(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) -> bool {
        let Some(copying) = self.get(machine).and_then(|setup| setup.copying.as_ref()) else {
            return false;
        };
        let (sync, asked) = (copying.sync.clone(), copying.asked.clone());
        let Some(asked) = asked else {
            return false;
        };
        match sync.update(cx, |sync, cx| sync.copy_rest(&asked, cx)) {
            Rest::Going => false,
            Rest::Reading => {
                let setup = self.get_mut(machine);
                if let Some(copying) = setup.and_then(|setup| setup.copying.as_mut()) {
                    copying.retrying = true;
                }
                false
            }
            Rest::Nothing => {
                self.copy_done(machine, cx);
                false
            }
            Rest::Changed => {
                self.choose_again(machine, cx);
                true
            }
        }
    }

    /// All of `machine`'s copy landed.
    fn copy_done(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        if let Some(setup) = self.get_mut(machine) {
            setup.copy = Copied::Done;
        }
        self.read_sign_ins(machine, cx);
        self.changed(cx);
    }

    /// Reads what `machine` can sign in to again, as what was copied may
    /// have brought providers, then drops the sign-ins it needn't make.
    fn read_sign_ins(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let auths = self.auths.clone();
        let Some(setup) = self.get_mut(machine) else {
            return;
        };
        let id = machine.clone();
        setup.reading = Some(cx.spawn(async move |this, cx| {
            // A change of its credential store meanwhile has it read again;
            // a new connection reads them itself.
            loop {
                let read = auths.update(cx, |auths, cx| auths.read_again(&id, cx));
                if read.await || auths.read_with(cx, |auths, _| auths.profiles(&id).is_none()) {
                    break;
                }
            }
            let _ = this.update(cx, |this, cx| {
                if let Some(setup) = this.get_mut(&id) {
                    setup.reading = None;
                }
                this.drop_signed_in(cx);
            });
        }));
    }

    /// Takes in what `machine`'s copy came to, once all of it landed.
    fn copied(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(setup) = self.get_mut(machine) else {
            return;
        };
        if let (Phase::Started, Copied::Unfinished, Some(copying)) =
            (setup.phase, setup.copy, &mut setup.copying)
        {
            let sync = copying.sync.read(cx);
            let read = !matches!(sync.compare(), Compare::Idle | Compare::Reading);
            if read && std::mem::take(&mut copying.retrying) {
                // Read, or not: then the line says why, with Retry.
                if matches!(sync.compare(), Compare::Ready { .. }) {
                    self.retry_copy(machine, cx);
                }
                return self.changed(cx);
            }
            setup.copied_as = sync.joins().cloned();
            if let Some(Ran::Written { left, .. }) = sync.outcome().map(|outcome| &outcome.ran) {
                for left in left {
                    setup.left.retain(|known| known.server != left.server);
                    setup.left.push(left.clone());
                }
            }
            let whole = sync.outcome().is_some_and(|outcome| {
                matches!(&outcome.ran, Ran::Written { failed, stale: false, .. }
                    if failed.is_empty())
            });
            if whole && sync.busy().is_none() {
                return self.copy_done(machine, cx);
            }
        }
        self.changed(cx);
    }

    /// Goes on with each setup as machines connect and their links are
    /// read, and drops one whose machine is another now.
    fn go_on(&mut self, cx: &mut Context<'_, Self>) {
        let rho_settings = self.rho_settings.read(cx);
        self.list.retain_mut(|setup| {
            let Some(daemon) = rho_settings.daemon(&setup.machine) else {
                return true;
            };
            let is = daemon.info().identity().map(|identity| &identity.id);
            if setup.daemon.is_none() {
                setup.daemon = is.cloned();
            }
            setup.daemon.as_ref() == is
        });
        let copies: Vec<_> = (self.list.iter())
            .filter_map(|setup| setup.sync().cloned())
            .collect();
        for sync in copies {
            sync.update(cx, SettingsSync::catch_up);
        }
        let machines: Vec<_> = (self.list.iter())
            .map(|setup| setup.machine.clone())
            .collect();
        for machine in &machines {
            self.drive_links(machine, cx);
        }
        self.changed(cx);
    }

    /// Drops the sign-ins made since, and those to a provider the machine
    /// doesn't have, once no copy may still bring it.
    fn drop_signed_in(&mut self, cx: &mut Context<'_, Self>) {
        let auths = self.auths.read(cx);
        for setup in &mut self.list {
            let machine = &setup.machine;
            let lists_all = setup.copy != Copied::Unfinished
                && setup.reading.is_none()
                && matches!(auths.profiles(machine), Some(Read::Ready(_)));
            setup.sign_ins.retain(|sign_in| {
                auths
                    .profile(machine, &sign_in.auth)
                    .map_or(!lists_all, |profile| profile.status != AuthStatus::SignedIn)
            });
        }
        self.changed(cx);
    }

    /// Drops what `machine`, gone from Rho UI, was part of: its own setup,
    /// and the copies from it and links through or with it still to come.
    /// Before [`KnownDaemons`] forgets it.
    pub(crate) fn forget(machine: &MachineId, cx: &mut App) {
        let Some(this) = Self::shared(cx) else {
            return;
        };
        let daemon = KnownDaemons::of(machine, cx);
        this.update(cx, |this, cx| {
            this.list.retain(|setup| setup.machine != *machine);
            let mut stopped = Vec::new();
            for setup in &mut this.list {
                if setup.from == *machine && setup.copy == Copied::Unfinished {
                    setup.copy = Copied::Off;
                    stopped.push(setup.machine.clone());
                }
                setup.links =
                    (setup.links.take()).and_then(|links| links.without(machine, daemon.as_ref()));
            }
            for machine in &stopped {
                this.read_sign_ins(machine, cx);
            }
            this.changed(cx);
        });
    }

    /// Keeps what isn't finished, and shows the change.
    pub(super) fn changed(&mut self, cx: &mut Context<'_, Self>) {
        let unfinished: Vec<&Setup> = (self.list.iter())
            .filter(|setup| !setup.is_finished())
            .collect();
        let text = if unfinished.is_empty() {
            String::new()
        } else {
            serde_json::to_string(&unfinished).unwrap_or_default()
        };
        if text != self.saved {
            self.db.set(Key::MachineSetups, &text);
            self.saved = text;
        }
        cx.notify();
    }
}
