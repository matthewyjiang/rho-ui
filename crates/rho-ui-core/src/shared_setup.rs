//! Settings kept the same on several machines: what each machine's Rho
//! holds of them (`rho/shared/*`), put side by side.
//!
//! Every machine keeps the shared settings itself, and answers only for
//! itself. A client reads each one it reaches ([`crate::Daemon::shared_setup`],
//! a [`Reading`]) and puts them together as an [`Overview`], whose [`Row`]s
//! say what holds where. [`Comparison`] is the question a person answers
//! before machines start to sync. Reading and comparing change nothing.
//!
//! Changing the value for all machines ([`use_on`], [`sync`]) and using it
//! on one are separate: only [`Held::follow`]'s call lets a value in that
//! allows agents more, and it names exactly what the person saw.
//!
//! A machine that can't be read is [`Reach::Asleep`], [`Reach::Unreadable`]
//! or [`Reach::NeedsUpdate`], one whose `config.toml` can't is
//! [`Reading::trouble`], and what isn't known of it is
//! [`Standing::Unknown`], never "no settings" or "the same". Names and values
//! come from other machines; the texts here are safe to show as they are.

mod compare;
mod join;
mod rules;
mod settle;

use std::collections::BTreeSet;

use rho_protocol::{
    methods::{
        SharedCount, SharedFollowParams, SharedLocal, SharedOnlyHereParams, SharedRecord,
        SharedSettings, SharedSetup, SharedStatus, SharedStopParams, SharedUnavailable,
        SharedWriter,
    },
    ConfigSchemaAnswer, SettingChange, SettingKey, SettingSpec, SettingValue,
};

pub use crate::daemon::{Refusal, Stopped};
use crate::{
    sync::PERMISSION_MODE, DaemonId, Grant, LinkState, MachineId, MachineLink, PermissionMode,
};
pub use compare::{
    Answer, Change, Choice, Comparison, Difference, Later, LaterChanges, MachineChanges,
    MachineValue, NewValue,
};
pub use join::{sync, NotSynced, Unfinished, WhyNot};
pub use rho_protocol::methods::{
    SharedClassifier as Classifier, SharedEffect as Effect, SharedItem, SharedMoved as Moved,
    SharedValue,
};
pub(crate) use rules::unset_text;
use rules::{current, Specs};
pub use rules::{plain, NOT_SET};
pub use settle::{use_on, Daemons, Left, Settled, Wanted};

/// What one machine said of its settings and its links, at one time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    setup: SharedSetup,
    specs: Specs,
    daemon: Option<DaemonId>,
    links: Vec<MachineLink>,
}

impl Reading {
    pub(crate) fn new(
        setup: SharedSetup,
        schema: ConfigSchemaAnswer,
        daemon: Option<DaemonId>,
        links: Vec<MachineLink>,
    ) -> Self {
        Self {
            setup,
            specs: Specs {
                settings: schema.schema.settings,
                automatic: schema.automatic,
            },
            daemon,
            links,
        }
    }

    /// Whether the machine syncs settings.
    pub fn is_syncing(&self) -> bool {
        self.setup.writer.is_some()
    }

    /// Why its settings aren't known, though it answered. It may sync, and
    /// can be stopped.
    pub fn trouble(&self) -> Option<Trouble> {
        match &self.setup.settings {
            SharedSettings::Available { .. } => None,
            SharedSettings::Unavailable { reason } => Some(match reason {
                SharedUnavailable::Saving => Trouble::Saving,
                SharedUnavailable::Displaced { message }
                | SharedUnavailable::Unreadable { message } => Trouble::Unreadable(plain(message)),
                _ => Trouble::UpdateRequired,
            }),
            _ => Some(Trouble::UpdateRequired),
        }
    }

    /// Whether it can still put back the settings it had before it synced.
    pub fn can_restore(&self) -> bool {
        self.setup.can_undo
    }

    /// What its Rho says setting `key` is.
    pub fn spec(&self, key: &SettingKey) -> Option<&SettingSpec> {
        self.specs.spec(key)
    }

    /// The label of setting `key`, or of the group it leads.
    pub fn label(&self, key: &SettingKey) -> String {
        self.specs.label(key)
    }

