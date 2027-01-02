//! Switching Rho UI and each machine's Rho between Stable and the 4.0 beta,
//! in the Updates dialog: what it would do to each ([`Switch`]), then a run
//! that does it ([`Updates::switch`]). Each keeps its own choice, and only what
//! the run takes changes it. A machine is asked and switched through its
//! daemon, also one whose newer Rho refuses this Rho UI, as after Rho UI
//! went back to Stable alone.

use std::collections::{BTreeMap, BTreeSet};

use futures::{future::LocalBoxFuture, FutureExt as _};
use gpui_kit::{App, Context, Entity, SharedString, Task};
use rho_ui_core::{DaemonError, NewerRelease, ReleaseChannel, RhoSwitch, Update};

use super::{dialog::UpdatesDialog, Item, Row, RowState, Run, Stage, Updates};
use crate::{
    machines::{MachineId, MachineStatus},
    rho_install::Offer,
    settings::Settings,
};

/// How a row stands in a switch of releases that installs nothing there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SwitchState {
    /// What it would do is being looked up.
    Checking,
    /// These releases have nothing newer: a switch saves the choice alone.
    NothingNewer(ReleaseChannel),
    /// Rho there is from before the choice.
    TooOld,
    /// Rho was installed with this package manager, which has only Stable.
    OnlyStable(&'static str),
    /// The lookup failed; why.
    CheckFailed(SharedString),
}

/// What a lookup found: the row, and the release Rho UI would install.
type Found = (Row, Option<NewerRelease>);

/// The switch the dialog asks about.
pub(super) struct Switch {
    pub(super) to: ReleaseChannel,
    pub(super) rows: Vec<Row>,
    /// The release Rho UI would install.
    app: Option<NewerRelease>,
    pub(super) left_out: BTreeSet<Item>,
    checks: BTreeMap<Item, Task<()>>,
}

impl Switch {
    /// A switch of everything to `to`, asking each what it would do. Leaves
    /// out machines without Rho, and a rho-ui that doesn't update itself.
    pub(super) fn new(
        to: ReleaseChannel,
        updates: &Entity<Updates>,
        cx: &mut Context<'_, UpdatesDialog>,
    ) -> Self {
        let read = updates.read(cx);
        let (machines, installs) = (read.machines.read(cx), read.installs.read(cx));
        let app = read.chooses(cx).then_some(Item::App);
        let has_rho = |id: &MachineId| {
            let offer = installs.offer(id, cx);
            !offer.as_ref().is_some_and(Offer::installs)
        };
        let ids = machines.iter().map(|machine| machine.id.clone());
        let mut rows: Vec<Row> = app
            .into_iter()
            .chain(ids.filter(has_rho).map(Item::Rho))
            .map(|item| {
                let state = match &item {
                    Item::Rho(id)
                        if let Some(MachineStatus::Offline(_) | MachineStatus::Failed(_)) =
                            machines.status(id) =>
                    {
                        RowState::Unreachable
                    }
                    _ => RowState::Switch(SwitchState::Checking),
                };
                row(item, state)
            })
            .collect();
        rows.sort_by_key(|row| row.state == RowState::Unreachable);
        let mut this = Self {
            to,
            rows,
            app: None,
            left_out: BTreeSet::new(),
            checks: BTreeMap::new(),
        };
        for row in this.rows.clone() {
            if row.state != RowState::Unreachable {
                this.check(row.item, updates, cx);
            }
        }
        this
    }

    /// Looks up what switching `item` would do.
    pub(super) fn check(
        &mut self,
        item: Item,
        updates: &Entity<Updates>,
        cx: &mut Context<'_, UpdatesDialog>,
    ) {
        let found = updates.read(cx).look_up_switch(item.clone(), self.to, cx);
        self.put(row(item.clone(), RowState::Switch(SwitchState::Checking)));
        let task = cx.spawn(async move |this, cx| {
            let (row, app) = found.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(switch) = &mut this.switch {
                    if row.item == Item::App {
                        switch.app = app;
                    }
                    switch.put(row);
                    cx.notify();
                }
            });
        });
        self.checks.insert(item, task);
        cx.notify();
    }

    fn put(&mut self, row: Row) {
        if let Some(old) = self.rows.iter_mut().find(|old| old.item == row.item) {
            *old = row;
        }
    }

    /// Leaves `item` out, or puts it back.
    pub(super) fn toggle(&mut self, item: &Item) {
        if !self.left_out.remove(item) {
            self.left_out.insert(item.clone());
        }
    }

    /// Whether a run would switch `row`.
    pub(super) fn takes(&self, row: &Row) -> bool {
        row.state.switches() && !self.left_out.contains(&row.item)
    }

    /// Whether anything is switched, and nothing is still looked up.
    pub(super) fn ready(&self) -> bool {
        let checking = RowState::Switch(SwitchState::Checking);
        self.rows.iter().any(|row| self.takes(row))
            && self.rows.iter().all(|row| row.state != checking)
    }

    /// Whether the run leaves Rho UI on a beta and a machine on Stable, or
    /// the other way round: it may not connect there then. A Rho UI that
    /// has no row stays as it is.
    pub(super) fn parts(&self) -> bool {
        let on_beta = |row: &Row| {
            let moves = row.state == RowState::Available && self.takes(row);
            let version = if moves { &row.to } else { &row.from };
            version.as_ref().map(|version| version.contains('-'))
        };
        let app = self.rows.iter().find(|row| row.item == Item::App);
        let app = app.map_or(Some(env!("CARGO_PKG_VERSION").contains('-')), on_beta);
        let mut rhos = self.rows.iter().filter(|row| row.item != Item::App);
        rhos.any(|row| app.zip(on_beta(row)).is_some_and(|(app, rho)| app != rho))
    }
}

