//! The settings the fake daemon shares with other machines
//! (`rho/shared/*`), by the rules of rho's own store
//! (`app/daemon_host/shared_setup`): a change replaces only what the
//! machine still has from the change before it, or equals already; changes
//! made apart to other values are all kept and none applied; what lets agents
//! do more waits for a person; and an override, or a difference nobody has
//! answered, stays until `follow`.
//!
//! Two fake daemons linked by [`FakeDaemon::link_with`] pass changes on only
//! when a test says so ([`FakeDaemon::pass_settings_to`]), where rho's do by
//! themselves.

use std::collections::{BTreeMap, BTreeSet};

use rho_protocol::{
    methods::{
        SharedChoice, SharedClassifier, SharedCount, SharedEffect, SharedFollowParams, SharedItem,
        SharedLocal, SharedMachine, SharedMoved, SharedOnlyHereParams, SharedRecord,
        SharedSetParams, SharedSettings as SharedAnswer, SharedSetup, SharedStatus,
        SharedStopParams, SharedStopResponse, SharedUnavailable, SharedValue, SharedWriter,
    },
    DaemonId, ErrorCode, RpcError, SettingChange, SettingKey, SettingValue,
};
use tokio::sync::watch;

use super::{config::FakeConfig, FakeDaemon, State, PERMISSION_CLASSIFIER};

const PERMISSION_MODE: &str = "behavior.permission_mode";

/// The setting that says when a session compacts, which leads a group.
pub const COMPACT_THRESHOLD: &str = "compaction.compact_threshold_percent";

/// The other setting of [`COMPACT_THRESHOLD`]'s group, always under it.
pub const COMPACT_TARGET: &str = "compaction.compact_target_percent";

/// Whether the fake daemon can keep its settings the same as other
/// machines'.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SharedSettings {
    /// As a daemon from before shared settings.
    #[default]
    Missing,
    /// As rho 3.33: it names `shared_setup`, and has the settings
    /// [`COMPACT_THRESHOLD`], [`COMPACT_TARGET`], the questionnaire's
    /// timeout and where worktrees start. Needs a [`super::Script::mesh`],
    /// for the machine's id.
    Served,
}

/// What keeps the fake daemon from reading `config.toml` for
/// `rho/shared/*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileTrouble {
    /// Another program is saving it.
    BeingSaved,
    /// It doesn't load.
    Broken,
}

#[derive(Debug)]
pub(super) struct FakeShared {
    pub(super) methods: SharedSettings,
    active: Option<Active>,
    /// The linked machines that said last that they share, whether or not
    /// this one does.
    peers: BTreeMap<DaemonId, SharedWriter>,
    /// The machines to pass a stop on to.
    stops: Vec<SharedWriter>,
    /// The machines that said last that they don't share.
    not_syncing: BTreeSet<DaemonId>,
    /// How often it was started, to tell one start from the next.
    starts: usize,
    /// How many values it wrote, for their revisions.
    writes: usize,
    trouble: Option<FileTrouble>,
    /// Its file breaks as it starts.
    breaks_on_start: bool,
    signed_out: BTreeSet<String>,
    restorable: bool,
}

#[derive(Debug)]
struct Active {
    writer: SharedWriter,
    items: BTreeMap<SettingKey, Item>,
}

#[derive(Debug, Default)]
struct Item {
    records: Vec<SharedRecord>,
    applied: Option<Applied>,
    before: Option<SharedValue>,
    pending: Option<SharedStatus>,
    /// It joined with another value than the first shared one it heard of.
    unanswered: bool,
    approved: Option<Approved>,
}

/// Whose value a machine is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Whose {
    /// The shared one.
    Everyones,
    /// One of its own, beside the shared one.
    Own,
}

/// What a person agreed to: these changes over this value, and no other.
#[derive(Debug)]
struct Approved {
    records: Vec<SharedRecord>,
    local: SharedLocal,
}

#[derive(Clone, Debug)]
struct Applied {
    value: SharedValue,
    revision: String,
    pinned: bool,
}

fn conflict() -> RpcError {
    RpcError::new(
        ErrorCode::ConfigConflict,
        "Settings changed. Read them again.",
    )
}

/// A refused `follow`, which says what moved.
fn moved(what: SharedMoved) -> RpcError {
    let mut error = conflict();
    error.data = serde_json::to_value(what).ok();
    error
}