    /// `value`, one of the whole group `item`, in words: the leading setting,
    /// then each other one on which it differs from `others`, as in
    /// `85%, target 50%`.
    pub fn text(&self, item: &SettingKey, value: &SharedValue, others: &[&SharedValue]) -> String {
        self.specs.text(item, value, others)
    }

    /// [`Self::text`] of `part` alone, some of the settings of `value`. What
    /// one left unset reads depends on the others.
    pub fn text_of(
        &self,
        item: &SettingKey,
        part: &SharedValue,
        value: &SharedValue,
        others: &[&SharedValue],
    ) -> String {
        self.specs.text_of(item, part, value, others)
    }

    /// The value `value`, one of a whole group, gives setting `key`; `None`
    /// for one left unset, or not in the group.
    pub fn value_of<'a>(
        &'a self,
        value: &'a SharedValue,
        key: &SettingKey,
    ) -> Option<&'a SettingValue> {
        let change = value.iter().find(|change| change.key() == key)?;
        self.specs.effect(change)
    }

    /// Whether `a` and `b`, two values of one group, do the same here, as
    /// [`Overview::rows`] tells them apart.
    pub fn same(&self, a: &SharedValue, b: &SharedValue) -> bool {
        self.specs.same(a, b)
    }

    /// Whether `value`, one of a whole group, has this machine in Bypass, in
    /// which nothing asks a person first. A value may leave the mode at its
    /// default, which is Bypass in Rho.
    pub fn is_bypass(&self, value: &SharedValue) -> bool {
        let mode = self.value_of(value, &SettingKey::new(PERMISSION_MODE));
        matches!(mode, Some(SettingValue::Text(mode))
            if PermissionMode::from_slug(mode) == Some(PermissionMode::Bypass))
    }

    /// Whether going from `before`, if that is known, to `after` puts this
    /// machine in Bypass, so that a person must read what that allows first.
    pub fn turns_on_bypass(&self, before: Option<&SharedValue>, after: &SharedValue) -> bool {
        self.is_bypass(after) && !before.is_some_and(|before| self.is_bypass(before))
    }

    /// Whether this machine is in Bypass now.
    fn is_in_bypass(&self) -> bool {
        let mode = self.item(&SettingKey::new(PERMISSION_MODE));
        let local = mode.and_then(|item| item.local.as_ref());
        local.is_some_and(|local| self.is_bypass(&local.value))
    }

    /// Takes in a setting as a call that changed it answered, until the
    /// machine is read again.
    pub fn take(&mut self, item: SharedItem) {
        let SharedSettings::Available { items } = &mut self.setup.settings else {
            return;
        };
        match items.iter_mut().find(|held| held.item == item.item) {
            Some(held) => *held = item,
            None => items.push(item),
        }
    }

    /// Takes in the machine's links as they were read since: Rho doesn't say
    /// that shared settings changed when a link does.
    pub fn set_links(&mut self, links: Vec<MachineLink>) {
        self.links = links;
    }

    fn items(&self) -> &[SharedItem] {
        self.setup.items().unwrap_or_default()
    }

    fn item(&self, key: &SettingKey) -> Option<&SharedItem> {
        self.items().iter().find(|item| item.item == *key)
    }

    /// How this machine's link with `other` keeps the two from passing
    /// changes on; `None` for a link that doesn't.
    fn obstacle(&self, other: &Self) -> Option<Obstacle> {
        let full = Grant::default();
        let ours = |from: &Self, to: &Self| {
            let to = to.daemon.clone()?;
            let mut links = from.links.iter();
            links
                .find(|link| {
                    link.machine == to && !matches!(link.state, LinkState::Unlinked { .. })
                })
                .cloned()
        };
        let (here, there) = (ours(self, other), ours(other, self));
        let links: Vec<MachineLink> = here.into_iter().chain(there).collect();
        let limits = |link: &MachineLink| {
            link.may_here != full || link.may_there.as_ref().is_some_and(|may| *may != full)
        };
        if links.is_empty() {
            Some(Obstacle::NotLinked)
        } else {
            links.iter().any(limits).then_some(Obstacle::Restricted)
        }
    }
}

/// Why a machine that answered didn't say what its settings are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Another program is saving its `config.toml`: read it again soon.
    Saving,
    /// Its `config.toml` doesn't load, and why.
    Unreadable(String),
    /// It says something this client doesn't know.
    UpdateRequired,
}

