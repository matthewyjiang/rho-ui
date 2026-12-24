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
        plain, sync, Comparison, Daemons, Left, Machine, NotSynced, Overview, Pending, Reach,
        Reading, Refusal, SharedItem, Standing, Stopped, Trouble, Unfinished,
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
    /// The previous settings are back on `machines`, but for these, by label,
    /// for a reason of [`Stopped::Now`]'s.
    PartlyRestored {
        machines: Vec<MachineId>,
        except: Vec<(MachineId, Vec<SharedString>)>,
    },
    /// Nothing was stopped or put back: these machines, which the person
    /// confirmed, can't get their previous settings back now.
    NothingRestored { machines: Vec<MachineId> },
    /// It had stopped already, so nothing was put back.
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
    busy: bool,
    leftovers: Vec<Leftover>,
    unfinished: Vec<Unfinished>,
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
                busy: false,
                leftovers: Vec::new(),
                unfinished: Vec::new(),
                run: Task::ready(()),
                _subscriptions: [
                    cx.observe(rho_settings, |this: &mut Self, _, cx| this.follow(cx)),
                    // Their names and states show beside their settings.
                    cx.observe(machines, |this: &mut Self, machines, cx| {
                        let list = machines.read(cx);
                        let listed = |id: &MachineId| list.iter().any(|machine| machine.id == *id);
                        forget_lost(&mut this.leftovers, |id| !listed(id));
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
        if self.busy {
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
        held.reading = std::mem::take(&mut held.stale) && !self.busy;
        if self.busy {
            return false;
        }
        // An answer from before the last change would undo it on screen.
        if held.reading && held.reach != Reach::Loading {
            return true;
        }
        held.reach = match read {
            Ok(reading) => {
                self.last.insert(machine.clone(), reading.clone());
                if reading.can_restore() {
                    forget_lost(&mut self.leftovers, |lost| lost == machine);
                }
                Reach::Read(reading)
            }
            Err(error) => Reach::Unreadable(plain(&error.to_string())),
        };
        let again = held.reading;
        if !may_sync(&self.overview(cx)) {
            // Over for good, whatever starts to sync later.
            forget_lost(&mut self.leftovers, |_| true);
        }
        cx.notify();
        again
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
        // Dialed again for as long as its network is gone, it is away.
        let is_gone = machines.said_outage(machine).is_some();
        match machines.status(machine) {
            Some(MachineStatus::Connecting) if is_gone => {
                Reach::Asleep(self.last.get(machine).cloned())
            }
            None | Some(MachineStatus::Connecting | MachineStatus::Ready { .. }) => Reach::Loading,
            Some(MachineStatus::OlderDaemon { .. } | MachineStatus::OlderRho) => Reach::NeedsUpdate,
            Some(_) => Reach::Asleep(self.last.get(machine).cloned()),
        }
    }

    /// Whether machines are being made to sync, or to stop.
    pub(crate) fn is_busy(&self) -> bool {
        self.busy
    }

    /// What isn't done, as `overview` has it: what the last run left, as long
    /// as that holds, and what waits on a machine that syncs.
    pub(crate) fn leftovers(&self, overview: &Overview) -> Vec<Leftover> {
        let still_syncs = |id: &MachineId| {
            let held = overview.machines().iter().find(|held| held.id == *id);
            held.is_none_or(|held| held.reach.reading().is_none_or(Reading::is_syncing))
        };
        let holds = |left: &&Leftover| match left {
            Leftover::StillSyncing { machine, .. } => still_syncs(machine),
            Leftover::NothingRestored { .. } => may_sync(overview),
            _ => true,
        };
        let mut leftovers: Vec<Leftover> = self.leftovers.iter().filter(holds).cloned().collect();
        if !overview.syncing().is_empty() && !self.busy {
            leftovers.extend(not_synced(self.waiting(&overview.without_stopped())));
        }
        leftovers
    }

    /// Forgets what the last run left, once the person turns the switch.
    pub(crate) fn forget_leftovers(&mut self, cx: &mut Context<'_, Self>) {
        self.leftovers.clear();
        cx.notify();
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
                    _ => {
                        let mut last = self.unfinished.iter();
                        last.find(|last| last.machine == held.machine && last.item == row.item)
                            .map(|last| last.left.clone())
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
        if self.busy {
            return None;
        }
        let machines = asked.restores.iter().map(|(id, _)| id.clone());
        let machines: Vec<MachineId> = machines.collect();
        match self.restore_question(cx) {
            Some(now) if asked.covers(&now) => self.stop_all(&machines, cx),
            Some(now) => return Some(now),
            None if may_sync(&self.overview(cx)) => {
                self.leftovers = vec![Leftover::NothingRestored { machines }];
                cx.notify();
            }
            // Another app stopped them all, which the page shows.
            None => {}
        }
        None
    }

    /// Has every machine that syncs stop, as the person confirmed, with the
    /// settings it has.
    pub(crate) fn stop(&mut self, cx: &mut Context<'_, Self>) {
        if !self.busy {
            self.stop_all(&[], cx);
        }
    }

    /// Has every machine that syncs stop: those connected now, and through
    /// them those asleep. Those of `restore` get their previous settings back.
    fn stop_all(&mut self, restore: &[MachineId], cx: &mut Context<'_, Self>) {
        let overview = self.overview(cx);
        let asked: Vec<_> = overview
            .stops(restore)
            .into_iter()
            .filter_map(|(machine, params)| {
                let daemon = self.connected.get(&machine)?.daemon.clone();
                Some((machine, daemon, params))
            })
            .collect();
        let asleep: Vec<MachineId> = overview
            .syncing()
            .into_iter()
            .filter(|syncing| !syncing.awake)
            .filter_map(|syncing| syncing.machine)
            .collect();
        self.busy = true;
        self.leftovers.clear();
        self.unfinished.clear();
        self.run = cx.spawn(async move |this, cx| {
            let stops = asked
                .into_iter()
                .map(|(machine, daemon, params)| async move {
                    let stopped = daemon.stop_sharing(&params).await;
                    (machine, params.undo, stopped)
                });
            let stopped = join_all(stops).await;
            let _ = this.update(cx, |this, cx| {
                let told = |(_, _, stopped): &(_, _, _)| matches!(stopped, Ok(Stopped::Now { .. }));
                if stopped.iter().any(told) {
                    // They stop as they wake, so what they said before is no
                    // part of a later setup.
                    this.last.retain(|machine, _| !asleep.contains(machine));
                }
                this.leftovers.extend(partly_restored(&stopped, &overview));
                for (machine, undo, stopped) in stopped {
                    // One that had stopped already is done, unless it was to
                    // restore too.
                    if undo || stopped != Ok(Stopped::Before) {
                        this.leftovers.extend(leftover(machine, stopped));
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
        if self.busy {
            return;
        }
        let names: Vec<(MachineId, String)> = {
            let list = self.machines.read(cx);
            let name = |id: &MachineId| (id.clone(), list.spoken_label(id));
            machines.iter().map(name).collect()
        };
        let daemons = self.daemons();
        self.busy = true;
        self.leftovers.clear();
        self.unfinished.clear();
        self.run = cx.spawn(async move |this, cx| {
            let synced = sync(&names, &daemons, &agreed).await;
            let _ = this.update(cx, |this, cx| {
                match synced {
                    Ok(unfinished) => this.unfinished = unfinished,
                    Err(NotSynced::Changed) => this.leftovers = vec![Leftover::Changed],
                    Err(NotSynced::Failed { machine, error }) => {
                        let why = plain(&error.to_string()).into();
                        this.leftovers = vec![Leftover::Failed { machine, why }];
                    }
                }
                this.finish(cx);
            });
        });
        cx.notify();
    }

    /// Ends a run: every machine is read again, as any may have changed.
    fn finish(&mut self, cx: &mut Context<'_, Self>) {
        self.busy = false;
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
    /// that another app set up.
    pub(crate) fn shows_on(overview: &Overview, cx: &App) -> bool {
        Self::is_on(cx) || !overview.syncing().is_empty()
    }
}

/// Whether a machine syncs, or may: that isn't known while one connects.
fn may_sync(overview: &Overview) -> bool {
    let mut machines = overview.machines().iter();
    !overview.syncing().is_empty() || machines.any(|held| held.reach == Reach::Loading)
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

/// Why `machine` isn't done after its answer to a stop, if it isn't.
fn leftover(machine: MachineId, stopped: Result<Stopped, DaemonError>) -> Option<Leftover> {
    match stopped {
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