/// A refused value, which says why it can't be used.
fn unusable_here(why: &SharedStatus) -> RpcError {
    let mut error = invalid("Cannot use this value here");
    error.data = serde_json::to_value(why).ok();
    error
}

fn invalid(message: &str) -> RpcError {
    RpcError::new(ErrorCode::InvalidParams, message)
}

/// The setting that names `key`'s group.
fn leader(key: &SettingKey) -> SettingKey {
    match key.as_str() {
        COMPACT_TARGET => SettingKey::new(COMPACT_THRESHOLD),
        PERMISSION_CLASSIFIER => SettingKey::new(PERMISSION_MODE),
        _ => key.clone(),
    }
}

/// What `config` holds of each group, in key order.
fn values(config: &FakeConfig) -> BTreeMap<SettingKey, SharedValue> {
    let mut values = BTreeMap::<SettingKey, SharedValue>::new();
    for (spec, change) in config.changes() {
        if !spec.per_machine && !spec.read_only {
            values.entry(leader(&spec.key)).or_default().push(change);
        }
    }
    for value in values.values_mut() {
        value.sort_by(|a, b| a.key().cmp(b.key()));
    }
    values
}

/// Whether `seen` is every count of `records`, repeats included.
fn observed(records: &[SharedRecord], seen: &[SharedCount]) -> Result<(), RpcError> {
    let sorted = |counts: Vec<&SharedCount>| {
        let mut counts: Vec<_> = counts.iter().map(|c| (&c.writer, c.count)).collect();
        counts.sort();
        counts
            .into_iter()
            .map(|(writer, count)| (writer.clone(), count))
            .collect::<Vec<_>>()
    };
    let held = sorted(records.iter().flat_map(|r| &r.counts).collect());
    if held == sorted(seen.iter().collect()) {
        Ok(())
    } else {
        Err(conflict())
    }
}

/// How much a permission mode lets agents do, as rho ranks them.
fn rank(value: Option<&SettingValue>) -> usize {
    let modes = ["plan", "supervised", "allow_edits", "auto", "bypass"];
    match value {
        Some(SettingValue::Text(mode)) => modes.iter().position(|m| m == mode).unwrap_or(0),
        _ => 0,
    }
}

/// What `value` would let agents do beside what `config` has, as a person
/// must agree to it: a looser mode, another classifier, or what
/// [`FakeDaemon::name_an_unknown_effect`] adds.
fn effects(config: &FakeConfig, value: &SharedValue) -> Vec<SharedEffect> {
    let mode = |value: Option<&SettingValue>| match value {
        Some(SettingValue::Text(mode)) => mode.clone(),
        _ => String::new(),
    };
    let classifier = |value: Option<SettingValue>| match value {
        Some(SettingValue::Model(model)) => {
            Some(Box::new(SharedClassifier::new(model, None, None)))
        }
        _ => None,
    };
    let effect = |change: &SettingChange| {
        let key = change.key().clone();
        let (now, next) = (config.value(key.as_str()), config.effect(change));
        match key.as_str() {
            PERMISSION_MODE if rank(next.as_ref()) > rank(now.as_ref()) => {
                Some(SharedEffect::Mode {
                    key,
                    from: mode(now.as_ref()),
                    to: mode(next.as_ref()),
                })
            }
            PERMISSION_CLASSIFIER if next != now => Some(SharedEffect::Classifier {
                key,
                from: classifier(now),
                to: classifier(next),
            }),
            _ => None,
        }
    };
    let changes =
        |change: &SettingChange| config.effect(change) != config.value(change.key().as_str());
    let unknown = config.unknown_effect && value.iter().any(changes);
    value
        .iter()
        .filter_map(effect)
        .chain(unknown.then_some(SharedEffect::Unknown))
        .collect()
}

impl Item {
    fn local(&self, value: &SharedValue) -> SharedLocal {
        let revision = self.applied.as_ref().map(|a| a.revision.clone());
        SharedLocal::new(value.clone(), revision)
    }

    fn follows(&self, current: &SharedValue) -> bool {
        self.applied
            .as_ref()
            .is_some_and(|a| !a.pinned && a.value == *current)
    }

