//! rho's own settings on each machine, its `config.toml`, as that machine's
//! daemon describes them, with the models a model setting may take: read
//! once its connection is up, then kept current by the daemon's changes, so
//! Settings shows them at once and follows a change made in rho's terminal
//! UI or by hand, and a sign-in that reaches more models. [`crate::settings_view`]
//! draws them; changes made there are written back through here, one write
//! at a time per machine.

use futures::channel::oneshot;
use gpui_kit::{Context, SharedString, Task};
use rho_ui_core::{
    agent_settings::{SettingChange, SettingKey},
    AgentSettings, AgentSettingsChanged, Daemon, DaemonError, CONVERSATION_MODEL,
};

use crate::machines::MachineId;

/// Whether the machine's rho has a conversation model, which rho leaves
/// unchosen until someone picks one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Model {
    /// Its daemon's settings haven't been read.
    Unread,
    Unchosen,
    Chosen,
}

/// What is known of one machine's rho settings.
pub(crate) enum Loaded {
    /// Being read.
    Reading,
    Ready(AgentSettings),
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
    queued: Vec<SettingChange>,
    /// Who waits to hear how the queued changes' write went.
    waiting: Vec<Answer>,
    /// Who waits to hear how the write in flight goes.
    answering: Vec<Answer>,
    /// Who waits for the first read to end, landed or not.
    readers: Vec<oneshot::Sender<()>>,
    writing: bool,
    /// Why the user's last change didn't land as made, until the next one.
    problem: Option<SharedString>,
    read_task: Task<()>,
    write_task: Task<()>,
}

/// How a write went: why it didn't land, if it didn't.
type Answer = oneshot::Sender<Result<(), SharedString>>;

/// Every connected machine's rho settings. A machine that isn't connected
/// has none: [`crate::machines::Machines`] says why.
#[derive(Default)]
pub(crate) struct RhoSettings {
    machines: Vec<MachineSettings>,
}

impl RhoSettings {
    fn entry(&self, machine: &MachineId) -> Option<&MachineSettings> {
        self.machines.iter().find(|entry| entry.id == *machine)
    }

    fn entry_mut(&mut self, machine: &MachineId) -> Option<&mut MachineSettings> {
        self.machines.iter_mut().find(|entry| entry.id == *machine)
    }

    /// The machines connected, whose settings are read or being read.
    pub(crate) fn machines(&self) -> impl Iterator<Item = &MachineId> {
        self.machines.iter().map(|entry| &entry.id)
    }

    /// `machine`'s settings, while it is connected.
    pub(crate) fn loaded(&self, machine: &MachineId) -> Option<&Loaded> {
        self.entry(machine).map(|entry| &entry.loaded)
    }

