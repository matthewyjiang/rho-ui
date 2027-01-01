//! rho's own settings on each machine, its `config.toml`, as that machine's
//! daemon describes them, with the models a model setting may take: read
//! once its connection is up, then kept current by the daemon's changes, so
//! Settings shows them at once and follows a change made in rho's terminal
//! UI or by hand, and a sign-in that reaches more models. [`crate::settings_view`]
//! draws them; changes made there are written back through here, one write
//! at a time per machine. A change that doesn't save leaves a [`Problem`]
//! for its setting, which outlasts the connection.

mod hook_trust;

use std::collections::HashSet;

use futures::channel::oneshot;
use gpui_kit::{Context, EventEmitter, SharedString, Task};
use rho_ui_core::{
    agent_settings::{SettingChange, SettingKey, SettingValue},
    AgentSettings, AgentSettingsChanged, Daemon, DaemonError, CONVERSATION_MODEL,
};

pub(crate) use self::hook_trust::HookSwitch;
use crate::machines::MachineId;

/// The setting that names the model rho's Auto permission mode asks, unset
/// until someone chooses one.
pub(crate) const PERMISSION_CLASSIFIER: &str = "internal_agents.permission-classifier";

/// Whether the machine's rho has a model it leaves unchosen until someone
/// picks one: the conversation's, or the permission classifier's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Model {
    /// Its daemon's settings haven't been read, or don't say.
    Unread,
    Unchosen,
    Chosen,
}

/// Where a new lead can run on a machine's rho, which may load the user's
/// own lead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LeadsRunOn {
    /// The daemon runs agents on Claude Code, and hasn't said whether the
    /// lead is one.
    Unread,
    /// rho's own loop alone.
    Rho,
    /// Claude Code too.
    ClaudeCode,
}

/// Whether `settings` name a model under `key`: unread where their file
/// doesn't load or they don't list `key`.
fn model(settings: &AgentSettings, key: &str) -> Model {
    let key = SettingKey::new(key);
    if settings.spec(&key).is_none() || !settings.errors().is_empty() {
        return Model::Unread;
    }
    match settings.value(&key) {
        Some(_) => Model::Chosen,
        None => Model::Unchosen,
    }
}

/// What is known of one machine's rho settings.
pub(crate) enum Loaded {
    /// Being read.
    Reading,
    Ready(Box<AgentSettings>),
    /// Couldn't be read, in the daemon's words.
    Failed(SharedString),
}

/// One connected machine's settings, and the writes on their way to it.
struct MachineSettings {
    id: MachineId,
    daemon: Daemon,
    loaded: Loaded,
    /// Changes made while a write was in flight, sent together once it
    /// returns.
    queued: Vec<Write>,
    /// The changes the write in flight makes; empty while none is.
    in_flight: Vec<Write>,
    /// Whether they show changes that didn't save, until they are read
    /// again: their revision is old too, so writes wait.
    stale: bool,
    /// Who waits for the read shown as [`Loaded::Reading`] to end, landed
    /// or not.
    readers: Vec<oneshot::Sender<()>>,
    read_task: Task<()>,
    /// Read with the settings, and again as a lead's picker opens
    /// ([`RhoSettings::read_leads`]). A read that fails leaves what was read
    /// before, and says rho's own loop alone until one works.
    leads: LeadsRunOn,
    leads_task: Task<()>,
    /// Lists its models again, as the user asked, while under way.
    models_task: Option<Task<()>>,
    write_task: Task<()>,
}

impl MachineSettings {
    fn take_leads(&mut self, read: &Result<bool, DaemonError>) {
        self.leads = match read {
            Ok(true) => LeadsRunOn::ClaudeCode,
            Ok(false) => LeadsRunOn::Rho,
            Err(_) if self.leads == LeadsRunOn::Unread => LeadsRunOn::Rho,
            Err(_) => return,
        };
    }
}

/// One change on its way to a daemon.
struct Write {
    change: SettingChange,
    /// Who waits to hear how it went, who then says so instead of a
    /// [`Problem`].
    answer: Option<Answer>,
}

