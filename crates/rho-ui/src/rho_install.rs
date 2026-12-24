//! Installing and updating rho on each machine: whether rho is there and a
//! newer release is out ([`rho_ui_core::RhoInstall::check`]), installing or
//! updating it, and the upgrade its daemon waits to run. [`Installs`] keeps
//! that for every machine; [`Installs::offer`] says what the views offer:
//! installs in the onboarding ([`crate::onboarding`]), the sidebar's footer
//! and Settings › About ([`render_install`]), updates in the Updates dialog
//! ([`crate::updates`]).
//!
//! A machine's daemon updates its rho, from rho 3.11, saying how it goes
//! ([`RhoInstall::update`]); else `rho update` does.
//!
//! A machine reached over its daemon's WebSocket bridge has no `rho` of
//! rho-ui's to run: its daemon checks for a newer rho
//! ([`rho_ui_core::check_through_bridge`]) and updates rho itself
//! ([`rho_ui_core::update_through_bridge`]), which Settings › Machines and
//! the Updates dialog offer. Its check looks the release up on GitHub at
//! each ask, so rho-ui asks when it connects and when the user opens
//! either view ([`Installs::check_bridges`]), never on a timer, and
//! within [`CHECK_EVERY`] of an answer only if the daemon moved. A daemon
//! that refused rho-ui for being older is asked again after a failed
//! lookup: it names no version to keep the failure with.

use std::{collections::BTreeMap, time::Duration};

use futures::channel::mpsc;
use futures::{future::LocalBoxFuture, stream::LocalBoxStream, FutureExt as _, StreamExt as _};
use web_time::Instant;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert, button::Button, clipboard::Clipboard, h_flex, spinner::Spinner, v_flex,
    ActiveTheme as _, IconName, Sizable as _, Size,
};
use gpui_kit::{
    div, AnyElement, App, Context, Div, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
};
use rho_ui_core::{
    platform, DaemonError, DaemonUpdate, PendingUpgrade, RhoCheck, RhoInstall, Update,
};
#[cfg(not(target_family = "wasm"))]
use rho_ui_core::{BridgeTarget, DaemonTarget};

use crate::{
    design::space,
    machines::{MachineId, MachineStatus, Machines},
    workspaces::tilde,
};

/// How long a check that found rho stays fresh. Each check asks GitHub's
/// API once, which allows 60 unauthenticated requests an hour from one
/// address, shared with rho's terminal UI, which asks at every start; one
/// an hour per machine leaves it the rest.
const CHECK_EVERY: Duration = Duration::from_hours(1);

/// What rho-ui changes about a machine's rho.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Install,
    Update,
}

/// What is known of one machine's rho.
#[derive(Clone, Debug, PartialEq, Eq)]
enum State {
    /// A check is under way, after `last`, none for the first: what that
    /// found holds until this one ends.
    Checking { last: Option<Box<State>> },
    /// What the last check found, and when.
    Checked { check: RhoCheck, at: Instant },
    /// The check failed, as when ssh can't reach the machine, which its
    /// connection says too; why, in the script's or ssh's words.
    CheckFailed(SharedString),
    /// `Change` is under way.
    Changing(Change),
    /// `change` failed; why, in rho's, the script's or ssh's words.
    Failed { change: Change, why: SharedString },
}

/// What the views offer to do about a machine's rho.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Offer {
    /// rho isn't there: install it.
    Install,
    /// `Change` is under way.
    Changing(Change),
    /// Installing or updating failed: try again.
    Failed { change: Change, why: SharedString },
    /// Rho `latest` is out: update.
    Update { latest: SharedString },
    /// A newer rho is out, and `command` installs it in a terminal.
    InTerminal {
        latest: SharedString,
        command: SharedString,
    },
    /// The daemon runs once `waiting_for` things end, or now on request.
    Restart {
        version: SharedString,
        waiting_for: u64,
    },
}

impl Offer {
    /// Whether it is about installing rho, which isn't an update: the
    /// machine has no rho to connect to, so its connection's failure says
    /// nothing more.
    pub(crate) fn installs(&self) -> bool {
        matches!(
            self,
            Self::Install
                | Self::Changing(Change::Install)
                | Self::Failed {
                    change: Change::Install,
                    ..
                }
        )
    }
}

/// Asked of [`crate::app::RhoApp`], which holds each machine's connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum InstallsEvent {
    /// rho was installed on the machine: connect to it again.
    Installed(MachineId),
    /// rho was updated under the machine's daemon, which may restart in
    /// place, or stop for the next client to start the new rho, if it
    /// hasn't while rho updated ([`Installs::updating`]); with what the
    /// daemon said it waits for first, if it ran the update.
    Updated(MachineId, Option<PendingUpgrade>),
}