/// What is known of one of the person's machines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reach {
    /// It hasn't answered yet.
    Loading,
    /// It answered.
    Read(Reading),
    /// It isn't connected, whatever the reason; its last answer in this
    /// run, if it gave one.
    Asleep(Option<Reading>),
    /// Its Rho is too old for this Rho UI to connect to.
    NeedsUpdate,
    /// Rho there couldn't be asked, and why.
    Unreadable(String),
}

impl Reach {
    /// What it said, now or before it fell asleep.
    pub fn reading(&self) -> Option<&Reading> {
        match self {
            Self::Read(reading) | Self::Asleep(Some(reading)) => Some(reading),
            Self::Loading | Self::Asleep(None) | Self::NeedsUpdate | Self::Unreadable(_) => None,
        }
    }
}

/// One of the person's machines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Machine {
    /// Which it is, as the client knows it.
    pub id: MachineId,
    /// What the person calls it.
    pub name: String,
    /// Which Rho runs on it, if the client remembers: so others can speak of
    /// it before it was ever read.
    pub daemon: Option<DaemonId>,
    /// What is known of its settings.
    pub reach: Reach,
}

impl Machine {
    /// Whether this machine answers and is in Bypass now.
    pub fn is_in_bypass(&self) -> bool {
        matches!(&self.reach, Reach::Read(reading) if reading.is_in_bypass())
    }

    /// Its Rho, as [`Side::from`] names it, once that is known.
    pub fn daemon(&self) -> Option<&DaemonId> {
        let read = self.reach.reading().and_then(|read| read.daemon.as_ref());
        read.or(self.daemon.as_ref())
    }
}

/// A machine that syncs settings, as itself or another machine said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Syncing {
    /// Its name; its Rho's id when no machine that answered knows it.
    pub name: String,
    /// Which of the person's machines it is, if it is one of them.
    pub machine: Option<MachineId>,
    /// Its Rho.
    pub daemon: DaemonId,
    /// Whether it answers now.
    pub awake: bool,
    writers: Vec<SharedWriter>,
}

/// What keeps a machine from passing settings on to those listed before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Obstacle {
    /// Its link with one of them lets either side do less than a new link
    /// does.
    Restricted,
    /// It has no link with one of them.
    NotLinked,
}

/// Several machines' settings, side by side.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overview {
    machines: Vec<Machine>,
}

impl Overview {
    /// `machines` in the order to show them.
    pub fn new(machines: Vec<Machine>) -> Self {
        Self { machines }
    }

    /// The machines, in the order given.
    pub fn machines(&self) -> &[Machine] {
        &self.machines
    }

    /// Only the machines `keep` holds for.
    #[must_use]
    pub fn only(&self, keep: impl Fn(&Machine) -> bool) -> Self {
        Self::new(
            self.machines
                .iter()
                .filter(|machine| keep(machine))
                .cloned()
                .collect(),
        )
    }

    /// What keeps `machine` from passing settings on to the machines listed
    /// before it that have no obstacle, and getting theirs. Rho takes a
    /// change only if it has an unrestricted link with every machine the
    /// change came through.
    pub fn obstacle(&self, machine: &MachineId) -> Option<Obstacle> {
        let mut open: Vec<&Reading> = Vec::new();
        for listed in &self.machines {
            let Some(reading) = listed.reach.reading() else {
                continue;
            };
            let with = |before: &&Reading| before.obstacle(reading);
            let found: Vec<Obstacle> = open.iter().filter_map(with).collect();
            let restricted = found.contains(&Obstacle::Restricted);
            let obstacle = if restricted {
                Some(Obstacle::Restricted)
            } else {
                found.first().copied()
            };
            if listed.id == *machine {
                return obstacle;
            }
            if obstacle.is_none() {
                open.push(reading);
            }
        }
        None
    }