    /// The one value the changes it holds agree on, if they do.
    fn agreed(&self) -> Option<&SharedValue> {
        let (first, rest) = self.records.split_first()?;
        rest.iter()
            .all(|record| record.value == first.value)
            .then_some(&first.value)
    }

    fn view(
        &self,
        key: &SettingKey,
        current: Option<&SharedValue>,
        config: &FakeConfig,
    ) -> SharedItem {
        let status = match (self.agreed(), &self.pending) {
            (None, _) if !self.records.is_empty() => SharedStatus::Conflict,
            (_, Some(reason)) => reason.clone(),
            (None, _) if self.applied.is_none() => SharedStatus::Separate,
            (Some(shared), _) if current.is_some_and(|v| self.follows(v) && v == shared) => {
                SharedStatus::Following
            }
            _ => SharedStatus::Override,
        };
        let mut item = SharedItem::new(
            key.clone(),
            current.map(|value| self.local(value)),
            self.records.clone(),
            status,
        );
        item.unanswered = self.unanswered;
        for record in &self.records {
            if !item
                .choices
                .iter()
                .any(|choice| choice.value == record.value)
            {
                let allows = current.map(|_| effects(config, &record.value));
                item.choices
                    .push(SharedChoice::new(record.value.clone(), allows));
            }
        }
        item
    }

    /// Takes `record` beside what is held; whether that changed anything.
    fn merge(&mut self, record: SharedRecord) -> bool {
        if self.records.iter().any(|held| held.covers(&record)) {
            return false;
        }
        self.records.retain(|held| !record.covers(held));
        self.records.push(record);
        true
    }
}

impl FakeShared {
    pub(super) fn new(methods: SharedSettings) -> Self {
        Self {
            methods,
            active: None,
            peers: BTreeMap::new(),
            stops: Vec::new(),
            not_syncing: BTreeSet::new(),
            starts: 0,
            writes: 0,
            trouble: None,
            breaks_on_start: false,
            signed_out: BTreeSet::new(),
            restorable: true,
        }
    }

    fn active(&mut self, writer: &SharedWriter) -> Result<&mut Active, RpcError> {
        self.active
            .as_mut()
            .filter(|active| active.writer == *writer)
            .ok_or_else(conflict)
    }

    fn view(&self, config: &FakeConfig) -> SharedSetup {
        let values = values(config);
        let mut items: BTreeMap<SettingKey, SharedItem> = values
            .iter()
            .map(|(key, value)| {
                let item = Item::default().view(key, Some(value), config);
                (key.clone(), item)
            })
            .collect();
        for (key, item) in self.active.iter().flat_map(|active| &active.items) {
            items.insert(key.clone(), item.view(key, values.get(key), config));
        }
        let writer = self.active.as_ref().map(|active| active.writer.clone());
        let mut view = SharedSetup::new(writer, items.into_values().collect());
        view.not_syncing.extend(self.not_syncing.iter().cloned());
        let received = self.active.is_some();
        let peers = self.peers.values().cloned();
        view.machines
            .extend(peers.map(|writer| SharedMachine::new(writer, received)));
        view.can_undo = self.active.is_some() && self.restorable;
        if let Some(trouble) = self.trouble {
            let reason = match trouble {
                FileTrouble::BeingSaved => SharedUnavailable::Saving,
                FileTrouble::Broken => SharedUnavailable::Unreadable {
                    message: "check config.toml before sharing settings".to_owned(),
                },
            };
            view.settings = SharedAnswer::Unavailable { reason };
        }
        view
    }

    /// Why a value of `item` can't be used here, if it can't.
    fn unusable(&self, config: &FakeConfig, value: &SharedValue) -> Option<SharedStatus> {
        let get = |key: &str| {
            let change = value.iter().find(|change| change.key().as_str() == key)?;
            config.effect(change)
        };
        if let (Some(SettingValue::Integer(threshold)), Some(SettingValue::Integer(target))) =
            (get(COMPACT_THRESHOLD), get(COMPACT_TARGET))
        {
            if target >= threshold {
                return Some(SharedStatus::Invalid {
                    message: "these settings are not valid on this machine".to_owned(),
                });
            }
        }
        value.iter().find_map(|change| match config.effect(change) {
            Some(SettingValue::Model(rho_protocol::ModelSelection::Rho { provider, .. }))
                if self.signed_out.contains(&provider) =>
            {
                Some(SharedStatus::SignInRequired { provider })
            }
            _ => None,
        })
    }