/// Shows in `settings`, as the daemon has them, the changes of `queued` it
/// doesn't know of yet, except those shown only once they land.
fn show_queued(queued: &[Write], settings: &mut AgentSettings) {
    for write in queued.iter().filter(|write| write.answer.is_none()) {
        settings.change(&write.change);
    }
}

/// How a write went: why it didn't land, if it didn't.
type Answer = oneshot::Sender<Result<(), SharedString>>;

/// Why the user's last change to a setting didn't land as made, until the
/// next one.
pub(crate) struct Problem {
    pub(crate) key: SettingKey,
    pub(crate) why: SharedString,
    pub(crate) tried: Tried,
}

/// The [`Problem`]s of settings, at most one for each setting of each `K`:
/// whose it is.
pub(crate) struct Problems<K>(Vec<(K, Problem)>);

impl<K> Default for Problems<K> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<K: Clone + PartialEq> Problems<K> {
    pub(crate) fn get(&self, of: &K, key: &SettingKey) -> Option<&Problem> {
        let mut problems = self.0.iter();
        problems
            .find(|(on, problem)| on == of && problem.key == *key)
            .map(|(_, problem)| problem)
    }

    pub(crate) fn set(&mut self, of: &K, problem: Problem) {
        self.drop(of, &problem.key);
        self.0.push((of.clone(), problem));
    }

    pub(crate) fn drop(&mut self, of: &K, key: &SettingKey) {
        self.retain(|on, problem| on != of || problem.key != *key);
    }

    /// Drops what was typed for `key` and isn't saved; whether there was any.
    pub(crate) fn give_up(&mut self, of: &K, key: &SettingKey) -> bool {
        let typed = self.get(of, key).and_then(Problem::typed).is_some();
        if typed {
            self.drop(of, key);
        }
        typed
    }

    pub(crate) fn retain(&mut self, keep: impl Fn(&K, &Problem) -> bool) {
        self.0.retain(|(on, problem)| keep(on, problem));
    }
}

/// What the user tried to make of a setting.
pub(crate) enum Tried {
    /// Auto was requested without a classifier model.
    NeedsClassifier,
    /// Text the setting doesn't take.
    Text(SharedString),
    /// A number past the setting's bounds, which was clamped to them and
    /// saved as this.
    Clamped(SettingValue),
    /// A change that wasn't saved.
    Change(SettingChange),
    /// An answer about a setting that syncs, such as removing its override,
    /// which these machines didn't take; none if it wasn't sent.
    Answer(Vec<MachineId>),
}

impl Problem {
    /// What the user typed that isn't saved, which the setting's box keeps.
    pub(crate) fn typed(&self) -> Option<SharedString> {
        match &self.tried {
            Tried::Text(text) => Some(text.clone()),
            Tried::Change(SettingChange::Set { value, .. }) => match value {
                SettingValue::Text(text) => Some(text.clone().into()),
                SettingValue::Integer(number) => Some(number.to_string().into()),
                _ => None,
            },
            Tried::NeedsClassifier
            | Tried::Change(SettingChange::Reset { .. })
            | Tried::Clamped(_)
            | Tried::Answer(_) => None,
        }
    }

    /// The change that wasn't saved, if that is what went wrong.
    pub(crate) fn unsaved(&self) -> Option<&SettingChange> {
        match &self.tried {
            Tried::Change(change) => Some(change),
            Tried::NeedsClassifier | Tried::Text(_) | Tried::Clamped(_) | Tried::Answer(_) => None,
        }
    }

    /// Whether `settings` have moved on from it: they hold what the user
    /// wanted after all, as when a write landed and its connection dropped
    /// before the answer, or no longer hold the number it was clamped to.
    pub(crate) fn is_moot(&self, settings: &AgentSettings) -> bool {
        match &self.tried {
            Tried::Change(SettingChange::Set { key, value }) => settings.value(key) == Some(value),
            Tried::Change(SettingChange::Reset { key }) => !settings.is_set(key),
            Tried::Clamped(kept) => settings.value(&self.key) != Some(kept),
            Tried::NeedsClassifier => settings.value(&self.key).is_some(),
            Tried::Text(_) | Tried::Answer(_) => false,
        }
    }
}