    /// The machines that sync, those given here first. One that is asleep
    /// counts, and so does one only another machine knows.
    pub fn syncing(&self) -> Vec<Syncing> {
        let mut syncing: Vec<Syncing> = Vec::new();
        let mut spoken_for = BTreeSet::new();
        for machine in &self.machines {
            let Some(reading) = machine.reach.reading() else {
                continue;
            };
            let awake = matches!(machine.reach, Reach::Read(_));
            if awake {
                // Its own word counts, over what others last heard.
                spoken_for.extend(reading.daemon.clone());
            }
            // It stopped through another machine since it was read.
            let stopped = !awake && reading.daemon.as_ref().is_some_and(|id| self.stopped(id));
            if let Some(writer) = reading.setup.writer.as_ref().filter(|_| !stopped) {
                spoken_for.insert(writer.machine.clone());
                syncing.push(Syncing {
                    name: machine.name.clone(),
                    machine: Some(machine.id.clone()),
                    daemon: writer.machine.clone(),
                    awake,
                    writers: vec![writer.clone()],
                });
            }
        }
        let told = self
            .machines
            .iter()
            .filter(|machine| matches!(machine.reach, Reach::Read(_)))
            .filter_map(|machine| machine.reach.reading())
            .flat_map(|reading| &reading.setup.machines)
            .map(|known| &known.writer);
        for writer in told {
            let known = syncing
                .iter_mut()
                .find(|known| known.daemon == writer.machine);
            match known {
                // One that slept may have started anew since it was read.
                Some(known) if !known.awake && !known.writers.contains(writer) => {
                    known.writers.push(writer.clone());
                }
                Some(_) => {}
                None if spoken_for.contains(&writer.machine) => {}
                None => syncing.push(Syncing {
                    name: self.name_of(&writer.machine),
                    machine: self
                        .machines
                        .iter()
                        .find(|machine| machine.daemon() == Some(&writer.machine))
                        .map(|machine| machine.id.clone()),
                    daemon: writer.machine.clone(),
                    awake: false,
                    writers: vec![writer.clone()],
                }),
            }
        }
        syncing
    }

    /// Only the machines that sync: what one that stopped last had isn't
    /// shared any more.
    fn only_syncing(&self) -> Self {
        let syncing = self.syncing();
        self.only(|machine| {
            let mut ids = syncing.iter().map(|syncing| syncing.machine.as_ref());
            ids.any(|id| id == Some(&machine.id))
        })
    }

    /// All but the machines known not to sync: by their own word, or for one
    /// that doesn't answer, by another's.
    #[must_use]
    pub fn without_stopped(&self) -> Self {
        self.only(|machine| match &machine.reach {
            Reach::Read(reading) => reading.is_syncing(),
            _ => !machine.daemon().is_some_and(|id| self.stopped(id)),
        })
    }

    /// Whether `daemon` told a machine that answers now that it doesn't sync.
    fn stopped(&self, daemon: &DaemonId) -> bool {
        self.machines.iter().any(|machine| {
            matches!(&machine.reach, Reach::Read(reading)
                if reading.setup.not_syncing.contains(daemon))
        })
    }

    /// What to ask of each machine that syncs and answers, so that all stop.
    /// Each also passes it on to the others, as one may have fallen asleep
    /// unnoticed. Links stay as they are, and so do the settings, but on the
    /// machines of `restore`: they get back what they had before they synced,
    /// except for what changed since. The stop isn't passed on to those, as
    /// one that heard of it first would stop without its restore.
    pub fn stops(&self, restore: &[MachineId]) -> Vec<(MachineId, SharedStopParams)> {
        let syncing = self.syncing();
        let restores = |id: &MachineId| restore.contains(id);
        // By its Rho, as one machine may be listed twice.
        let left_out: BTreeSet<&DaemonId> = syncing
            .iter()
            .filter(|syncing| syncing.machine.as_ref().is_some_and(restores))
            .map(|syncing| &syncing.daemon)
            .collect();
        let passed_on: Vec<&SharedWriter> = syncing
            .iter()
            .filter(|syncing| !left_out.contains(&syncing.daemon))
            .flat_map(|syncing| &syncing.writers)
            .collect();
        self.machines
            .iter()
            .filter_map(|machine| {
                let Reach::Read(reading) = &machine.reach else {
                    return None;
                };
                let own = reading.setup.writer.as_ref()?;
                let mut params = SharedStopParams::new(own.clone());
                params.undo = restores(&machine.id) && reading.can_restore();
                let others = passed_on
                    .iter()
                    .filter(|other| other.machine != own.machine);
                params.stop_others = others.map(|other| (*other).clone()).collect();
                Some((machine.id.clone(), params))
            })
            .collect()
    }

    /// The machines that answer and can still get back the settings they had
    /// before they synced, for [`Self::stops`].
    pub fn restorable(&self) -> Vec<MachineId> {
        let can_restore = |machine: &&Machine| matches!(&machine.reach, Reach::Read(reading) if reading.can_restore());
        let machines = self.machines.iter().filter(can_restore);
        machines.map(|machine| machine.id.clone()).collect()
    }