    /// Applies the one change held of `key`, if this machine's value may be
    /// replaced and the new one used.
    fn decide(&mut self, config: &mut FakeConfig, key: &SettingKey) {
        let current = values(config).remove(key);
        let Some(item) = self.active.as_ref().and_then(|a| a.items.get(key)) else {
            return;
        };
        let mut write = None;
        let mut asks = false;
        let pending = match (item.agreed(), &current) {
            (Some(_), None) => Some(SharedStatus::UpdateRequired),
            (Some(shared), Some(local)) => {
                let approved = item.approved.as_ref().is_some_and(|approved| {
                    approved.records == item.records && approved.local == item.local(local)
                });
                let pinned = item.applied.as_ref().is_some_and(|a| a.pinned);
                let matches = shared == local && !pinned && !item.unanswered;
                if !approved && !matches && !item.follows(local) {
                    // Nobody has been asked yet, unless it was changed here.
                    asks = item.applied.is_none();
                    None
                } else if !approved && !effects(config, shared).is_empty() {
                    Some(SharedStatus::ApprovalRequired)
                } else if let Some(reason) = self.unusable(config, shared) {
                    Some(reason)
                } else {
                    write = Some(shared.clone());
                    None
                }
            }
            (None, _) => None,
        };
        if let Some(value) = write {
            self.write(config, key, value, Whose::Everyones);
        } else if let Some(item) = self.item(key) {
            item.pending = pending;
            item.unanswered |= asks;
        }
    }

    fn item(&mut self, key: &SettingKey) -> Option<&mut Item> {
        self.active.as_mut()?.items.get_mut(key)
    }

    fn write(
        &mut self,
        config: &mut FakeConfig,
        key: &SettingKey,
        value: SharedValue,
        whose: Whose,
    ) {
        let current = values(config).remove(key);
        self.writes += 1;
        let revision = format!("w{}", self.writes);
        let Some(item) = self.item(key) else {
            return;
        };
        if whose == Whose::Everyones && current.as_ref() != Some(&value) && item.before.is_none() {
            item.before.clone_from(&current);
        }
        item.applied = Some(Applied {
            value: value.clone(),
            revision,
            pinned: whose == Whose::Own,
        });
        item.pending = None;
        item.unanswered = false;
        item.approved = None;
        if current != Some(value.clone()) {
            config.write_changes(value);
        }
    }

    fn accept(&mut self, config: &mut FakeConfig, record: SharedRecord) {
        let key = record.item.clone();
        if let Some(active) = &mut self.active {
            active.items.entry(key.clone()).or_default().merge(record);
            self.decide(config, &key);
        }
    }
}

impl State {
    fn shared_methods(&self) -> Result<(), RpcError> {
        match self.shared.methods {
            SharedSettings::Served => Ok(()),
            SharedSettings::Missing => Err(RpcError::new(
                ErrorCode::MethodNotFound,
                "no shared settings",
            )),
        }
    }

    /// `config.toml` as every call but `get` needs it.
    fn shared_file(&self) -> Result<(), RpcError> {
        self.shared_methods()?;
        match self.shared.trouble {
            None => Ok(()),
            Some(FileTrouble::BeingSaved) => Err(RpcError::new(
                ErrorCode::ConfigConflict,
                "config.toml is being saved",
            )),
            Some(FileTrouble::Broken) => Err(RpcError::new(
                ErrorCode::ConfigInvalid,
                "check config.toml before sharing settings",
            )),
        }
    }

    pub(super) fn shared_get(&self) -> Result<(SharedSetup, watch::Receiver<()>), RpcError> {
        let changed = self.config.shared_changed();
        self.shared_methods()?;
        Ok((self.shared.view(&self.config), changed))
    }

    pub(super) fn shared_start(&mut self) -> Result<SharedSetup, RpcError> {
        self.shared_file()?;
        if self.shared.active.is_none() {
            let machine = self
                .mesh
                .identity()
                .expect("a machine that shares settings links machines")
                .id;
            self.shared.starts += 1;
            self.shared.active = Some(Active {
                writer: SharedWriter::new(machine, format!("start-{}", self.shared.starts)),
                items: BTreeMap::new(),
            });
            if self.shared.breaks_on_start {
                self.shared.trouble = Some(FileTrouble::Broken);
            }
            self.config.tell_shared();
        }
        Ok(self.shared.view(&self.config))
    }