/// `machine`'s connection dropped before it answered changes to the
/// settings called `labels`.
pub(crate) struct ChangesLost {
    pub(crate) machine: MachineId,
    pub(crate) labels: Vec<SharedString>,
}

/// Every connected machine's rho settings. A machine that isn't connected
/// has none: [`crate::machines::Machines`] says why.
#[derive(Default)]
pub(crate) struct RhoSettings {
    machines: Vec<MachineSettings>,
    /// At most one per setting of a machine, connected or not.
    problems: Problems<MachineId>,
}

impl EventEmitter<ChangesLost> for RhoSettings {}

impl RhoSettings {
    fn entry(&self, machine: &MachineId) -> Option<&MachineSettings> {
        self.machines.iter().find(|entry| entry.id == *machine)
    }

    fn entry_mut(&mut self, machine: &MachineId) -> Option<&mut MachineSettings> {
        self.machines.iter_mut().find(|entry| entry.id == *machine)
    }

    /// Where a new lead can run on `machine`, as far as is known.
    pub(crate) fn leads_run_on(&self, machine: &MachineId) -> LeadsRunOn {
        self.entry(machine)
            .map_or(LeadsRunOn::Unread, |entry| entry.leads)
    }

    /// The machines connected, whose settings are read or being read.
    pub(crate) fn machines(&self) -> impl Iterator<Item = &MachineId> {
        self.machines.iter().map(|entry| &entry.id)
    }

    /// `machine`'s settings, while it is connected.
    pub(crate) fn loaded(&self, machine: &MachineId) -> Option<&Loaded> {
        self.entry(machine).map(|entry| &entry.loaded)
    }

    /// Whether `machine`, which is connected, has yet to say its settings.
    pub(crate) fn is_reading(&self, machine: &MachineId) -> bool {
        matches!(self.loaded(machine), Some(Loaded::Reading) | None)
    }

    /// Whether `machine`'s rho has a conversation model, which new sessions
    /// on its own loop need.
    pub(crate) fn conversation_model(&self, machine: &MachineId) -> Model {
        let Some(Loaded::Ready(settings)) = self.loaded(machine) else {
            return Model::Unread;
        };
        // A rho before 3.10 always has a model; a file that doesn't load
        // isn't for the onboarding to fix.
        match model(settings, CONVERSATION_MODEL) {
            Model::Unchosen => Model::Unchosen,
            Model::Unread | Model::Chosen => Model::Chosen,
        }
    }

    /// Whether `machine`'s rho has a permission classifier model, without
    /// which it runs nothing in Auto: unread too while its settings don't
    /// load or don't list the model.
    pub(crate) fn classifier_model(&self, machine: &MachineId) -> Model {
        match self.loaded(machine) {
            Some(Loaded::Ready(settings)) => model(settings, PERMISSION_CLASSIFIER),
            _ => Model::Unread,
        }
    }

    /// Answers once `machine`'s settings are read, or won't be; `None` when
    /// none are being read.
    pub(crate) fn reading(&mut self, machine: &MachineId) -> Option<oneshot::Receiver<()>> {
        let entry = self.entry_mut(machine)?;
        if !matches!(entry.loaded, Loaded::Reading) {
            return None;
        }
        let (reader, read) = oneshot::channel();
        entry.readers.push(reader);
        Some(read)
    }

    /// `machine`'s daemon, while it is connected: Settings sync reads and
    /// writes through it.
    pub(crate) fn daemon(&self, machine: &MachineId) -> Option<Daemon> {
        self.entry(machine).map(|entry| entry.daemon.clone())
    }

    /// Why the last changes made here didn't land as made.
    pub(crate) fn problems(&self) -> &Problems<MachineId> {
        &self.problems
    }

    /// Says why the user's change to a setting of `machine` didn't land as
    /// made, until the next one.
    pub(crate) fn set_problem(
        &mut self,
        machine: &MachineId,
        problem: Problem,
        cx: &mut Context<'_, Self>,
    ) {
        self.problems.set(machine, problem);
        cx.notify();
    }