    /// Whether restoring may turn Bypass on: it does on a machine that had it
    /// before, and Rho doesn't say which did. One in Bypass now doesn't count.
    pub fn may_restore_bypass(&self) -> bool {
        self.machines.iter().any(|machine| {
            matches!(&machine.reach, Reach::Read(reading)
                if reading.can_restore() && !reading.is_in_bypass())
        })
    }

    /// Every machine that syncs once those of `ticked` do, too: with those
    /// that sync already, also asleep. `None` is one only another machine
    /// knows.
    pub fn syncing_with(&self, ticked: &[MachineId]) -> Vec<Option<&Machine>> {
        let listed = |id: &MachineId| self.machines.iter().find(|machine| machine.id == *id);
        let already = self.syncing().into_iter().map(|syncing| syncing.machine);
        let already = already.filter(|id| !id.as_ref().is_some_and(|id| ticked.contains(id)));
        let ticked = ticked.iter().cloned().map(Some);
        ticked
            .chain(already)
            .map(|id| id.as_ref().and_then(listed))
            .collect()
    }

    /// What a machine is called whose Rho is `daemon`: by the person, else by
    /// a machine linked with it.
    pub fn name_of(&self, daemon: &DaemonId) -> String {
        self.machines
            .iter()
            .find(|machine| machine.daemon() == Some(daemon))
            .map(|machine| machine.name.clone())
            .or_else(|| {
                self.machines
                    .iter()
                    .filter_map(|machine| machine.reach.reading())
                    .flat_map(|reading| &reading.links)
                    .find(|link| link.machine == *daemon)
                    .map(|link| plain(&link.name))
            })
            .unwrap_or_else(|| daemon.to_string())
    }

    /// Every setting that can sync, one row for a group that changes
    /// together, in Rho's order.
    pub fn rows(&self) -> Vec<Row> {
        let mut keys: Vec<(usize, &SettingKey)> = Vec::new();
        for reading in self.machines.iter().filter_map(|m| m.reach.reading()) {
            for item in reading.items() {
                if !keys.iter().any(|(_, key)| **key == item.item) {
                    keys.push((reading.specs.place(&item.item), &item.item));
                }
            }
        }
        keys.sort_by_key(|(place, _)| *place);
        keys.into_iter().map(|(_, key)| self.row(key)).collect()
    }

    /// What each machine has of setting or group `key`.
    pub fn row(&self, key: &SettingKey) -> Row {
        let items = || {
            self.machines
                .iter()
                .filter_map(|machine| machine.reach.reading()?.item(key))
        };
        let members = items().find_map(|item| item.local.as_ref()).map_or_else(
            || vec![key.clone()],
            |local| local.value.iter().map(|c| c.key().clone()).collect(),
        );
        let changes = current(items().flat_map(|item| &item.records));
        // The words of a machine that knows the setting.
        let specs = self
            .machines
            .iter()
            .filter_map(|machine| machine.reach.reading())
            .map(|reading| &reading.specs)
            .find(|specs| specs.spec(key).is_some());
        let mut sides: Vec<Side> = Vec::new();
        for change in &changes {
            let same = |side: &&mut Side| {
                side.value == change.value
                    || specs.is_some_and(|specs| specs.same(&side.value, &change.value))
            };
            let from = &change.writer.machine;
            match sides.iter_mut().find(same) {
                Some(side) if side.from.contains(from) => {}
                Some(side) => side.from.push(from.clone()),
                None => sides.push(Side {
                    value: change.value.clone(),
                    from: vec![from.clone()],
                }),
            }
        }
        let machines = self
            .machines
            .iter()
            .map(|machine| Held::new(machine, key, &changes, &sides))
            .collect();
        let shared = match sides.len() {
            0 => Shared::Separate,
            1 => Shared::Value(sides.remove(0)),
            _ => Shared::Conflict(sides),
        };
        Row {
            item: key.clone(),
            members,
            shared,
            machines,
        }
    }
}

/// One setting, or one group of settings that changes together, on every
/// machine of an [`Overview`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The setting's key, or the one that leads its group.
    pub item: SettingKey,
    /// Every setting of the group, that one included.
    pub members: Vec<SettingKey>,
    /// What the machines share of it.
    pub shared: Shared,
    /// What each machine has, in the overview's order.
    pub machines: Vec<Held>,
}