/// How a daemon's update of rho is coming along.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Progress {
    /// The updater's newest line.
    Said(SharedString),
    /// Rho `version` is installed, and the daemon, which refused rho-ui
    /// for being older, restarts onto it once `waiting_for` things end.
    Restarts {
        version: SharedString,
        waiting_for: u64,
    },
}

impl From<rho_ui_core::UpdateProgress> for Progress {
    fn from(progress: rho_ui_core::UpdateProgress) -> Self {
        match progress {
            rho_ui_core::UpdateProgress::Said(line) => Self::Said(line.into()),
            rho_ui_core::UpdateProgress::Restarts { to, waiting_for } => Self::Restarts {
                version: to.into(),
                waiting_for,
            },
        }
    }
}

/// What a change did.
struct Changed {
    /// Whether rho there changed, which its daemon moves onto.
    moved: bool,
    /// What is now known of rho there, when the change said; else a check
    /// finds out.
    check: Option<RhoCheck>,
    /// What the daemon said it waits for before it moves.
    waits: Option<PendingUpgrade>,
}

impl Changed {
    /// A change that installed rho, saying nothing more.
    const MOVED: Self = Self {
        moved: true,
        check: None,
        waits: None,
    };

    /// What an update through a daemon did, which it says.
    fn by_daemon(update: &DaemonUpdate) -> Self {
        let waits = match update {
            DaemonUpdate::Installed { to, waiting_for } if *waiting_for > 0 => {
                Some(PendingUpgrade {
                    version: to.clone(),
                    waiting_for: *waiting_for,
                })
            }
            _ => None,
        };
        Self {
            moved: matches!(update, DaemonUpdate::Installed { .. }),
            check: Some(update.check()),
            waits,
        }
    }
}

/// Every machine's rho, apart from its daemon.
pub(crate) struct Installs {
    machines: Entity<Machines>,
    states: BTreeMap<MachineId, State>,
    /// The upgrade each connected daemon waits to run.
    upgrades: BTreeMap<MachineId, PendingUpgrade>,
    /// The newest line the updater printed, while a daemon updates rho.
    progress: BTreeMap<MachineId, Progress>,
    /// Each machine's check or change under way; replacing one drops it.
    tasks: BTreeMap<MachineId, Task<()>>,
}

impl EventEmitter<InstallsEvent> for Installs {}

impl Installs {
    pub(crate) fn new(machines: Entity<Machines>) -> Self {
        Self {
            machines,
            states: BTreeMap::new(),
            upgrades: BTreeMap::new(),
            progress: BTreeMap::new(),
            tasks: BTreeMap::new(),
        }
    }

    /// Whether rho-ui updates `machine`'s rho through its daemon, over its
    /// bridge: once one there said it does, or refused rho-ui for being
    /// older, which a daemon from rho 3.11 on still serves an update for.
    pub(crate) fn updates_through_daemon(&self, machine: &MachineId, cx: &App) -> bool {
        self.bridge(machine, cx).is_some()
            && matches!(
                self.machines.read(cx).status(machine),
                Some(
                    MachineStatus::Ready {
                        updates_rho: true,
                        ..
                    } | MachineStatus::OlderDaemon { .. }
                        | MachineStatus::OlderRho
                )
            )
    }

    /// Whether to offer updating `machine`'s rho through its daemon: it
    /// can, and no check found the newest rho there, or one that needs a
    /// terminal, or failed: the update would fail as the check did.
    pub(crate) fn offers_daemon_update(&self, machine: &MachineId, cx: &App) -> bool {
        let found = matches!(
            self.found(machine),
            Some((_, Update::UpToDate | Update::InTerminal { .. }))
        );
        !found && self.check_failure(machine).is_none() && self.updates_through_daemon(machine, cx)
    }

    /// Checks the rho of each machine rho-ui updates through its daemon,
    /// unless a check is fresh, or its update failed, which stays until
    /// tried again: when the user opens a view that offers its update.
    pub(crate) fn check_bridges(&mut self, cx: &mut Context<'_, Self>) {
        let machines = self.machines.read(cx);
        let machines: Vec<(MachineId, Option<SharedString>)> = machines
            .iter()
            .filter(|machine| {
                !matches!(self.states.get(&machine.id), Some(State::Failed { .. }))
                    && self.updates_through_daemon(&machine.id, cx)
            })
            .map(|machine| {
                let running = match machines.status(&machine.id) {
                    Some(MachineStatus::Ready { version, .. }) => Some(version.clone()),
                    _ => None,
                };
                (machine.id.clone(), running)
            })
            .collect();
        for (machine, running) in machines {
            self.check(&machine, running.as_deref(), cx);
        }
    }