    /// Gives up on what the user typed for setting `key` of `machine` that
    /// isn't saved, if anything.
    pub(crate) fn give_up(
        &mut self,
        machine: &MachineId,
        key: &SettingKey,
        cx: &mut Context<'_, Self>,
    ) {
        if self.problems.give_up(machine, key) {
            cx.notify();
        }
    }

    /// Drops the problems `machine`'s settings have moved on from. Not
    /// while they show changes the daemon hasn't taken, which prove nothing.
    fn drop_moot(&mut self, machine: &MachineId) {
        let entry = self
            .machines
            .iter()
            .find(|entry| entry.id == *machine)
            .filter(|entry| !entry.stale && entry.queued.is_empty() && entry.in_flight.is_empty());
        if let Some(Loaded::Ready(settings)) = entry.map(|entry| &entry.loaded) {
            self.problems
                .retain(|on, problem| on != machine || !problem.is_moot(settings));
        }
    }

    /// `machine` connected to `daemon`: reads its settings, which replace
    /// any read on an earlier connection.
    pub(crate) fn connected(
        &mut self,
        machine: &MachineId,
        daemon: Daemon,
        cx: &mut Context<'_, Self>,
    ) {
        self.disconnected(machine, cx);
        let leads = if daemon.info().runs_agents_on_runtimes() {
            LeadsRunOn::Unread
        } else {
            LeadsRunOn::Rho
        };
        self.machines.push(MachineSettings {
            id: machine.clone(),
            daemon,
            loaded: Loaded::Reading,
            queued: Vec::new(),
            in_flight: Vec::new(),
            stale: false,
            readers: Vec::new(),
            read_task: Task::ready(()),
            leads,
            leads_task: Task::ready(()),
            models_task: None,
            write_task: Task::ready(()),
        });
        self.read(machine, cx);
    }

    /// `machine`'s connection is gone: drops its settings, and says which
    /// changes were still on their way.
    pub(crate) fn disconnected(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.lose_writes(machine, cx);
        let before = self.machines.len();
        self.machines.retain(|entry| entry.id != *machine);
        if self.machines.len() != before {
            cx.notify();
        }
    }

    /// `machine` is gone from the settings: drops all that is known of it.
    pub(crate) fn forget(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.machines.retain(|entry| entry.id != *machine);
        self.problems.retain(|on, _| on != machine);
        cx.notify();
    }

    /// Whether `machine`'s models are being listed again
    /// ([`Self::list_models_again`]).
    pub(crate) fn is_relisting(&self, machine: &MachineId) -> bool {
        self.entry(machine)
            .is_some_and(|entry| entry.models_task.is_some())
    }

    /// Lists `machine`'s models again as the user asks: the daemon says
    /// nothing more of models it couldn't list until it is asked again.
    /// Its settings stay, and may change, meanwhile; those that couldn't
    /// be read are read again whole.
    pub(crate) fn list_models_again(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        if matches!(entry.loaded, Loaded::Ready(_)) {
            let daemon = entry.daemon.clone();
            let id = machine.clone();
            entry.models_task = Some(cx.spawn(async move |this, cx| {
                let models = daemon.setting_models().await;
                let _ = this.update(cx, |this, cx| {
                    let Some(entry) = this.entry_mut(&id) else {
                        return;
                    };
                    entry.models_task = None;
                    // Without a connection, its settings go too.
                    if let (Loaded::Ready(settings), Ok(models)) = (&mut entry.loaded, models) {
                        settings.set_models(models);
                    }
                    cx.notify();
                });
            }));
        } else {
            entry.loaded = Loaded::Reading;
            self.read(machine, cx);
        }
        cx.notify();
    }

