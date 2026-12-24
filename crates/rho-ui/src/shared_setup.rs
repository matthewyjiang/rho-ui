//! Settings → Experimental → Sync settings: what each machine's Rho says of
//! the settings it keeps the same as other machines', and the runs that
//! start, stop and restore. What it means put side by side is
//! [`rho_ui_core::shared_setup`]'s; this reads each connected machine again
//! as its settings change, and holds the last run's outcome. It lives with
//! the app ([`SharedSetup::shared`]), not the Settings dialog, so closing
//! the dialog never cuts a run short. It isn't [`crate::settings_sync`],
//! which copies settings from one machine to another once.

use std::collections::BTreeMap;
use std::time::Duration;

use futures::future::join_all;
use gpui_kit::{App, AppContext as _, Context, Entity, Global, SharedString, Subscription, Task};
use rho_ui_core::{
    shared_setup::{
        sync, AfterStop, Comparison, Daemons, Left, Machine, NotSynced, Overview, Pending, Reach,
        Reading, Refusal, SharedItem, Stopped, Trouble, Unfinished,
    },
    Daemon, DaemonError,
};

use crate::{
    experimental::SYNC_SETTINGS,
    machines::{unreachable_note, MachineId, MachineStatus, Machines},
    rho_settings::RhoSettings,
    settings::Settings,
};

/// How long another program gets to finish saving `config.toml` before its
/// machine is read again. It is a local file of a few kilobytes, saved long
/// before this.
const SAVING_RETRY: Duration = Duration::from_secs(1);

/// One connected machine whose Rho knows shared settings.
struct Connected {
    daemon: Daemon,
    reach: Reach,
    /// Its settings changed while it was being read.
    stale: bool,
    reading: bool,
    task: Task<()>,
}

/// What is being done to the machines' shared settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Busy {
    Syncing,
    Stopping,
}

/// What a run left undone on one machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Leftover {
    /// It still syncs, and why.
    StillSyncing {
        machine: MachineId,
        why: SharedString,
    },
    /// These settings, by label, weren't put back, as they changed since.
    NotRestored {
        machine: MachineId,
        settings: Vec<SharedString>,
    },
    /// These settings, by label, aren't in use there yet, and why.
    NotSynced {
        machine: MachineId,
        settings: Vec<SharedString>,
        why: SharedString,
    },
    /// Nothing was synced: this machine couldn't be asked, and why.
    Failed {
        machine: MachineId,
        why: SharedString,
    },
    /// Nothing was synced: a setting changed after it was compared.
    Changed,
}

/// Every machine's shared settings, and what is being done to them.
pub(crate) struct SharedSetup {
    machines: Entity<Machines>,
    rho_settings: Entity<RhoSettings>,
    connected: BTreeMap<MachineId, Connected>,
    /// What a machine said last, for once it is asleep.
    last: BTreeMap<MachineId, Reading>,
    busy: Option<Busy>,
    leftovers: Vec<Leftover>,
    run: Task<()>,
    _subscriptions: [Subscription; 2],
}

/// The app's one, made when Settings first opens.
struct Shared(Entity<SharedSetup>);

impl Global for Shared {}

impl SharedSetup {
    /// The app's, of the machines `machines` lists, through the daemons
    /// `rho_settings` holds.
    pub(crate) fn shared(
        machines: &Entity<Machines>,
        rho_settings: &Entity<RhoSettings>,
        cx: &mut App,
    ) -> Entity<Self> {
        if let Some(Shared(shared)) = cx.try_global::<Shared>() {
            return shared.clone();
        }
        let shared = cx.new(|cx| {
            let mut this = Self {
                machines: machines.clone(),
                rho_settings: rho_settings.clone(),
                connected: BTreeMap::new(),
                last: BTreeMap::new(),
                busy: None,
                leftovers: Vec::new(),
                run: Task::ready(()),
                _subscriptions: [
                    cx.observe(rho_settings, |this: &mut Self, _, cx| this.follow(cx)),
                    // Their names and states show beside their settings.
                    cx.observe(machines, |_, _, cx| cx.notify()),
                ],
            };
            this.follow(cx);
            this
        });
        cx.set_global(Shared(shared.clone()));
        shared
    }

    /// `machine`'s settings changed: reads them again, for the app's one,
    /// once Settings has opened it.
    pub(crate) fn changed(machine: &MachineId, cx: &mut App) {
        if let Some(shared) = cx.try_global::<Shared>().map(|shared| shared.0.clone()) {
            shared.update(cx, |this, cx| this.read(machine, cx));
        }
    }