    pub(super) fn shared_stop(
        &mut self,
        params: SharedStopParams,
    ) -> Result<SharedStopResponse, RpcError> {
        if params.undo {
            self.shared_file()?;
        }
        let restorable = self.shared.restorable;
        let active = self.shared.active(&params.writer)?;
        let mut stopped = SharedStopResponse::default();
        if params.undo {
            if !restorable {
                return Err(invalid("Undo is available for seven days"));
            }
            let current = values(&self.config);
            let mut restore = Vec::new();
            for (key, item) in &active.items {
                let Some(before) = &item.before else { continue };
                match current.get(key) {
                    Some(now) if now == before => {}
                    Some(now) if item.follows(now) => restore.extend(before.iter().cloned()),
                    _ => stopped.skipped.push(key.clone()),
                }
            }
            if !restore.is_empty() {
                self.config.write_changes(restore);
            }
        }
        self.shared.active = None;
        self.shared.stops.extend(params.stop_others);
        self.config.tell_shared();
        Ok(stopped)
    }

    pub(super) fn shared_set(&mut self, params: SharedSetParams) -> Result<SharedItem, RpcError> {
        self.shared_file()?;
        let record = match params {
            SharedSetParams::Edit {
                writer,
                item,
                seen,
                value,
                local,
                ..
            } => {
                let current = values(&self.config).remove(&item);
                if let Some(why @ SharedStatus::Invalid { .. }) =
                    self.shared.unusable(&self.config, &value)
                {
                    return Err(unusable_here(&why));
                }
                let active = self.shared.active(&writer)?;
                let held = &active.items.entry(item.clone()).or_default().records;
                observed(held, &seen)?;
                if local.is_some_and(|local| Some(local.value) != current) {
                    return Err(conflict());
                }
                let mut counts = BTreeMap::new();
                for count in held.iter().flat_map(|record| &record.counts) {
                    let most = counts.entry(count.writer.clone()).or_insert(count.count);
                    *most = (*most).max(count.count);
                }
                // Rho signs with more than the name it syncs under.
                let author =
                    SharedWriter::new(writer.machine, format!("{}:run", writer.generation));
                let one = std::num::NonZeroU64::MIN;
                counts
                    .entry(author.clone())
                    .and_modify(|count| *count = count.saturating_add(1))
                    .or_insert(one);
                let counts = counts
                    .into_iter()
                    .map(|(writer, count)| SharedCount::new(writer, count))
                    .collect();
                SharedRecord::new(item, value, author, counts)
            }
            SharedSetParams::Deliver { writer, record } => {
                self.shared.active(&writer)?;
                record
            }
            _ => return Err(invalid("an edit the fake daemon doesn't know")),
        };
        let key = record.item.clone();
        self.shared.accept(&mut self.config, record);
        self.config.tell_shared();
        self.shared_item(&key)
    }

    pub(super) fn shared_only_here(
        &mut self,
        params: SharedOnlyHereParams,
    ) -> Result<SharedItem, RpcError> {
        self.shared_file()?;
        let current = values(&self.config)
            .remove(&params.item)
            .ok_or_else(conflict)?;
        let active = self.shared.active(&params.writer)?;
        let item = active.items.entry(params.item.clone()).or_default();
        observed(&item.records, &params.seen)?;
        if item.local(&current) != params.local {
            return Err(conflict());
        }
        if params.value != current {
            if let Some(why) = self.shared.unusable(&self.config, &params.value) {
                return Err(unusable_here(&why));
            }
        }
        self.shared
            .write(&mut self.config, &params.item, params.value, Whose::Own);
        self.config.tell_shared();
        self.shared_item(&params.item)
    }

    pub(super) fn shared_follow(
        &mut self,
        params: SharedFollowParams,
    ) -> Result<SharedItem, RpcError> {
        self.shared_file()?;
        let current = values(&self.config)
            .remove(&params.item)
            .ok_or_else(|| moved(SharedMoved::Local))?;
        let active = self.shared.active(&params.writer)?;
        let item = active
            .items
            .get_mut(&params.item)
            .filter(|item| item.records == params.seen)
            .ok_or_else(|| moved(SharedMoved::Shared))?;
        if item.local(&current) != params.local {
            return Err(moved(SharedMoved::Local));
        }
        let shared = item.agreed().ok_or_else(|| moved(SharedMoved::Shared))?;
        let allows = effects(&self.config, shared);
        if allows != params.allows || allows.contains(&SharedEffect::Unknown) {
            return Err(moved(SharedMoved::Allows));
        }
        item.approved = Some(Approved {
            records: params.seen,
            local: params.local,
        });
        item.unanswered = false;
        self.shared.decide(&mut self.config, &params.item);
        self.config.tell_shared();
        self.shared_item(&params.item)
    }