    /// Asks again where `machine`'s leads can run: the user may have changed
    /// their lead, or the last read failed.
    pub(crate) fn read_leads(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        let daemon = entry.daemon.clone();
        let id = machine.clone();
        entry.leads_task = cx.spawn(async move |this, cx| {
            let leads = daemon.leads_run_on_claude_code().await;
            let _ = this.update(cx, |this, cx| {
                if let Some(entry) = this.entry_mut(&id) {
                    entry.take_leads(&leads);
                    cx.notify();
                }
            });
        });
    }

    /// Reads `machine`'s settings afresh, and where its leads can run, which
    /// a new lead waits for with them ([`Self::reading`]). What is shown
    /// stays until they arrive.
    fn read(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        let daemon = entry.daemon.clone();
        let id = machine.clone();
        entry.read_task = cx.spawn(async move |this, cx| {
            let (read, leads) =
                futures::join!(daemon.agent_settings(), daemon.leads_run_on_claude_code());
            let _ = this.update(cx, |this, cx| {
                if let Err(DaemonError::Closed | DaemonError::Stopping(_)) = &read {
                    this.lose_writes(&id, cx);
                }
                let Some(entry) = this.entry_mut(&id) else {
                    return;
                };
                entry.stale = false;
                entry.take_leads(&leads);
                entry.loaded = match read {
                    Ok(mut settings) => {
                        show_queued(&entry.queued, &mut settings);
                        Loaded::Ready(Box::new(settings))
                    }
                    Err(error) => Loaded::Failed(error.to_string().into()),
                };
                for reader in entry.readers.drain(..) {
                    let _ = reader.send(());
                }
                this.drop_moot(&id);
                this.write_next(&id, cx);
                cx.notify();
            });
        });
    }

    /// Takes in a change `machine`'s daemon sent.
    pub(crate) fn changed(
        &mut self,
        machine: &MachineId,
        changed: AgentSettingsChanged,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        let is_read = entry.read_task.is_ready();
        if let Loaded::Ready(settings) = &mut entry.loaded {
            settings.apply(changed);
            // Rho's own number for one setting can follow from another.
            show_queued(&entry.queued, settings);
            self.drop_moot(machine);
            cx.notify();
        }
        // What is being read may be from before the change.
        if !is_read {
            self.read(machine, cx);
        }
    }

    /// Makes `change` on `machine`: shows it at once, and writes it once
    /// the write before it, if any, returns.
    pub(crate) fn change(
        &mut self,
        machine: &MachineId,
        change: SettingChange,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        let Loaded::Ready(settings) = &mut entry.loaded else {
            return;
        };
        settings.change(&change);
        self.queue(
            machine,
            Write {
                change,
                answer: None,
            },
            cx,
        );
    }

    /// Writes `change` on `machine` as [`Self::change`] does, after any
    /// write before it, but shows it only once the daemon says it landed,
    /// and answers how the write went; `None` while `machine`'s settings
    /// aren't read.
    pub(crate) fn change_answered(
        &mut self,
        machine: &MachineId,
        change: SettingChange,
        cx: &mut Context<'_, Self>,
    ) -> Option<oneshot::Receiver<Result<(), SharedString>>> {
        if !matches!(self.loaded(machine)?, Loaded::Ready(_)) {
            return None;
        }
        let (answer, answered) = oneshot::channel();
        self.queue(
            machine,
            Write {
                change,
                answer: Some(answer),
            },
            cx,
        );
        Some(answered)
    }

    /// Sends `write` to `machine` once the write before it, if any,
    /// returns. It replaces one to the same setting still waiting.
    fn queue(&mut self, machine: &MachineId, write: Write, cx: &mut Context<'_, Self>) {
        self.problems.drop(machine, write.change.key());
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        if let Some(ix) = entry
            .queued
            .iter()
            .position(|queued| queued.change.key() == write.change.key())
        {
            if let Some(answer) = entry.queued.remove(ix).answer {
                let _ = answer.send(Err("Not saved: it was changed again first.".into()));
            }
        }
        entry.queued.push(write);
        self.write_next(machine, cx);
        cx.notify();
    }