    /// Reads each machine that connected anew, and lets go of those that
    /// aren't connected any more.
    fn follow(&mut self, cx: &mut Context<'_, Self>) {
        let now: BTreeMap<MachineId, Daemon> = {
            let settings = self.rho_settings.read(cx);
            settings
                .machines()
                .filter_map(|machine| Some((machine.clone(), settings.daemon(machine)?)))
                .collect()
        };
        let before = self.connected.len();
        self.connected.retain(|machine, held| {
            now.get(machine)
                .is_some_and(|daemon| daemon.is_same_connection(&held.daemon))
        });
        let mut moved = self.connected.len() != before;
        for (machine, daemon) in now {
            if self.connected.contains_key(&machine) {
                continue;
            }
            moved = true;
            let shares = daemon.info().shares_settings();
            let reach = if shares {
                Reach::Loading
            } else {
                Reach::NeedsUpdate
            };
            self.connected.insert(
                machine.clone(),
                Connected {
                    daemon,
                    reach,
                    stale: false,
                    reading: false,
                    task: Task::ready(()),
                },
            );
            self.read(&machine, cx);
        }
        if moved {
            cx.notify();
        }
    }

    /// Reads `machine`, or again once the read under way ends, and again
    /// while its `config.toml` is being saved. What it said before stays
    /// until then.
    fn read(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(held) = self.connected.get_mut(machine) else {
            return;
        };
        if held.reach == Reach::NeedsUpdate {
            return;
        }
        if held.reading {
            held.stale = true;
            return;
        }
        held.reading = true;
        let daemon = held.daemon.clone();
        let machine = machine.clone();
        held.task = cx.spawn(async move |this, cx| loop {
            let read = daemon.shared_setup().await;
            let saving = |reading: &Reading| reading.trouble() == Some(Trouble::Saving);
            if read.as_ref().is_ok_and(saving) {
                cx.background_executor().timer(SAVING_RETRY).await;
                continue;
            }
            let again = this.update(cx, |this, cx| this.take(&machine, read, cx));
            if !again.unwrap_or(false) {
                return;
            }
        });
    }

    /// Takes in what `machine` answered; whether to read it again at once.
    fn take(
        &mut self,
        machine: &MachineId,
        read: Result<Reading, DaemonError>,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Some(held) = self.connected.get_mut(machine) else {
            return false;
        };
        held.reading = std::mem::take(&mut held.stale);
        // An answer from before the last change would undo it on screen.
        if held.reading && held.reach != Reach::Loading {
            return true;
        }
        held.reach = match read {
            Ok(reading) => {
                self.last.insert(machine.clone(), reading.clone());
                Reach::Read(reading)
            }
            Err(error) => Reach::Unreadable(error.to_string()),
        };
        cx.notify();
        held.reading
    }

    /// The connected machines whose Rho knows shared settings.
    pub(crate) fn daemons(&self) -> Daemons {
        self.connected
            .iter()
            .filter(|(_, held)| held.reach != Reach::NeedsUpdate)
            .map(|(machine, held)| (machine.clone(), held.daemon.clone()))
            .collect()
    }

    /// Shows a setting of `machine` as a call that changed it answered, and
    /// reads the machine again.
    pub(crate) fn took(
        &mut self,
        machine: &MachineId,
        item: SharedItem,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(Reach::Read(reading)) = self
            .connected
            .get_mut(machine)
            .map(|connected| &mut connected.reach)
        {
            reading.take(item);
            cx.notify();
        }
        self.read(machine, cx);
    }

    /// Every machine as it is known now, in the order Rho UI lists them.
    pub(crate) fn overview(&self, cx: &App) -> Overview {
        let machines = self.machines.read(cx);
        let listed = machines.iter().map(|machine| Machine {
            id: machine.id.clone(),
            name: machines.spoken_label(&machine.id),
            reach: self.reach(&machine.id, machines),
        });
        Overview::new(listed.collect())
    }

    fn reach(&self, machine: &MachineId, machines: &Machines) -> Reach {
        if let Some(held) = self.connected.get(machine) {
            return held.reach.clone();
        }
        match machines.status(machine) {
            None | Some(MachineStatus::Connecting | MachineStatus::Ready { .. }) => Reach::Loading,
            Some(MachineStatus::Offline(_)) => Reach::Asleep(self.last.get(machine).cloned()),
            Some(MachineStatus::OlderDaemon { .. } | MachineStatus::OlderRho) => Reach::NeedsUpdate,
            Some(_) => Reach::Unreadable(unreachable_note(machines, machine).unwrap_or_default()),
        }
    }

    /// Whether machines are being made to sync, or to stop.
    pub(crate) fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    /// What the last run left undone.
    pub(crate) fn leftovers(&self) -> &[Leftover] {
        &self.leftovers
    }