    /// The newest line the updater printed, while `machine`'s daemon
    /// updates rho.
    pub(crate) fn progress(&self, machine: &MachineId) -> Option<&Progress> {
        self.progress.get(machine)
    }

    /// What to offer for `machine`'s rho, if anything. A change under way
    /// or failed comes first, then an upgrade the daemon waits to run,
    /// which an update offer would only repeat. A machine whose daemon
    /// answers has rho, wherever the check looked, so it is never offered
    /// an install.
    pub(crate) fn offer(&self, machine: &MachineId, cx: &App) -> Option<Offer> {
        offer(
            self.states.get(machine),
            self.upgrades.get(machine),
            self.machines.read(cx).status(machine),
        )
    }

    /// Forgets `machine`, gone from the settings, and stops its check or
    /// change.
    pub(crate) fn forget(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let known = self.states.remove(machine).is_some();
        self.upgrades.remove(machine);
        self.progress.remove(machine);
        self.tasks.remove(machine);
        if known {
            cx.notify();
        }
    }

    /// The machines offered rho's install: without it, installing it, or
    /// after an install failed.
    pub(crate) fn offered_installs(&self, cx: &App) -> Vec<MachineId> {
        self.states
            .keys()
            .filter(|machine| {
                self.offer(machine, cx)
                    .is_some_and(|offer| offer.installs())
            })
            .cloned()
            .collect()
    }

    /// Whether rho-ui is updating `machine`'s rho. Its daemon may restart
    /// before the update ends: `rho update` waits for a daemon with nothing
    /// in progress to run the new program. One installed to another path
    /// (mise, Scoop) stops it instead, or from rho 3.8 replaces it, for the
    /// next client to start. On Windows rho moves the program the daemon
    /// runs aside to update it, from rho 3.10, and the daemon restarts as
    /// on Unix.
    pub(crate) fn updating(&self, machine: &MachineId) -> bool {
        self.states.get(machine) == Some(&State::Changing(Change::Update))
    }

    /// Whether rho-ui is installing or updating `machine`'s rho. One
    /// installed, whose daemon only waits for its tasks to end, is neither:
    /// that can take hours, and goes on without rho-ui.
    pub(crate) fn is_changing(&self, machine: &MachineId) -> bool {
        matches!(self.states.get(machine), Some(State::Changing(_)))
            && !matches!(self.progress(machine), Some(Progress::Restarts { .. }))
    }

    /// Whether rho-ui is installing or updating some machine's rho.
    pub(crate) fn any_changing(&self) -> bool {
        self.states.keys().any(|machine| self.is_changing(machine))
    }

    /// Whether a check of `machine`'s rho is under way.
    pub(crate) fn checking(&self, machine: &MachineId) -> bool {
        matches!(self.states.get(machine), Some(State::Checking { .. }))
    }

    /// Why the last check of `machine`'s rho couldn't tell whether a newer
    /// one is out, in rho's, the script's or ssh's words: also while
    /// another check is under way.
    pub(crate) fn check_failure(&self, machine: &MachineId) -> Option<&str> {
        match self.last(machine)? {
            State::CheckFailed(why) => Some(why),
            State::Checked {
                check:
                    RhoCheck::Installed {
                        update: Update::Unknown(why),
                        ..
                    },
                ..
            } => Some(why),
            _ => None,
        }
    }

    /// Whether the first check of `machine`'s rho is under way, so nothing
    /// is known of it yet.
    pub(crate) fn checking_first(&self, machine: &MachineId) -> bool {
        matches!(
            self.states.get(machine),
            Some(State::Checking { last: None })
        )
    }

    /// What is known of `machine`'s rho but for a check under way.
    fn last(&self, machine: &MachineId) -> Option<&State> {
        match self.states.get(machine)? {
            State::Checking { last } => last.as_deref(),
            state => Some(state),
        }
    }

    /// The rho installed on `machine` and what its update is, as the last
    /// check that ended found.
    fn found(&self, machine: &MachineId) -> Option<(&str, &Update)> {
        match self.last(machine)? {
            State::Checked {
                check: RhoCheck::Installed { current, update },
                ..
            } => Some((current, update)),
            _ => None,
        }
    }

    /// The version of the rho installed on `machine`, once a check found it.
    pub(crate) fn installed(&self, machine: &MachineId) -> Option<&str> {
        self.found(machine).map(|(current, _)| current)
    }