fn row(item: Item, state: RowState) -> Row {
    Row {
        item,
        from: None,
        to: None,
        state,
    }
}

impl Updates {
    /// Looks up what switching `item` to `to` would do.
    fn look_up_switch(
        &self,
        item: Item,
        to: ReleaseChannel,
        cx: &App,
    ) -> LocalBoxFuture<'static, Found> {
        let Item::Rho(machine) = &item else {
            let app_update = self.app_update.read(cx);
            let installed = app_update.installed().to_owned();
            let found = app_update.look_up_switch(to);
            return async move {
                let newer = match found {
                    Some(found) => found.await,
                    None => Ok(None),
                };
                let state = match &newer {
                    Ok(Some(_)) => RowState::Available,
                    Ok(None) => RowState::Switch(SwitchState::NothingNewer(to)),
                    Err(error) => check_failed(error),
                };
                let newer = newer.ok().flatten();
                let row = Row {
                    from: Some(installed.into()),
                    to: newer.as_ref().map(|newer| newer.version.clone().into()),
                    ..row(item, state)
                };
                (row, newer)
            }
            .boxed_local();
        };
        let installs = self.installs.read(cx);
        let running = match self.machines.read(cx).status(machine) {
            Some(MachineStatus::Ready { version, .. }) => Some(version.clone()),
            _ => None,
        };
        let check = installs.check_switch(machine, to, cx);
        async move {
            let mut row = rho_row(item, to, check.await);
            row.from = row.from.or(running);
            (row, None)
        }
        .boxed_local()
    }

    /// Switches what `switch` takes, as one run, which goes on as an update
    /// does. Says whether anything installs: where nothing is newer the
    /// choice is saved, and that is all.
    pub(super) fn switch(&mut self, switch: &Switch, cx: &mut Context<'_, Self>) -> bool {
        let Switch { to, app, .. } = switch;
        let (to, mut newer) = (*to, app.clone());
        let rows: Vec<Row> = (switch.rows.iter())
            .filter(|row| switch.takes(row))
            .cloned()
            .collect();
        let installs = rows.iter().any(|row| row.state == RowState::Available);
        if installs {
            self.run = Some(Run::new());
        } else {
            // What it waits for is no longer wanted.
            self.run.take_if(|run| run.stage == Stage::NeedsYou);
        }
        for row in rows {
            match (&row.item, &row.state) {
                (Item::App, RowState::Available) => {
                    if let Some(newer) = newer.take() {
                        self.app_update
                            .update(cx, |update, _| update.offer_switch(newer, to));
                    }
                    self.start(row, None, cx);
                }
                (Item::App, _) => (self.app_update).update(cx, |update, cx| update.follow(to, cx)),
                (Item::Rho(_), RowState::Available) => self.start(row, Some(to), cx),
                (Item::Rho(machine), _) => {
                    let machine = machine.clone();
                    self.installs
                        .update(cx, |installs, cx| installs.switch(&machine, to, cx));
                }
            }
        }
        installs
    }

    /// Whether rho-ui chooses its releases, as well as each machine.
    pub(crate) fn chooses(&self, cx: &App) -> bool {
        self.app_update.read(cx).can_switch()
    }

    /// Whether a run, or a change to some Rho from elsewhere, is under way,
    /// which a switch waits for.
    pub(crate) fn running(&self, cx: &App) -> bool {
        self.run.as_ref().is_some_and(Run::working) || self.installs.read(cx).any_changing()
    }
}

fn check_failed(why: &impl ToString) -> RowState {
    RowState::Switch(SwitchState::CheckFailed(why.to_string().into()))
}