    /// Has every machine that syncs stop, as the person confirmed: those
    /// connected now, and through them those asleep.
    pub(crate) fn stop(&mut self, after: AfterStop, cx: &mut Context<'_, Self>) {
        if self.busy.is_some() {
            return;
        }
        let overview = self.overview(cx);
        let asked: Vec<_> = overview
            .stops(after)
            .into_iter()
            .filter_map(|(machine, params)| {
                let daemon = self.connected.get(&machine)?.daemon.clone();
                Some((machine, daemon, params))
            })
            .collect();
        self.busy = Some(Busy::Stopping);
        self.leftovers.clear();
        self.run = cx.spawn(async move |this, cx| {
            let stops = asked
                .into_iter()
                .map(|(machine, daemon, params)| async move {
                    let stopped = daemon.stop_sharing(&params).await;
                    (machine, stopped)
                });
            let stopped = join_all(stops).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                for (machine, stopped) in stopped {
                    this.leftovers
                        .extend(leftover(&machine, stopped, &overview));
                    this.read(&machine, cx);
                }
                cx.notify();
            });
        });
        cx.notify();
    }

    /// Has `machines` sync as the person confirmed in `agreed`.
    pub(crate) fn sync(
        &mut self,
        machines: &[MachineId],
        agreed: Comparison,
        cx: &mut Context<'_, Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let names: Vec<(MachineId, String)> = {
            let list = self.machines.read(cx);
            let name = |id: &MachineId| (id.clone(), list.spoken_label(id));
            machines.iter().map(name).collect()
        };
        let daemons = self.daemons();
        self.busy = Some(Busy::Syncing);
        self.leftovers.clear();
        self.run = cx.spawn(async move |this, cx| {
            let synced = sync(&names, &daemons, &agreed).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.leftovers = match synced {
                    Ok(unfinished) => not_synced(unfinished),
                    Err(NotSynced::Changed) => vec![Leftover::Changed],
                    Err(NotSynced::Failed { machine, error }) => vec![Leftover::Failed {
                        machine,
                        why: error.to_string().into(),
                    }],
                };
                for (machine, _) in &names {
                    this.read(machine, cx);
                }
                cx.notify();
            });
        });
        cx.notify();
    }

    /// Whether the person switched the feature on.
    pub(crate) fn is_on(cx: &App) -> bool {
        cx.global::<Settings>().is_on(&SYNC_SETTINGS)
    }
}

/// What `machine`'s answer to a stop left undone, if anything. `overview`,
/// from before the stop, has the settings' labels.
fn leftover(
    machine: &MachineId,
    stopped: Result<Stopped, DaemonError>,
    overview: &Overview,
) -> Option<Leftover> {
    let machine = machine.clone();
    match stopped {
        Ok(Stopped::Before) => None,
        Ok(Stopped::Now { kept }) if kept.is_empty() => None,
        Ok(Stopped::Now { kept }) => {
            let held = overview.machines().iter().find(|held| held.id == machine);
            let reading = held.and_then(|held| held.reach.reading());
            let label = |key| reading.map(|reading| reading.label(key).into());
            Some(Leftover::NotRestored {
                machine,
                settings: kept.iter().filter_map(label).collect(),
            })
        }
        Err(error) => Some(Leftover::StillSyncing {
            machine,
            why: error.to_string().into(),
        }),
    }
}

/// `unfinished`, the settings of one machine with one reason together.
fn not_synced(unfinished: Vec<Unfinished>) -> Vec<Leftover> {
    let mut leftovers: Vec<(MachineId, SharedString, Vec<SharedString>)> = Vec::new();
    for Unfinished {
        machine,
        setting,
        left,
    } in unfinished
    {
        let why = left_words(&left);
        let known = leftovers
            .iter_mut()
            .find(|(id, known, _)| *id == machine && *known == why);
        match known {
            Some((_, _, settings)) => settings.push(setting.into()),
            None => leftovers.push((machine, why, vec![setting.into()])),
        }
    }
    let leftover = |(machine, why, settings)| Leftover::NotSynced {
        machine,
        settings,
        why,
    };
    leftovers.into_iter().map(leftover).collect()
}

/// What keeps a value out of use on a machine.
fn left_words(left: &Left) -> SharedString {
    let pending = |why: &Pending| match why {
        Pending::NotThere => "Pending".into(),
        Pending::UpdateRequired => "Rho update required".into(),
        Pending::SignInRequired { provider } => format!("Not signed in to {provider}").into(),
        Pending::Refused(why) => why.into(),
    };
    match left {
        Left::ApprovalRequired => "Approval required".into(),
        Left::Pending(why) | Left::Refused(Refusal::Unusable(why)) => pending(why),
        Left::Refused(refusal) => refusal.to_string().into(),
    }
}