    /// The newest rho out for `machine`, once a check there told:
    /// the one installed if no newer one is out.
    pub(crate) fn newest(&self, machine: &MachineId) -> Option<&str> {
        let (current, update) = self.found(machine)?;
        match update {
            Update::UpToDate => Some(current),
            Update::Available { latest } | Update::InTerminal { latest, .. } => Some(latest),
            Update::Unknown(_) | Update::CantCheck => None,
        }
    }

    /// The rho installed on `machine`, once a check found it, if its
    /// daemon runs another version, `running`: what a restart of the daemon
    /// would run instead. A restart into the same version changes nothing.
    pub(crate) fn restart_runs(&self, machine: &MachineId, running: &str) -> Option<&str> {
        self.installed(machine)
            .filter(|installed| *installed != running)
    }

    /// Checks `machine`'s rho unless a check or change is under way, or a
    /// check that found rho is fresh (see [`is_fresh`]). `running` is the
    /// version its daemon runs, once one answers.
    pub(crate) fn check(
        &mut self,
        machine: &MachineId,
        running: Option<&str>,
        cx: &mut Context<'_, Self>,
    ) {
        if !is_fresh(self.states.get(machine), running) {
            self.run_check(machine, cx);
        }
    }

    /// Checks `machine`'s rho again after a check failed, unless one is
    /// under way: when the user asks.
    pub(crate) fn retry_check(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        if self.check_failure(machine).is_some() && !self.checking(machine) {
            self.run_check(machine, cx);
        }
    }

    /// Installs rho on `machine`, then connects to it again.
    pub(crate) fn install(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.change(machine, Change::Install, cx);
    }

    /// Updates `machine`'s rho; its daemon upgrades in place once nothing
    /// would be cut short.
    pub(crate) fn update(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.change(machine, Change::Update, cx);
    }

    /// Records the upgrade `machine`'s daemon waits to run, from its
    /// status; `None` for none, or once it isn't connected.
    pub(crate) fn set_upgrade(
        &mut self,
        machine: &MachineId,
        upgrade: Option<PendingUpgrade>,
        cx: &mut Context<'_, Self>,
    ) {
        let changed = match upgrade {
            Some(upgrade) => {
                self.upgrades.insert(machine.clone(), upgrade.clone()) != Some(upgrade)
            }
            None => self.upgrades.remove(machine).is_some(),
        };
        if changed {
            cx.notify();
        }
    }

    /// Where installing rho on `machine` puts it, to show; `None` for a
    /// `rho-ui serve` machine's, which its server decides.
    pub(crate) fn install_dir(&self, machine: &MachineId, cx: &App) -> Option<String> {
        let dir = self.rho(machine, cx)?.install_dir()?;
        Some(if machine.is_local() {
            tilde(&dir, platform::home_dir().as_deref())
        } else {
            dir.display().to_string()
        })
    }

    /// `machine`'s `rho`, as the settings name it.
    fn rho(&self, machine: &MachineId, cx: &App) -> Option<RhoInstall> {
        let machines = self.machines.read(cx);
        machines.get(machine).and_then(|known| known.rho.clone())
    }

    /// `machine`'s bridge, if it is reached over one.
    #[cfg(not(target_family = "wasm"))]
    fn bridge(&self, machine: &MachineId, cx: &App) -> Option<BridgeTarget> {
        match &self.machines.read(cx).get(machine)?.target {
            DaemonTarget::Bridge(target) => Some(target.clone()),
            _ => None,
        }
    }

    /// A browser reaches no machine over its bridge.
    #[cfg(target_family = "wasm")]
    #[expect(clippy::unused_self, reason = "as the desktop app's")]
    fn bridge(&self, _: &MachineId, _: &App) -> Option<()> {
        None
    }

    /// Checks `machine`'s rho with its `rho`, or through its daemon, over
    /// its bridge. A machine checked by neither, as one whose daemon is
    /// too old to tell, keeps nothing a check found: what its last update
    /// found, or why it failed, goes once it is stale.
    fn run_check(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let check: LocalBoxFuture<'static, Result<Option<RhoCheck>, DaemonError>> =
            match (self.rho(machine, cx), self.bridge(machine, cx)) {
                (Some(rho), _) => async move { rho.check().await.map(Some) }.boxed_local(),
                #[cfg(not(target_family = "wasm"))]
                (None, Some(bridge)) if self.updates_through_daemon(machine, cx) => {
                    rho_ui_core::check_through_bridge(bridge).boxed_local()
                }
                _ => {
                    if self.states.remove(machine).is_some() {
                        cx.notify();
                    }
                    return;
                }
            };
        // What was found before a change says nothing of the rho it left.
        let last = self
            .states
            .remove(machine)
            .filter(|state| !matches!(state, State::Changing(_)))
            .map(Box::new);
        self.states
            .insert(machine.clone(), State::Checking { last });
        cx.notify();
        let id = machine.clone();
        let task = cx.spawn(async move |this, cx| {
            let checked = check.await;
            let _ = this.update(cx, |this, cx| {
                this.tasks.remove(&id);
                match checked {
                    Ok(Some(check)) => {
                        let at = Instant::now();
                        this.states.insert(id, State::Checked { check, at });
                    }
                    // Its daemon can't tell.
                    Ok(None) => {
                        this.states.remove(&id);
                    }
                    Err(error) => {
                        let why = error.to_string().into();
                        this.states.insert(id, State::CheckFailed(why));
                    }
                }
                cx.notify();
            });
        });
        self.tasks.insert(machine.clone(), task);
    }