    /// Sends `machine`'s waiting changes, unless a write is in flight or its
    /// settings are being read again.
    fn write_next(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        let settings = match &entry.loaded {
            Loaded::Ready(settings) => settings,
            Loaded::Reading => return,
            // Settings that don't read take no write.
            Loaded::Failed(_) => {
                let queued = std::mem::take(&mut entry.queued);
                self.refuse(machine, queued, &"Rho's settings didn't load".into(), cx);
                return;
            }
        };
        if entry.stale || !entry.in_flight.is_empty() || entry.queued.is_empty() {
            return;
        }
        // The revision read last, not the one this app's last write made:
        // the daemon takes it while only this app wrote since.
        let revision = settings.revision().clone();
        entry.in_flight = std::mem::take(&mut entry.queued);
        let changes = entry
            .in_flight
            .iter()
            .map(|write| write.change.clone())
            .collect();
        let daemon = entry.daemon.clone();
        let id = machine.clone();
        entry.write_task = cx.spawn(async move |this, cx| {
            let written = daemon.set_agent_settings(revision, changes).await;
            let _ = this.update(cx, |this, cx| this.written(&id, written, cx));
        });
    }

    /// A write to `machine` returned. A refused one is undone by reading
    /// the settings again, and each of its settings says why, as do those
    /// of the changes waiting behind it, made on settings that didn't hold.
    fn written(
        &mut self,
        machine: &MachineId,
        written: Result<(), DaemonError>,
        cx: &mut Context<'_, Self>,
    ) {
        let error = match written {
            Ok(()) => {
                let Some(entry) = self.entry_mut(machine) else {
                    return;
                };
                for answer in entry.in_flight.drain(..).filter_map(|write| write.answer) {
                    let _ = answer.send(Ok(()));
                }
                self.write_next(machine, cx);
                return;
            }
            Err(DaemonError::Closed | DaemonError::Stopping(_)) => {
                self.lose_writes(machine, cx);
                return;
            }
            Err(error) => error,
        };
        let why = match error {
            DaemonError::Conflict(_) => "settings changed elsewhere. Try again".into(),
            other => other.to_string().into(),
        };
        let refused = self.take_writes(machine);
        self.refuse(machine, refused, &why, cx);
        self.read(machine, cx);
    }

    /// Takes every change on its way to `machine`, whose settings still
    /// show them.
    fn take_writes(&mut self, machine: &MachineId) -> Vec<Write> {
        self.entry_mut(machine).map_or_default(|entry| {
            let mut writes = std::mem::take(&mut entry.in_flight);
            writes.append(&mut entry.queued);
            entry.stale |= !writes.is_empty();
            writes
        })
    }

    /// `machine`'s connection dropped with changes on their way: says which
    /// ones, as its settings no longer show.
    fn lose_writes(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let lost = self.take_writes(machine);
        let mut labels: Vec<SharedString> = match self.loaded(machine) {
            Some(Loaded::Ready(settings)) => lost
                .iter()
                .filter(|write| write.answer.is_none())
                .filter_map(|write| settings.spec(write.change.key()))
                .map(|spec| spec.label.clone().into())
                .collect(),
            _ => Vec::new(),
        };
        // One in flight and one waiting can be of the same setting.
        let mut named = HashSet::new();
        labels.retain(|label| named.insert(label.clone()));
        self.refuse(machine, lost, &"the connection dropped".into(), cx);
        if !labels.is_empty() {
            cx.emit(ChangesLost {
                machine: machine.clone(),
                labels,
            });
        }
    }

    /// Says `why` `writes` to `machine` didn't land: to who waits on one,
    /// else beside its setting.
    fn refuse(
        &mut self,
        machine: &MachineId,
        writes: Vec<Write>,
        why: &SharedString,
        cx: &mut Context<'_, Self>,
    ) {
        let why = SharedString::from(format!("Not saved: {}.", why.trim_end_matches('.')));
        for Write { change, answer } in writes {
            if let Some(answer) = answer {
                let _ = answer.send(Err(why.clone()));
            } else {
                let key = change.key().clone();
                let problem = Problem {
                    key,
                    why: why.clone(),
                    tried: Tried::Change(change),
                };
                self.set_problem(machine, problem, cx);
            }
        }
    }
}
