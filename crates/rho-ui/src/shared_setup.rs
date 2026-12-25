//! Settings → Experimental → Sync settings: what each machine's Rho says of
//! the settings it keeps the same as other machines', and the runs that
//! start, stop and restore. What it means put side by side is
//! [`rho_ui_core::shared_setup`]'s; this reads each connected machine again
//! as its settings change, and holds the last run's outcome. It lives with
//! the app ([`SharedSetup::shared`]), not the Settings dialog, so closing
//! the dialog never cuts a run short. It isn't [`crate::settings_sync`],
//! which copies settings from one machine to another once.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use futures::future::join_all;
use gpui_kit::{App, AppContext as _, Context, Entity, Global, SharedString, Subscription, Task};
use rho_ui_core::{
    shared_setup::{
        plain, sync, Comparison, Daemons, Left, Machine, Overview, Pending, Reach, Reading,
        Refusal, SharedItem, Standing, Stopped, Trouble, Unfinished, WhyNot,
    },
    Daemon, DaemonError,
};

use crate::{
    experimental::SYNC_SETTINGS,
    machines::{KnownDaemons, MachineId, MachineStatus, Machines},
    rho_settings::RhoSettings,
    settings::Settings,
    shared_changes::SharedChanges,
};

/// How long another program gets to finish saving `config.toml` before its
/// machine is read again. It is a local file of a few kilobytes, saved long
/// before this.
const SAVING_RETRY: Duration = Duration::from_secs(1);

/// How long a run waits for each answer, so that one whose Rho hangs keeps
/// nobody from the page: a link that is alive never ends such a wait, nor
/// does the client. As long as Rho gives two machines to exchange shared
/// settings (its `EXCHANGE_TIMEOUT`), which rides out the 34 s of silence it
/// measured on a live but lossy link. What was asked may still be done
/// after: the machine then says so, and is read again.
pub(crate) const ANSWER_LIMIT: Duration = Duration::from_secs(60);

/// One connected machine whose Rho knows shared settings.
struct Connected {
    daemon: Daemon,
    reach: Reach,
    /// Its settings changed while it was being read.
    stale: bool,
    reading: bool,
    task: Task<()>,
}

/// What a run left undone on one machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Leftover {
    /// It still syncs, and why.
    StillSyncing {
        machine: MachineId,
        why: SharedString,
    },
    /// It didn't answer a stop, or a restore, within [`ANSWER_LIMIT`] or
    /// before its connection went. Over once it is read.
    NoAnswer {
        machine: MachineId,
        may_still: Option<Late>,
    },
    /// `silent` didn't answer a sync, as in [`Self::NoAnswer`], so it ended
    /// halfway.
    SyncUnfinished {
        silent: Vec<MachineId>,
        /// Over once all of these, which it was for, say that they sync;
        /// `None` if it changed no setting, which their word doesn't mend.
        over_with: Option<Vec<MachineId>>,
    },
    /// The previous settings are back on `machines`, but for these, by label,
    /// for a reason of [`Stopped::Now`]'s.
    PartlyRestored {
        machines: Vec<MachineId>,
        except: Vec<(MachineId, Vec<SharedString>)>,
    },
    /// Nothing was stopped or put back: these machines, which the person
    /// confirmed, can't get their previous settings back now.
    NothingRestored { machines: Vec<MachineId> },
    /// It refused a restore, as it had stopped already, so nothing was put
    /// back.
    StoppedBefore { machine: MachineId },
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

/// What machines are being made to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Run {
    Sync,
    Stop,
    Restore,
}

/// What a machine was asked to do, and may do yet if it didn't answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Late {
    Stop,
    Restore,
}

/// What the question before a restore says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RestoreQuestion {
    /// The machines that get their previous settings back, by name too.
    pub(crate) restores: Vec<(MachineId, SharedString)>,
    /// The names of those that only stop.
    pub(crate) keeps: Vec<SharedString>,
    /// Restoring may turn Bypass on.
    pub(crate) warns: bool,
}

impl RestoreQuestion {
    /// Whether a yes to this one is a yes to `now` too: it names the same
    /// machines, and warned if `now` does.
    fn covers(&self, now: &Self) -> bool {
        self.restores == now.restores && self.keeps == now.keeps && (self.warns || !now.warns)
    }
}