    /// Makes `change` on `machine` with its `rho`, or, for an update over
    /// its bridge, through its daemon. An update's output shows as it comes.
    fn change(&mut self, machine: &MachineId, change: Change, cx: &mut Context<'_, Self>) {
        let (sender, said) = mpsc::unbounded();
        let run: LocalBoxFuture<'static, Result<Changed, DaemonError>> =
            match (change, self.rho(machine, cx), self.bridge(machine, cx)) {
                (Change::Install, Some(rho), _) => {
                    async move { rho.install().await.map(|()| Changed::MOVED) }.boxed_local()
                }
                (Change::Update, Some(rho), _) => async move {
                    let update = rho.update(sender).await?;
                    Ok(update.as_ref().map_or(Changed::MOVED, Changed::by_daemon))
                }
                .boxed_local(),
                #[cfg(not(target_family = "wasm"))]
                (Change::Update, None, Some(bridge)) => async move {
                    let update = rho_ui_core::update_through_bridge(bridge, sender).await?;
                    Ok(Changed::by_daemon(&update))
                }
                .boxed_local(),
                _ => return,
            };
        let said = said.map(Progress::from).boxed_local();
        self.change_with(machine, change, run, said, cx);
    }

    /// Makes `change` on `machine` by `run`, unless one is under way there:
    /// the onboarding and the sidebar both offer an install. Each line
    /// `said` brings is the change's progress.
    fn change_with(
        &mut self,
        machine: &MachineId,
        change: Change,
        run: impl std::future::Future<Output = Result<Changed, DaemonError>> + 'static,
        mut said: LocalBoxStream<'static, Progress>,
        cx: &mut Context<'_, Self>,
    ) {
        if matches!(self.states.get(machine), Some(State::Changing(_))) {
            return;
        }
        self.states.insert(machine.clone(), State::Changing(change));
        self.progress.remove(machine);
        cx.notify();
        let id = machine.clone();
        let task = cx.spawn(async move |this, cx| {
            let follow = {
                let (this, mut cx, id) = (this.clone(), cx.clone(), id.clone());
                async move {
                    while let Some(progress) = said.next().await {
                        let _ = this.update(&mut cx, |this, cx| {
                            this.progress.insert(id.clone(), progress);
                            cx.notify();
                        });
                    }
                }
            };
            let (changed, ()) = futures::join!(run, follow);
            let _ = this.update(cx, |this, cx| this.changed(&id, change, changed, cx));
        });
        self.tasks.insert(machine.clone(), task);
    }

    /// Installs rho on `machine` by `run` in place of rho's installer,
    /// which a test can't run: it downloads rho.
    #[cfg(test)]
    pub(crate) fn install_with(
        &mut self,
        machine: &MachineId,
        run: impl std::future::Future<Output = Result<(), DaemonError>> + 'static,
        cx: &mut Context<'_, Self>,
    ) {
        let run = async move { run.await.map(|()| Changed::MOVED) };
        let said = futures::stream::empty().boxed_local();
        self.change_with(machine, Change::Install, run, said, cx);
    }

    /// `change` on `machine` ended. What is installed may have changed, so
    /// a check follows a success, unless the change said what it found.
    fn changed(
        &mut self,
        machine: &MachineId,
        change: Change,
        changed: Result<Changed, DaemonError>,
        cx: &mut Context<'_, Self>,
    ) {
        self.tasks.remove(machine);
        self.progress.remove(machine);
        match changed {
            Ok(Changed {
                moved,
                check,
                waits,
            }) => {
                let found = check.is_some();
                if let Some(check) = check {
                    let at = Instant::now();
                    self.states
                        .insert(machine.clone(), State::Checked { check, at });
                    cx.notify();
                }
                if moved {
                    cx.emit(match change {
                        Change::Install => InstallsEvent::Installed(machine.clone()),
                        Change::Update => InstallsEvent::Updated(machine.clone(), waits),
                    });
                }
                if !found {
                    self.run_check(machine, cx);
                }
            }
            Err(error) => {
                let why = error.to_string().into();
                self.states
                    .insert(machine.clone(), State::Failed { change, why });
                cx.notify();
            }
        }
    }
}