    /// Whether `machine`'s rho has a conversation model, which new sessions
    /// on its own loop need.
    pub(crate) fn conversation_model(&self, machine: &MachineId) -> Model {
        let Some(Loaded::Ready(settings)) = self.loaded(machine) else {
            return Model::Unread;
        };
        let key = SettingKey::new(CONVERSATION_MODEL);
        // A rho before 3.10 always has a model; a file that doesn't load
        // isn't for the onboarding to fix.
        let unchosen = settings.spec(&key).is_some()
            && settings.value(&key).is_none()
            && settings.errors().is_empty();
        if unchosen {
            Model::Unchosen
        } else {
            Model::Chosen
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

    /// Why the last change on `machine` didn't land as made.
    pub(crate) fn problem(&self, machine: &MachineId) -> Option<&SharedString> {
        self.entry(machine)?.problem.as_ref()
    }

    /// Says why the user's last change on `machine` didn't land as made,
    /// as one the page refused or clamped, until the next change.
    pub(crate) fn set_problem(
        &mut self,
        machine: &MachineId,
        problem: SharedString,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(entry) = self.entry_mut(machine) {
            entry.problem = Some(problem);
            cx.notify();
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
        self.forget(machine, cx);
        self.machines.push(MachineSettings {
            id: machine.clone(),
            daemon,
            loaded: Loaded::Reading,
            queued: Vec::new(),
            waiting: Vec::new(),
            answering: Vec::new(),
            readers: Vec::new(),
            writing: false,
            problem: None,
            read_task: Task::ready(()),
            write_task: Task::ready(()),
        });
        self.read(machine, cx);
    }

    /// `machine`'s connection is gone, or the machine is: drops its
    /// settings and any write on its way.
    pub(crate) fn forget(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let before = self.machines.len();
        self.machines.retain(|entry| entry.id != *machine);
        if self.machines.len() != before {
            cx.notify();
        }
    }

    /// Reads `machine`'s settings afresh. What is shown stays until they
    /// arrive.
    fn read(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        let daemon = entry.daemon.clone();
        let id = machine.clone();
        entry.read_task = cx.spawn(async move |this, cx| {
            let read = daemon.agent_settings().await;
            let _ = this.update(cx, |this, cx| {
                if let Some(entry) = this.entry_mut(&id) {
                    entry.loaded = match read {
                        Ok(settings) => Loaded::Ready(settings),
                        Err(error) => Loaded::Failed(error.to_string().into()),
                    };
                    for reader in entry.readers.drain(..) {
                        let _ = reader.send(());
                    }
                    cx.notify();
                }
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
        if let Some(MachineSettings {
            loaded: Loaded::Ready(settings),
            ..
        }) = self.entry_mut(machine)
        {
            settings.apply(changed);
            cx.notify();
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
        entry.problem = None;
        // A later change to a setting replaces one still waiting.
        entry.queued.retain(|queued| queued.key() != change.key());
        entry.queued.push(change);
        self.write_next(machine, cx);
        cx.notify();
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
        let entry = self.entry_mut(machine)?;
        if !matches!(entry.loaded, Loaded::Ready(_)) {
            return None;
        }
        let (answer, answered) = oneshot::channel();
        entry.waiting.push(answer);
        entry.problem = None;
        entry.queued.retain(|queued| queued.key() != change.key());
        entry.queued.push(change);
        self.write_next(machine, cx);
        Some(answered)
    }

    /// Sends `machine`'s waiting changes, unless a write is in flight.
    fn write_next(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        let Loaded::Ready(settings) = &entry.loaded else {
            // Settings that don't read take no write.
            if !matches!(entry.loaded, Loaded::Reading) {
                entry.queued.clear();
                for answer in entry.waiting.drain(..) {
                    let _ = answer.send(Err("Rho's settings didn't load.".into()));
                }
            }
            return;
        };
        if entry.writing || entry.queued.is_empty() {
            return;
        }
        // The revision read last, not the one this app's last write made:
        // the daemon takes it while only this app wrote since.
        let revision = settings.revision().clone();
        let changes = std::mem::take(&mut entry.queued);
        entry.answering = std::mem::take(&mut entry.waiting);
        let daemon = entry.daemon.clone();
        let id = machine.clone();
        entry.writing = true;
        entry.write_task = cx.spawn(async move |this, cx| {
            let written = daemon.set_agent_settings(revision, changes).await;
            let _ = this.update(cx, |this, cx| this.written(&id, written, cx));
        });
    }

    /// A write to `machine` returned. A refused one is undone by reading
    /// the settings again, and the page says why.
    fn written(
        &mut self,
        machine: &MachineId,
        written: Result<(), DaemonError>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        entry.writing = false;
        let answering = std::mem::take(&mut entry.answering);
        match written {
            Ok(()) => {
                for answer in answering {
                    let _ = answer.send(Ok(()));
                }
                self.write_next(machine, cx);
            }
            Err(error) => {
                entry.queued.clear();
                let problem: SharedString = match error {
                    DaemonError::Conflict(_) => {
                        "Settings changed elsewhere; please try again.".into()
                    }
                    other => format!("Your change didn't land: {other}").into(),
                };
                for answer in answering.into_iter().chain(entry.waiting.drain(..)) {
                    let _ = answer.send(Err(problem.clone()));
                }
                entry.problem = Some(problem);
                self.read(machine, cx);
                cx.notify();
            }
        }
    }
}