/// Every machine's shared settings, and what is being done to them.
pub(crate) struct SharedSetup {
    machines: Entity<Machines>,
    rho_settings: Entity<RhoSettings>,
    connected: BTreeMap<MachineId, Connected>,
    /// What a machine said last, for once it is asleep.
    last: BTreeMap<MachineId, Reading>,
    /// Machines are being made to sync, or to stop. What they say meanwhile
    /// is halfway, so it doesn't show.
    run: Option<Run>,
    leftovers: Vec<Leftover>,
    unfinished: Vec<Unfinished>,
    /// The machines the last sync was for, until each has said whether it
    /// syncs now.
    joining: BTreeSet<MachineId>,
    task: Task<()>,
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
                run: None,
                leftovers: Vec::new(),
                unfinished: Vec::new(),
                joining: BTreeSet::new(),
                task: Task::ready(()),
                _subscriptions: [
                    cx.observe(rho_settings, |this: &mut Self, _, cx| this.follow(cx)),
                    // Their names and states show beside their settings.
                    cx.observe(machines, |this: &mut Self, _, cx| {
                        this.forget_done(cx);
                        cx.notify();
                    }),
                ],
            };
            this.follow(cx);
            this
        });
        cx.set_global(Shared(shared.clone()));
        shared
    }

    /// `machine`'s shared settings changed: reads them again, for the app's one,
    /// once Settings has opened it.
    pub(crate) fn changed(machine: &MachineId, cx: &mut App) {
        if let Some(shared) = cx.try_global::<Shared>().map(|shared| shared.0.clone()) {
            shared.update(cx, |this, cx| this.read(machine, cx));
        }
    }

    /// Whether restoring may turn Bypass on, as far as is known: also while
    /// a machine whose settings changed is being read, or a change of the
    /// permission mode made here is on its way.
    pub(crate) fn may_restore_bypass(&self, cx: &App) -> bool {
        self.connected.values().any(|held| held.reading)
            || SharedChanges::is_changing_mode(cx)
            || self.overview(cx).may_restore_bypass()
    }

    /// The app's one, once Settings has opened it.
    #[cfg(test)]
    pub(crate) fn opened(cx: &App) -> Option<&Self> {
        cx.try_global::<Shared>().map(|shared| shared.0.read(cx))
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
            self.forget_done(cx);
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
        if self.run.is_some() {
            return;
        }
        held.reading = true;
        held.stale = false;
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
        // The run reads every machine again as it ends.
        if self.run.is_some() {
            return false;
        }
        // An answer from before the last change would undo it on screen.
        held.reading = std::mem::take(&mut held.stale);
        if held.reading {
            return true;
        }
        held.reach = match read {
            Ok(reading) => {
                self.last.insert(machine.clone(), reading.clone());
                self.joining.remove(machine);
                if reading.can_restore() {
                    forget_lost(&mut self.leftovers, |lost| lost == machine);
                }
                Reach::Read(reading)
            }
            Err(error) => Reach::Unreadable(plain(&error.to_string())),
        };
        self.forget_done(cx);
        cx.notify();
        false
    }

    /// Drops what the last run left that is over: for good, whatever starts
    /// to sync later.
    fn forget_done(&mut self, cx: &App) {
        if self.leftovers.is_empty() {
            return;
        }
        let overview = self.overview(cx);
        let lists = |among: &Overview, id: &MachineId| {
            let mut machines = among.machines().iter();
            machines.any(|machine| machine.id == *id)
        };
        let may_sync = may_sync(&overview);
        forget_lost(&mut self.leftovers, |id| !may_sync || !lists(&overview, id));
        let may_still = overview.without_stopped();
        let unread = may_still.only(|machine| !matches!(machine.reach, Reach::Read(_)));
        self.leftovers.retain(|left| match left {
            Leftover::StillSyncing { machine, .. } => lists(&may_still, machine),
            Leftover::NoAnswer { machine, .. } => lists(&unread, machine),
            Leftover::SyncUnfinished {
                over_with: Some(joining),
                ..
            } => {
                let syncs = |machine: &Machine| matches!(&machine.reach, Reach::Read(reading) if reading.is_syncing());
                let mut machines = overview.machines().iter();
                machines.any(|machine| joining.contains(&machine.id) && !syncs(machine))
            }
            _ => true,
        });
    }

    /// The connected machines whose Rho knows shared settings.
    pub(crate) fn daemons(&self) -> Daemons {
        self.connected
            .iter()
            .filter(|(_, held)| held.reach != Reach::NeedsUpdate)
            .map(|(machine, held)| (machine.clone(), held.daemon.clone()))
            .collect()
    }

    /// [`Self::daemons`] for a run, which waits [`ANSWER_LIMIT`] for each
    /// answer.
    fn daemons_in_time(&self, cx: &App) -> Daemons {
        let limited = self.daemons().into_iter().map(|(machine, daemon)| {
            let executor = cx.background_executor().clone();
            let limited = daemon.answering_within(move || executor.timer(ANSWER_LIMIT));
            (machine, limited)
        });
        limited.collect()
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
            daemon: KnownDaemons::of(&machine.id, cx),
            reach: self.reach(&machine.id, machines),
        });
        Overview::new(listed.collect())
    }

    fn reach(&self, machine: &MachineId, machines: &Machines) -> Reach {
        if let Some(held) = self.connected.get(machine) {
            let mut reach = held.reach.clone();
            if let (Reach::Read(reading), Some(links)) = (&mut reach, machines.links_of(machine)) {
                reading.set_links(links);
            }
            return reach;
        }
        match machines.status(machine) {
            None | Some(MachineStatus::Ready { .. }) => Reach::Loading,
            // Once its outage is said, a machine being dialed again is away, below.
            Some(MachineStatus::Connecting) if machines.said_outage(machine).is_none() => {
                Reach::Loading
            }
            Some(MachineStatus::OlderDaemon { .. } | MachineStatus::OlderRho) => Reach::NeedsUpdate,
            Some(_) => Reach::Asleep(self.last.get(machine).cloned()),
        }
    }

    /// Whether `machine` is connected, but still to say if it syncs. Another
    /// that syncs may say so of it meanwhile. One still being dialed isn't
    /// meant, though it shows as [`Reach::Loading`] too: it may be away.
    pub(crate) fn is_unread(&self, machine: &MachineId) -> bool {
        let held = self.connected.get(machine);
        held.is_some_and(|held| held.reach == Reach::Loading)
    }

    /// Whether the last sync was for `machine`, which hasn't said yet if it
    /// syncs now.
    pub(crate) fn is_joining(&self, machine: &MachineId) -> bool {
        self.joining.contains(machine)
    }

    /// What machines are being made to do now.
    pub(crate) fn running(&self) -> Option<Run> {
        self.run
    }

    /// What isn't done, as `overview` has it: what the last run left, and
    /// what waits on a machine that syncs.
    pub(crate) fn leftovers(&self, overview: &Overview) -> Vec<Leftover> {
        let mut leftovers = self.leftovers.clone();
        if !overview.syncing().is_empty() && self.run.is_none() {
            let mut waiting = self.waiting(&overview.without_stopped());
            let is_unfinished = |left: &Leftover| matches!(left, Leftover::SyncUnfinished { .. });
            if leftovers.iter().any(is_unfinished) {
                // Said of the machine already.
                waiting.retain(|left| !awaits_answer(left));
            }
            leftovers.extend(not_synced(waiting));
        }
        leftovers
    }

    /// Forgets what the last run left, once the person turns the switch or
    /// starts another, but for the machines that didn't answer, until they
    /// are read.
    pub(crate) fn forget_leftovers(&mut self, cx: &mut Context<'_, Self>) {
        let is_unanswered = |left: &Leftover| matches!(left, Leftover::NoAnswer { .. });
        self.leftovers.retain(is_unanswered);
        cx.notify();
    }

    /// Whether `machine` didn't answer a stop or a restore, and hasn't said
    /// since if it syncs.
    pub(crate) fn is_unanswered(&self, machine: &MachineId) -> bool {
        let mut leftovers = self.leftovers.iter();
        leftovers
            .any(|left| matches!(left, Leftover::NoAnswer { machine: id, .. } if id == machine))
    }

    /// The settings a machine that syncs doesn't use yet: those it says so
    /// of now, and those the last run couldn't set, unless they are since.
    fn waiting(&self, overview: &Overview) -> Vec<Unfinished> {
        let mut waiting = Vec::new();
        for row in overview.rows() {
            for (machine, held) in overview.machines().iter().zip(&row.machines) {
                let left = match &held.standing {
                    Standing::ApprovalRequired => Some(Left::ApprovalRequired),
                    // Done, or someone chose otherwise since.
                    Standing::Synced | Standing::Override => None,
                    Standing::Pending(why) if *why != Pending::NotThere => {
                        Some(Left::Pending(why.clone()))
                    }
                    // On its way, unless the last run couldn't pass it on.
                    standing => {
                        let mut last = self.unfinished.iter();
                        last.find(|last| last.machine == held.machine && last.item == row.item)
                            .map(|last| last.left.clone())
                            // Nothing is on its way that no machine shares.
                            .filter(|left| {
                                *standing != Standing::Separate
                                    || *left != Left::Pending(Pending::NotThere)
                            })
                    }
                };
                let label = machine
                    .reach
                    .reading()
                    .map(|reading| reading.label(&row.item));
                if let (Some(left), Some(setting)) = (left, label) {
                    waiting.push(Unfinished {
                        machine: held.machine.clone(),
                        item: row.item.clone(),
                        setting,
                        left,
                    });
                }
            }
        }
        waiting
    }

    /// The question before a restore, as things are now; `None` when no
    /// machine can restore.
    pub(crate) fn restore_question(&self, cx: &App) -> Option<RestoreQuestion> {
        let overview = self.overview(cx);
        let restorable = overview.restorable();
        let restores = |id: &MachineId| restorable.contains(id);
        let machines = overview.machines().iter();
        let restores_by_name: Vec<_> = machines
            .filter(|machine| restores(&machine.id))
            .map(|machine| (machine.id.clone(), machine.name.clone().into()))
            .collect();
        let keeps = overview
            .syncing()
            .into_iter()
            .filter(|syncing| !syncing.machine.as_ref().is_some_and(restores))
            .map(|syncing| syncing.name.into())
            .collect();
        (!restores_by_name.is_empty()).then(|| RestoreQuestion {
            restores: restores_by_name,
            keeps,
            warns: self.may_restore_bypass(cx),
        })
    }

    /// Restores as the person confirmed in `asked`, if that still says what
    /// happens, by what each machine said last. Else nothing is sent to any
    /// machine, as a stop can't be taken back, and this returns the question
    /// to ask instead, if there is one.
    pub(crate) fn restore(
        &mut self,
        asked: &RestoreQuestion,
        cx: &mut Context<'_, Self>,
    ) -> Option<RestoreQuestion> {
        if self.run.is_some() {
            return None;
        }
        let machines = asked.restores.iter().map(|(id, _)| id.clone());
        let machines: Vec<MachineId> = machines.collect();
        match self.restore_question(cx) {
            Some(now) if asked.covers(&now) => self.stop_all(&machines, cx),
            Some(now) => return Some(now),
            None if may_sync(&self.overview(cx)) => {
                self.forget_leftovers(cx);
                self.leftovers.push(Leftover::NothingRestored { machines });
            }
            // Another app stopped them all, which the page shows.
            None => {}
        }
        None
    }

    /// Has every machine that syncs stop, as the person confirmed, with the
    /// settings it has.
    pub(crate) fn stop(&mut self, cx: &mut Context<'_, Self>) {
        if self.run.is_none() {
            self.stop_all(&[], cx);
        }
    }

    /// Has every machine that syncs stop: those read now, and through them
    /// those asleep or unread. Those of `restore` get their previous settings
    /// back.
    fn stop_all(&mut self, restore: &[MachineId], cx: &mut Context<'_, Self>) {
        let overview = self.overview(cx);
        let daemons = self.daemons_in_time(cx);
        let asked: Vec<_> = overview
            .stops(restore)
            .into_iter()
            .filter_map(|(machine, params)| {
                let daemon = daemons.get(&machine)?.clone();
                Some((machine, daemon, params))
            })
            .collect();
        let passed_on: Vec<MachineId> = overview
            .syncing()
            .into_iter()
            .filter_map(|syncing| syncing.machine)
            .filter(|machine| !restore.contains(machine))
            .collect();
        self.run = Some(if restore.is_empty() {
            Run::Stop
        } else {
            Run::Restore
        });
        self.forget_leftovers(cx);
        self.unfinished.clear();
        self.joining.clear();
        self.task = cx.spawn(async move |this, cx| {
            let stops = asked
                .into_iter()
                .map(|(machine, daemon, params)| async move {
                    let stopped = daemon.stop_sharing(&params).await;
                    (machine, params.undo, stopped)
                });
            let stopped = join_all(stops).await;
            let _ = this.update(cx, |this, cx| {
                let now = |(id, _, stopped): &(MachineId, _, _)| {
                    matches!(stopped, Ok(Stopped::Now { .. })).then(|| id.clone())
                };
                let told: Vec<MachineId> = stopped.iter().filter_map(now).collect();
                if !told.is_empty() {
                    // Those that didn't answer stop as they wake, so what
                    // they said before is no part of a later setup.
                    let is_over = |id: &MachineId| told.contains(id) || passed_on.contains(id);
                    this.last.retain(|machine, _| !is_over(machine));
                }
                this.leftovers.extend(partly_restored(&stopped, &overview));
                for (machine, undo, stopped) in stopped {
                    // One that had stopped already is done, unless it was to
                    // restore too.
                    if undo || stopped != Ok(Stopped::Before) {
                        let asked = if undo { Late::Restore } else { Late::Stop };
                        this.leftovers.extend(leftover(machine, asked, stopped));
                    }
                }
                this.finish(cx);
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
        if self.run.is_some() {
            return;
        }
        let names: Vec<(MachineId, String)> = {
            let list = self.machines.read(cx);
            let name = |id: &MachineId| (id.clone(), list.spoken_label(id));
            machines.iter().map(name).collect()
        };
        let daemons = self.daemons_in_time(cx);
        let syncing = self.overview(cx).syncing().into_iter();
        self.joining = syncing.filter_map(|syncing| syncing.machine).collect();
        let joining = machines.to_vec();
        self.run = Some(Run::Sync);
        self.forget_leftovers(cx);
        self.unfinished.clear();
        self.task = cx.spawn(async move |this, cx| {
            let synced = sync(&names, &daemons, &agreed).await;
            let missed = daemons.iter().filter(|(_, daemon)| daemon.missed_answer());
            let mut silent: BTreeSet<MachineId> = missed.map(|(id, _)| id.clone()).collect();
            let _ = this.update(cx, |this, cx| {
                let (over_with, failed) = match synced {
                    Ok(unfinished) => {
                        this.unfinished = unfinished;
                        this.joining.extend(joining.iter().cloned());
                        (Some(joining), None)
                    }
                    Err(not) => {
                        this.joining.extend(not.unanswered.iter().cloned());
                        silent.extend(not.unanswered);
                        let failed = match not.why {
                            WhyNot::Changed => Leftover::Changed,
                            WhyNot::Failed { machine, error } => Leftover::Failed {
                                machine,
                                why: plain(&error.to_string()).into(),
                            },
                        };
                        (None, Some(failed))
                    }
                };
                this.leftovers.extend(if silent.is_empty() {
                    failed
                } else {
                    // Nobody knows if it did what it was asked, so nothing
                    // is said to have failed.
                    let silent = silent.into_iter().collect();
                    Some(Leftover::SyncUnfinished { silent, over_with })
                });
                this.finish(cx);
            });
        });
        cx.notify();
    }

    /// Ends a run: every machine is read again, as any may have changed. What
    /// one said before, or is still answering to a question from before,
    /// counts no more.
    fn finish(&mut self, cx: &mut Context<'_, Self>) {
        self.run = None;
        for held in self.connected.values_mut() {
            if held.reach != Reach::NeedsUpdate {
                held.reach = Reach::Loading;
                held.reading = false;
            }
        }
        self.refresh(cx);
        cx.notify();
    }

    /// Reads every machine again. Rho looks at `config.toml` only when asked,
    /// so nobody hears of an edit by hand until then.
    pub(crate) fn refresh(&mut self, cx: &mut Context<'_, Self>) {
        let machines: Vec<MachineId> = self.connected.keys().cloned().collect();
        for machine in &machines {
            self.read(machine, cx);
        }
    }

    /// Whether the person switched the feature on.
    pub(crate) fn is_on(cx: &App) -> bool {
        cx.global::<Settings>().is_on(&SYNC_SETTINGS)
    }

    /// Whether the switch shows on: also while machines of `overview` sync
    /// that another app set up, or haven't said yet if they still do after
    /// the last sync.
    pub(crate) fn shows_on(&self, overview: &Overview, cx: &App) -> bool {
        Self::is_on(cx)
            || !overview.syncing().is_empty()
            || self.joining.iter().any(|id| self.is_unread(id))
    }
}

/// Whether a machine syncs, or may: that isn't known while one connects.
fn may_sync(overview: &Overview) -> bool {
    let mut machines = overview.machines().iter();
    !overview.syncing().is_empty() || machines.any(|held| held.reach == Reach::Loading)
}

/// Whether the setting isn't in use because a machine didn't answer in time:
/// this one, or the one that was to pass it on.
fn awaits_answer(left: &Unfinished) -> bool {
    matches!(
        left.left,
        Left::Refused(Refusal::Failed(DaemonError::NoAnswer)) | Left::Pending(Pending::NotThere)
    )
}

/// Drops the machines that are `done` from what says that nothing was
/// restored on them.
fn forget_lost(leftovers: &mut Vec<Leftover>, done: impl Fn(&MachineId) -> bool) {
    leftovers.retain_mut(|left| match left {
        Leftover::NothingRestored { machines } => {
            machines.retain(|lost| !done(lost));
            !machines.is_empty()
        }
        _ => true,
    });
}

/// Which machines have their previous settings back, if some of those aren't.
/// `overview`, from before the stop, has the settings' labels.
fn partly_restored(
    stopped: &[(MachineId, bool, Result<Stopped, DaemonError>)],
    overview: &Overview,
) -> Option<Leftover> {
    let mut machines = Vec::new();
    let mut except = Vec::new();
    for (machine, undo, stopped) in stopped {
        let (true, Ok(Stopped::Now { kept })) = (*undo, stopped) else {
            continue;
        };
        machines.push(machine.clone());
        let held = overview.machines().iter().find(|held| held.id == *machine);
        let reading = held.and_then(|held| held.reach.reading());
        let label = |key| reading.map(|reading| reading.label(key).into());
        let settings: Vec<SharedString> = kept.iter().filter_map(label).collect();
        if !settings.is_empty() {
            except.push((machine.clone(), settings));
        }
    }
    (!except.is_empty()).then_some(Leftover::PartlyRestored { machines, except })
}

/// Why `machine` isn't done after its answer to what it was `asked`, if it
/// isn't.
fn leftover(
    machine: MachineId,
    asked: Late,
    stopped: Result<Stopped, DaemonError>,
) -> Option<Leftover> {
    match stopped {
        Err(error) if error.lost_answer() => Some(Leftover::NoAnswer {
            machine,
            may_still: Some(asked),
        }),
        // Refused, so it put nothing back, whether or not it syncs.
        Ok(Stopped::Unknown) if asked == Late::Restore => Some(Leftover::StoppedBefore { machine }),
        Ok(Stopped::Unknown) => Some(Leftover::NoAnswer {
            machine,
            may_still: None,
        }),
        Ok(Stopped::Before) => Some(Leftover::StoppedBefore { machine }),
        Ok(Stopped::Now { .. }) => None,
        Err(error) => Some(Leftover::StillSyncing {
            machine,
            why: plain(&error.to_string()).into(),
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
        ..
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
    match left {
        Left::ApprovalRequired => "Approval required".into(),
        Left::Pending(why) | Left::Refused(Refusal::Unusable(why)) => pending_words(why),
        Left::Refused(refusal) => plain(&refusal.to_string()).into(),
    }
}

/// Why a machine doesn't use a shared value yet.
pub(crate) fn pending_words(why: &Pending) -> SharedString {
    match why {
        Pending::NotThere => "Pending".into(),
        Pending::UpdateRequired => "Rho update required".into(),
        Pending::SignInRequired { provider } => format!("Not signed in to {provider}").into(),
        Pending::Refused(why) => why.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A yes counts for a question that says the same or warned needlessly,
    /// never for one that names other machines or warns anew.
    #[test]
    fn a_yes_counts_only_for_the_question_as_it_was_shown() {
        let question = |restores: &[&'static str], keeps: &[&'static str], warns| RestoreQuestion {
            restores: restores
                .iter()
                .map(|name| (MachineId::remote(name), (*name).into()))
                .collect(),
            keeps: keeps.iter().map(|name| (*name).into()).collect(),
            warns,
        };
        let quiet = question(&["node0"], &["lab"], false);
        let warned = question(&["node0"], &["lab"], true);
        assert!(quiet.covers(&quiet) && warned.covers(&warned));
        assert!(warned.covers(&quiet), "warned needlessly");
        assert!(!quiet.covers(&warned), "warns anew");
        for now in [
            question(&["node0", "lab"], &[], false),
            question(&["node0"], &[], false),
            question(&["node0"], &["lab", "mac"], false),
        ] {
            assert!(!warned.covers(&now), "{now:?}");
        }
    }
}