/// Whether `state` needs no new check: one or a change is under way, or a
/// check found rho within [`CHECK_EVERY`] and the daemon, if `running`,
/// runs the version it found. A daemon on another version means rho
/// changed since, as when the user updated it in a terminal.
fn is_fresh(state: Option<&State>, running: Option<&str>) -> bool {
    match state {
        Some(State::Checking { .. } | State::Changing(_)) => true,
        Some(State::Checked {
            check: RhoCheck::Installed { current, .. },
            at,
        }) => at.elapsed() < CHECK_EVERY && running.is_none_or(|running| running == current),
        _ => false,
    }
}

/// What to offer, from what is known of a machine's rho, the upgrade its
/// daemon waits to run, and how its connection is doing.
fn offer(
    state: Option<&State>,
    upgrade: Option<&PendingUpgrade>,
    status: Option<&MachineStatus>,
) -> Option<Offer> {
    match state {
        Some(State::Changing(change)) => return Some(Offer::Changing(*change)),
        Some(State::Failed { change, why }) => {
            return Some(Offer::Failed {
                change: *change,
                why: why.clone(),
            });
        }
        _ => {}
    }
    if let Some(upgrade) = upgrade {
        return Some(Offer::Restart {
            version: upgrade.version.clone().into(),
            waiting_for: upgrade.waiting_for,
        });
    }
    let Some(State::Checked { check, .. }) = state else {
        return None;
    };
    match check {
        // A daemon answers, so rho is there, where the check didn't look:
        // a `PATH` only a login shell sets, say.
        RhoCheck::Missing if matches!(status, Some(MachineStatus::Ready { .. })) => None,
        RhoCheck::Missing => Some(Offer::Install),
        RhoCheck::Installed { update, .. } => match update {
            Update::Available { latest } => Some(Offer::Update {
                latest: latest.clone().into(),
            }),
            Update::InTerminal { latest, command } => Some(Offer::InTerminal {
                latest: latest.clone().into(),
                command: command.clone().into(),
            }),
            // A check that failed says so: `Installs::check_failure`.
            Update::UpToDate | Update::Unknown(_) | Update::CantCheck => None,
        },
    }
}

/// What an install `offer` says, and the button that acts on it, for
/// `machine`, named `tag` where machines need telling apart, as are its
/// buttons' accessible names: the sidebar's footer and the About page draw
/// it, its controls `size` and its text the size where it's drawn. `None`
/// for an update, which the Updates dialog shows.
pub(crate) fn render_install(
    installs: &Entity<Installs>,
    machine: &MachineId,
    tag: Option<&str>,
    offer: &Offer,
    size: Size,
    cx: &App,
) -> Option<AnyElement> {
    let muted = cx.theme().muted_foreground;
    // " on box", or nothing with no tag.
    let on = tag.map_or_default(|tag| format!(" on {tag}"));
    let line = |text: String| div().text_color(muted).child(text);
    let named = |label: &str| control_name(installs, machine, tag, label, cx);
    let button = |action: &str, label: &'static str| {
        Button::new(SharedString::from(format!("{action}-rho-{machine}")))
            .outline()
            .with_size(size)
            .label(label)
            .accessibility_label(named(label))
    };
    let install = {
        let (installs, machine) = (installs.clone(), machine.clone());
        move |_: &gpui_kit::ClickEvent, _: &mut gpui_kit::Window, cx: &mut App| {
            installs.update(cx, |installs, cx| installs.install(&machine, cx));
        }
    };
    let shown = match offer {
        Offer::Install => h_flex()
            .gap(space::SIBLING)
            .justify_between()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(line(format!("Rho isn't installed{on}"))),
            )
            .child(
                button("install", "Install")
                    .icon(IconName::ArrowDown)
                    .on_click(install),
            )
            .into_any_element(),
        Offer::Changing(Change::Install) => h_flex()
            .gap(space::PART)
            .child(Spinner::new().with_size(size))
            .child(line(format!("Installing Rho{on}…")))
            .into_any_element(),
        Offer::Failed {
            change: Change::Install,
            why,
        } => v_flex()
            .gap(space::PART)
            .child(
                div()
                    .id(SharedString::from(format!("rho-failed-notice-{machine}")))
                    .test_support()
                    .child(
                        Alert::error(
                            SharedString::from(format!("rho-failed-{machine}")),
                            last_lines(why),
                        )
                        .title(format!("Couldn't install Rho{on}"))
                        .small(),
                    ),
            )
            .child(
                h_flex().justify_end().child(
                    button("retry", "Retry")
                        .icon(IconName::RotateCw)
                        .on_click(install),
                ),
            )
            .into_any_element(),
        _ => return None,
    };
    Some(shown)
}