/// `item`'s row, for what a `check` of switching its Rho to `to` found.
fn rho_row(item: Item, to: ReleaseChannel, check: Result<RhoSwitch, DaemonError>) -> Row {
    let (current, update) = match check {
        Err(error) => return row(item, check_failed(&error)),
        Ok(RhoSwitch::TooOld) => return row(item, RowState::Switch(SwitchState::TooOld)),
        Ok(RhoSwitch::OnlyStable { installer }) => {
            return row(item, RowState::Switch(SwitchState::OnlyStable(installer)))
        }
        Ok(RhoSwitch::Would { current, update }) => (current, update),
    };
    let (latest, state) = match update {
        Update::Available { latest } => (Some(latest), RowState::Available),
        Update::InTerminal { latest, command } => (
            Some(latest),
            RowState::InTerminal {
                command: command.into(),
            },
        ),
        Update::UpToDate => (None, RowState::Switch(SwitchState::NothingNewer(to))),
        Update::Unknown(why) => (None, check_failed(&why)),
        Update::CantCheck => (None, RowState::Switch(SwitchState::TooOld)),
    };
    Row {
        from: Some(current.into()),
        to: latest.map(Into::into),
        ..row(item, state)
    }
}

/// What people call the releases of `channel`.
pub(crate) fn label(channel: ReleaseChannel) -> &'static str {
    match channel {
        ReleaseChannel::Beta => "4.0 beta",
        _ => "Stable",
    }
}

/// The releases Rho UI follows.
pub(crate) fn followed(cx: &App) -> ReleaseChannel {
    followed_by(env!("CARGO_PKG_VERSION"), cx.global())
}

/// The releases that Rho UI `version` follows: the beta for a beta, which
/// needs the beta of Rho, however it was installed; else the ones chosen.
pub(crate) fn followed_by(version: &str, settings: &Settings) -> ReleaseChannel {
    let is_beta = semver::Version::parse(version).is_ok_and(|version| !version.pre.is_empty());
    if is_beta {
        ReleaseChannel::Beta
    } else {
        settings.releases
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A beta installed by hand, with the choice still on Stable, follows the
    /// beta; once Stable is installed, the choice decides.
    #[test]
    fn a_beta_follows_the_beta_whatever_is_chosen() {
        use ReleaseChannel::{Beta, Stable};
        for (version, chosen, follows) in [
            ("0.43.0-beta.2", Stable, Beta),
            ("0.43.0-beta.2", Beta, Beta),
            ("0.43.0", Stable, Stable),
            ("0.43.0", Beta, Beta),
        ] {
            let mut settings = Settings::default();
            settings.releases = chosen;
            assert_eq!(
                followed_by(version, &settings),
                follows,
                "{version}, {chosen:?}"
            );
        }
    }

    /// A switch warns when it would leave Rho UI and a machine on different
    /// releases, whichever of them stays, and when going back mends that it
    /// doesn't.
    #[test]
    fn a_switch_warns_of_what_it_parts() {
        const BETA: ReleaseChannel = ReleaseChannel::Beta;
        const STABLE: ReleaseChannel = ReleaseChannel::Stable;
        let moves = |from, to| (from, Some(to), RowState::Available);
        let stays = |from, state| (from, None, RowState::Switch(state));
        let app = moves("0.42.0", "0.43.0-beta.1");
        let rho = moves("3.46.0", "4.0.0-beta.1");
        let pacman = stays("3.46.0", SwitchState::OnlyStable("pacman"));
        let back = moves("4.0.0-beta.1", "3.46.0");
        let none = |from, to| stays(from, SwitchState::NothingNewer(to));
        // Where it goes, Rho UI, the machine, which is left out, and
        // whether it warns.
        let cases = [
            (BETA, app.clone(), rho.clone(), None, false),
            (BETA, app.clone(), rho.clone(), Some("rho"), true),
            (BETA, app.clone(), rho.clone(), Some("app"), true),
            (BETA, app, pacman, None, true),
            (BETA, none("0.42.0", BETA), rho, None, true),
            (
                BETA,
                none("0.42.0", BETA),
                none("3.46.0", BETA),
                None,
                false,
            ),
            (STABLE, none("0.42.0", STABLE), back.clone(), None, false),
            (STABLE, none("0.42.0", STABLE), back, Some("rho"), true),
        ];
        for (to, app, rho, left_out, warns) in cases {
            let machine = Item::Rho(MachineId::local());
            let row = |item, (from, to, state): (&'static str, Option<&'static str>, _)| Row {
                from: Some(from.into()),
                to: to.map(Into::into),
                ..super::row(item, state)
            };
            let case = format!("{to:?} {app:?} {rho:?} without {left_out:?}");
            let switch = Switch {
                to,
                rows: vec![row(Item::App, app), row(machine.clone(), rho)],
                app: None,
                left_out: left_out
                    .map(|left| if left == "app" { Item::App } else { machine })
                    .into_iter()
                    .collect(),
                checks: BTreeMap::new(),
            };
            assert_eq!(switch.parts(), warns, "{case}");
        }
    }
}