/// What machines share of one setting or group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shared {
    /// Nothing: each keeps its own.
    Separate,
    /// One value.
    Value(Side),
    /// Values chosen apart, of which a person must pick one.
    Conflict(Vec<Side>),
}

/// A shared value, and the machines it was chosen on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Side {
    /// The value of the whole group.
    pub value: SharedValue,
    /// The machines, for [`Overview::name_of`].
    pub from: Vec<DaemonId>,
}

/// What one machine has of a [`Row`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    /// Which machine.
    pub machine: MachineId,
    /// How it stands.
    pub standing: Standing,
    writer: Option<SharedWriter>,
    item: Option<SharedItem>,
}

/// How one setting or group stands on one machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    /// It has the shared value.
    Synced,
    /// Nothing is shared, so it has its own, which nobody chose to keep.
    Separate,
    /// It has a value of its own beside the shared one, which someone chose,
    /// also before there is a shared one.
    Override,
    /// It joined with another value than the shared one, and nobody has said
    /// yet which it should have: a question to settle, not an override.
    Unanswered,
    /// Values were chosen apart; it keeps what it has.
    Conflict,
    /// The shared value isn't in use there yet.
    Pending(Pending),
    /// It keeps what it has until a person allows the shared value there.
    ApprovalRequired,
    /// The machine wasn't read, or doesn't sync.
    Unknown,
}

/// What using a value on a machine would let agents do there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Allows {
    /// Exactly these, which may be none.
    Effects(Vec<Effect>),
    /// Rho there can't say: not the same as nothing.
    Unknown,
    /// Something this client can't show, so no person can agree to it here.
    UpdateRequired,
}

/// Why a shared value isn't in use on a machine yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pending {
    /// It didn't have the value when it was last read.
    NotThere,
    /// Its Rho is too old for the setting.
    UpdateRequired,
    /// It isn't signed in to the value's provider.
    SignInRequired {
        /// The provider, as Rho names it.
        provider: String,
    },
    /// Rho there says why.
    Refused(String),
}

impl Held {
    fn new(machine: &Machine, key: &SettingKey, changes: &[&SharedRecord], sides: &[Side]) -> Self {
        let reading = machine.reach.reading();
        let writer = reading.and_then(|reading| reading.setup.writer.clone());
        let item = reading.and_then(|reading| reading.item(key));
        let standing = match (&writer, item, reading) {
            (Some(_), Some(item), Some(reading)) => standing(item, &reading.specs, changes, sides),
            _ => Standing::Unknown,
        };
        Self {
            machine: machine.id.clone(),
            standing,
            writer,
            item: item.cloned(),
        }
    }

    /// What the machine has now, as it was read, whether it syncs or not.
    /// `None` when that isn't known, or its Rho doesn't know the setting.
    pub fn local(&self) -> Option<&SharedValue> {
        Some(&self.item.as_ref()?.local.as_ref()?.value)
    }

    /// Whether the machine takes `value` by itself once it is shared, and has
    /// something else now. One that never used a shared value is asked first.
    fn follows_shared(&self, specs: &Specs, value: &SharedValue) -> bool {
        let local = self.item.as_ref().and_then(|item| item.local.as_ref());
        !matches!(self.standing, Standing::Override | Standing::Unanswered)
            && local
                .is_some_and(|local| local.revision.is_some() && !specs.same(&local.value, value))
    }

    /// The call that makes `change` on this machine only, for
    /// [`crate::Daemon::override_setting`], as long as it still has what was
    /// read. `None` for a machine that doesn't sync, or a setting it hasn't.
    pub fn only_here(&self, change: &SettingChange) -> Option<SharedOnlyHereParams> {
        let mut value = self.local()?.clone();
        let member = value.iter_mut().find(|m| m.key() == change.key())?;
        *member = change.clone();
        self.pin(value)
    }

    /// The call that keeps what this machine has as its own.
    pub fn keep(&self) -> Option<SharedOnlyHereParams> {
        self.pin(self.local()?.clone())
    }

    /// What `value`, one of the row's shared ones, would let agents do on
    /// this machine.
    pub fn allows(&self, value: &SharedValue) -> Allows {
        self.item
            .as_ref()
            .map_or(Allows::Unknown, |item| allows(item, value))
    }