/// The accessible name of `label`, a control of `machine`'s offer: by
/// [`Machines::control_name`] where `tag` tells machines apart, else the
/// label alone.
fn control_name(
    installs: &Entity<Installs>,
    machine: &MachineId,
    tag: Option<&str>,
    label: &str,
    cx: &App,
) -> SharedString {
    match tag {
        Some(_) => installs
            .read(cx)
            .machines
            .read(cx)
            .control_name(label, machine),
        None => label.to_owned().into(),
    }
}

/// What rho puts before the reason a check failed: `rho update --check`,
/// and its daemon, which before rho 3.32 puts its own first.
const CHECK_FAILED: [&str; 2] = [
    "could not check for a rho update: ",
    "could not check the latest rho release: ",
];

/// Why a check for a newer rho on the machine labelled `label` failed, from
/// `why`, in a sentence that says what to do. Rho from 3.32 says it so
/// itself. An older one names an HTTP error, whose 403 is most often
/// GitHub's limit, but may be a proxy's.
fn check_failed_text(why: &str, label: &str) -> SharedString {
    let why = CHECK_FAILED
        .iter()
        .fold(why, |why, lead| why.strip_prefix(lead).unwrap_or(why));
    if why.trim().is_empty() {
        // As when it was killed.
        "The check stopped without saying why.".into()
    } else if why.starts_with("HTTP status client error (429") {
        "GitHub allows no more requests from this network for now. Try again later.".into()
    } else if why.starts_with("HTTP status client error (403") {
        "GitHub refused the check. It allows 60 an hour from one network, so try again later."
            .into()
    } else if why.starts_with("error sending request") {
        format!("Can't reach GitHub from {label}.").into()
    } else if why.ends_with(char::is_alphanumeric) {
        format!("{}.", last_lines(why)).into()
    } else {
        last_lines(why)
    }
}

/// That the check for a newer rho on `machine`, labelled `label`, failed
/// `why`, with Retry, named `retry` for assistive technology.
pub(crate) fn render_check_failed(
    installs: &Entity<Installs>,
    machine: &MachineId,
    label: &str,
    why: &str,
    retry: SharedString,
    cx: &App,
) -> Div {
    let checking = installs.read(cx).checking(machine);
    let (installs, machine) = (installs.clone(), machine.clone());
    h_flex()
        .gap(space::SIBLING)
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(check_failed_text(why, label)),
        )
        .child(
            Button::new(SharedString::from(format!("retry-check-{machine}")))
                .outline()
                .small()
                .flex_shrink_0()
                .icon(IconName::RotateCw)
                .label("Retry")
                .accessibility_label(retry)
                .loading(checking)
                .on_click(move |_, _, cx| {
                    installs.update(cx, |installs, cx| installs.retry_check(&machine, cx));
                }),
        )
}

/// The newest line an update of `machine`'s rho `said`, on one line, among
/// what `place` names.
pub(crate) fn render_said(
    place: &str,
    machine: &MachineId,
    said: &SharedString,
    cx: &App,
) -> impl IntoElement + use<> {
    div()
        .id(SharedString::from(format!("{place}-progress-{machine}")))
        .test_support()
        .aria_label(said.clone())
        .w_full()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .font_family(cx.theme().mono_font_family.clone())
        .truncate()
        .child(said.clone())
}

/// That `command` updates rho on `machine` in a terminal there, with Copy,
/// named `copy` for assistive technology.
pub(crate) fn render_by_hand(
    machine: &MachineId,
    command: &SharedString,
    copy: SharedString,
    cx: &App,
) -> Div {
    v_flex()
        .gap(space::PART)
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child("Update it in a terminal there:")
        .child(render_command(machine, command, copy, cx))
}

/// `command`, which updates rho in a terminal, with a button to copy it,
/// named `copy` for assistive technology.
fn render_command(
    machine: &MachineId,
    command: &SharedString,
    copy: SharedString,
    cx: &App,
) -> impl IntoElement {
    h_flex()
        .gap_1()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .font_family(cx.theme().mono_font_family.clone())
                .child(command.clone()),
        )
        .child(
            Clipboard::new(SharedString::from(format!("copy-rho-update-{machine}")))
                .value(command.clone())
                .tooltip("Copy")
                .accessibility_label(copy),
        )
}