    fn shared_item(&self, key: &SettingKey) -> Result<SharedItem, RpcError> {
        let view = self.shared.view(&self.config);
        let mut items = view.items().unwrap_or_default().iter();
        items
            .find(|item| item.item == *key)
            .cloned()
            .ok_or_else(conflict)
    }
}

/// What a machine hands one it is linked with.
struct Passed {
    writer: Option<SharedWriter>,
    records: Vec<SharedRecord>,
    stops: Vec<SharedWriter>,
}

impl FakeDaemon {
    /// Hands `other` the changes and stops this machine holds, as rho's
    /// daemons do whenever two linked ones connect: `other` takes them only
    /// from a machine it lets do all a new link may.
    pub fn pass_settings_to(&self, other: &Self) {
        let from = self.daemon_id();
        let passed = {
            let state = self.service.lock();
            let active = state.shared.active.as_ref();
            Passed {
                writer: active.map(|active| active.writer.clone()),
                records: active
                    .into_iter()
                    .flat_map(|active| active.items.values())
                    .flat_map(|item| item.records.iter().cloned())
                    .collect(),
                stops: state.shared.stops.clone(),
            }
        };
        if other.grant_to(self) != Some(crate::Grant::default()) {
            return;
        }
        let mut state = other.service.lock();
        let state = &mut *state;
        if let Some(writer) = passed.writer {
            state.shared.not_syncing.remove(&from);
            state.shared.peers.insert(from, writer);
        } else {
            state.shared.peers.remove(&from);
            state.shared.not_syncing.insert(from);
        }
        let stopped = |active: &mut Active| passed.stops.contains(&active.writer);
        state.shared.active.take_if(stopped);
        for record in passed.records {
            state.shared.accept(&mut state.config, record);
        }
        state.config.tell_shared();
    }

    /// Has the machine share its settings, as another client would.
    ///
    /// # Panics
    ///
    /// If its script serves no shared settings, or no mesh.
    pub fn share_settings(&self) {
        (self.service.lock().shared_start()).expect("it serves shared settings");
    }

    /// Forgets whether `other`, which was unlinked, shares.
    pub(super) fn forget_shared_of(&self, other: &Self) {
        let id = other.daemon_id();
        let mut state = self.service.lock();
        state.shared.peers.remove(&id);
        state.shared.not_syncing.remove(&id);
        state.config.tell_shared();
    }

    /// Keeps `rho/shared/*` from reading `config.toml`, or lets it again.
    pub fn set_file_trouble(&self, trouble: Option<FileTrouble>) {
        let mut state = self.service.lock();
        state.shared.trouble = trouble;
        state.config.tell_shared();
    }

    /// Has `config.toml` stop loading the moment the machine starts to share.
    pub fn break_file_on_start(&self) {
        self.service.lock().shared.breaks_on_start = true;
    }

    /// Has the machine signed out of `provider`, so no shared value may name
    /// a model of it.
    pub fn sign_out_of(&self, provider: &str) {
        let mut state = self.service.lock();
        state.shared.signed_out.insert(provider.to_owned());
        state.config.tell_shared();
    }

    /// Has every shared value the machine doesn't have yet also allow
    /// something rho-ui has no name for, as a newer rho may, so it waits for
    /// a person who can't be asked.
    pub fn name_an_unknown_effect(&self) {
        let mut state = self.service.lock();
        state.config.unknown_effect = true;
        state.config.tell_shared();
    }

    /// Has the seven days pass in which stopping can put settings back.
    pub fn end_restore_window(&self) {
        let mut state = self.service.lock();
        state.shared.restorable = false;
        state.config.tell_shared();
    }

    /// Whether the machine shares settings.
    pub fn shares_settings(&self) -> bool {
        self.service.lock().shared.active.is_some()
    }
}