    /// The call that has this machine use the shared value, for
    /// [`crate::Daemon::follow_shared`]. `agreed` is what the person saw the
    /// value allow there, and nothing else. `None` for a machine that
    /// doesn't sync or know the setting, or with nothing shared.
    pub fn follow(&self, agreed: Vec<Effect>) -> Option<SharedFollowParams> {
        let item = self.item.as_ref().filter(|item| !item.records.is_empty())?;
        Some(SharedFollowParams::new(
            self.writer.clone()?,
            item.item.clone(),
            item.records.clone(),
            item.local.clone()?,
            agreed,
        ))
    }

    fn pin(&self, value: SharedValue) -> Option<SharedOnlyHereParams> {
        let item = self.item.as_ref()?;
        let local: SharedLocal = item.local.clone()?;
        Some(SharedOnlyHereParams::new(
            self.writer.clone()?,
            item.item.clone(),
            seen(item),
            local,
            value,
        ))
    }
}

/// How `item` stands on a machine whose settings are `specs`, beside the
/// `changes` that hold on all of them.
fn standing(
    item: &SharedItem,
    specs: &Specs,
    changes: &[&SharedRecord],
    sides: &[Side],
) -> Standing {
    // Rho counts one value chosen twice as a conflict.
    let agreed = match sides {
        [] => {
            return match &item.status {
                SharedStatus::Separate => Standing::Separate,
                // Kept there before any machine shared one, or not known not
                // to be.
                status => pending(status).map_or(Standing::Override, Standing::Pending),
            };
        }
        [side] => Some(side),
        _ => None,
    };
    let has_shared = agreed.is_some_and(|side| {
        item.local
            .as_ref()
            .is_some_and(|local| specs.same(&local.value, &side.value))
    });
    let has_every_change = changes
        .iter()
        .all(|change| item.records.iter().any(|held| held.covers(change)));
    match &item.status {
        _ if item.unanswered && !has_shared => Standing::Unanswered,
        SharedStatus::Override if !item.unanswered => Standing::Override,
        // What it says is of an older change.
        _ if !has_every_change => Standing::Pending(Pending::NotThere),
        _ if agreed.is_none() => Standing::Conflict,
        // It may keep the value it has as its own, also one that is the same.
        SharedStatus::Invalid { message } => Standing::Pending(Pending::Refused(plain(message))),
        _ if has_shared => Standing::Synced,
        SharedStatus::ApprovalRequired => Standing::ApprovalRequired,
        // One value written two ways, which this machine doesn't have; or a
        // state it can't be in with a change in hand.
        status => pending(status).map_or(Standing::Override, Standing::Pending),
    }
}

/// Why a machine that says `status` can't use a value yet, if that is what
/// it says.
pub(crate) fn pending(status: &SharedStatus) -> Option<Pending> {
    match status {
        SharedStatus::SignInRequired { provider } => Some(Pending::SignInRequired {
            provider: plain(provider),
        }),
        SharedStatus::Invalid { message } => Some(Pending::Refused(plain(message))),
        SharedStatus::UpdateRequired | SharedStatus::Unknown => Some(Pending::UpdateRequired),
        _ => None,
    }
}

/// What `value` would let agents do on the machine that says `item`.
fn allows(item: &SharedItem, value: &SharedValue) -> Allows {
    let choice = item.choices.iter().find(|choice| choice.value == *value);
    // Those a person can be told of; any other, also one that rho-protocol
    // names since, needs a newer Rho UI.
    let is_known = |effect: &Effect| {
        matches!(
            effect,
            Effect::Mode { .. } | Effect::Classifier { .. } | Effect::Endpoint { .. }
        )
    };
    match choice.and_then(|choice| choice.allows.as_ref()) {
        None => Allows::Unknown,
        Some(effects) if effects.iter().all(is_known) => Allows::Effects(effects.clone()),
        Some(_) => Allows::UpdateRequired,
    }
}

/// Every count of `item`'s changes, repeats included, as Rho compares them.
fn seen(item: &SharedItem) -> Vec<SharedCount> {
    item.records
        .iter()
        .flat_map(|record| record.counts.iter().cloned())
        .collect()
}

#[cfg(test)]
#[path = "shared_setup/shared_setup_tests.rs"]
mod tests;