/// The last lines of a long error, as an install script's output is: the
/// part that says what went wrong.
pub(crate) fn last_lines(why: &str) -> SharedString {
    /// About as many as a small alert shows before it grows tall.
    const SHOWN: usize = 6;
    let lines: Vec<&str> = why.trim().lines().collect();
    lines[lines.len().saturating_sub(SHOWN)..].join("\n").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The limit is claimed only where rho's words show it. A sentence of
    /// rho's own, from 3.32 on, shows as it is, whether its program or its
    /// daemon said it.
    #[test]
    fn a_failed_check_says_only_what_rho_told() {
        let [program, daemon] = ["", CHECK_FAILED[0]].map(|lead| {
            move |why: &str| check_failed_text(&format!("{lead}{}{why}", CHECK_FAILED[1]), "box")
        });
        let http = |status: &str| {
            format!("HTTP status client error ({status}) for url (https://api.github.com/)")
        };
        let [limit, refused] = ["429 Too Many Requests", "403 Forbidden"].map(http);
        assert_ne!(program(&limit), program(&refused), "a 403 may be a proxy's");
        assert_eq!(program(&refused), daemon(&refused));
        assert!(!program(&refused).contains("HTTP"));
        let own = "GitHub's hourly limit for this network address is used up. Try again after \
                   13:13 (UTC-08:00)";
        assert_eq!(check_failed_text(own, "box"), own);
        assert_eq!(
            check_failed_text(&format!("{}{own}", CHECK_FAILED[0]), "box"),
            own
        );
        assert_eq!(program(own), own);
        assert!(!check_failed_text("", "box").is_empty(), "it was killed");
    }

    /// A recent check goes stale once the daemon runs another version than
    /// it found, as after an update in a terminal; else it holds.
    #[test]
    fn a_daemon_on_another_version_makes_the_check_stale() {
        let checked = State::Checked {
            check: RhoCheck::Installed {
                current: "3.2.0".to_owned(),
                update: Update::InTerminal {
                    latest: "3.3.0".to_owned(),
                    command: "rho update".to_owned(),
                },
            },
            at: Instant::now(),
        };
        assert!(is_fresh(Some(&checked), None));
        assert!(is_fresh(Some(&checked), Some("3.2.0")));
        assert!(!is_fresh(Some(&checked), Some("3.3.0")));
    }

    /// A change under way or failed shows over everything; a pending
    /// upgrade over an update the check found; then what the check found,
    /// but never an install to a machine whose daemon answers.
    #[test]
    fn the_offer_follows_the_most_pressing_state() {
        let checked = |check| State::Checked {
            check,
            at: Instant::now(),
        };
        let installed = |update| {
            checked(RhoCheck::Installed {
                current: "3.1.0".to_owned(),
                update,
            })
        };
        let available = installed(Update::Available {
            latest: "3.2.0".to_owned(),
        });
        let upgrade = PendingUpgrade {
            version: "3.2.0".to_owned(),
            waiting_for: 2,
        };
        let restart = Offer::Restart {
            version: "3.2.0".into(),
            waiting_for: 2,
        };
        let cases = [
            (None, None, None),
            (Some(State::Checking { last: None }), None, None),
            (
                Some(State::Checking { last: None }),
                Some(&upgrade),
                Some(restart.clone()),
            ),
            (
                Some(State::Changing(Change::Update)),
                Some(&upgrade),
                Some(Offer::Changing(Change::Update)),
            ),
            (
                Some(State::Failed {
                    change: Change::Install,
                    why: "boom".into(),
                }),
                None,
                Some(Offer::Failed {
                    change: Change::Install,
                    why: "boom".into(),
                }),
            ),
            (Some(State::CheckFailed("unreachable".into())), None, None),
            (Some(available.clone()), Some(&upgrade), Some(restart)),
            (
                Some(available),
                None,
                Some(Offer::Update {
                    latest: "3.2.0".into(),
                }),
            ),
            (Some(checked(RhoCheck::Missing)), None, None),
            (Some(installed(Update::UpToDate)), None, None),
        ];
        let ready = MachineStatus::Ready {
            version: "3.1.0".into(),
            pid: 7,
            fit: crate::machines::Fit::Fits,
            serves: crate::machines::Serves::Host,
            updates_rho: true,
        };
        for (state, upgrade, want) in cases {
            assert_eq!(
                offer(state.as_ref(), upgrade, Some(&ready)),
                want,
                "connected, state {state:?}, upgrade {upgrade:?}"
            );
        }
        let failed = MachineStatus::Failed("no program rho".into());
        assert_eq!(
            offer(Some(&checked(RhoCheck::Missing)), None, Some(&failed)),
            Some(Offer::Install),
            "only a machine that can't connect is offered rho"
        );
    }
}
