//! What the last check of a machine's rho found, and what follows from it.

use gpui_kit::{Context, SharedString};
use rho_ui_core::{RhoCheck, Update};
use web_time::Instant;

use super::{Change, Installs, CHECK_EVERY};
use crate::machines::{fit, MachineId, MachineStatus};

/// What is known of one machine's rho.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum State {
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

/// Whether `state` needs no new check: one or a change is under way, or a
/// check found rho within [`CHECK_EVERY`] and the daemon, if `running`,
/// runs the version it found. A daemon on another version means rho
/// changed since, as when the user updated it in a terminal.
pub(super) fn is_fresh(state: Option<&State>, running: Option<&str>) -> bool {
    match state {
        Some(State::Checking { .. } | State::Changing(_)) => true,
        Some(State::Checked {
            check: RhoCheck::Installed { current, .. },
            at,
        }) => at.elapsed() < CHECK_EVERY && running.is_none_or(|running| running == current),
        _ => false,
    }
}

impl Installs {
    /// The rho installed on `machine` and what its update is, as the last
    /// check that ended found.
    pub(super) fn found(&self, machine: &MachineId) -> Option<(&str, &Update)> {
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

    /// Whether `machine`'s rho connects only once it is switched to the
    /// beta, which this rho-ui is of: its Stable has none new enough.
    pub(crate) fn needs_beta(&self, machine: &MachineId) -> bool {
        let newest = self.newest(machine);
        self.installed(machine)
            .zip(newest)
            .is_some_and(|(current, newest)| fit::needs_beta(current, newest))
    }

    /// Says of `machine`, whose daemon refused rho-ui for being older, what
    /// the last check found: that no restart helps, and whether only the
    /// beta does, which ends once its Stable has a new enough rho.
    pub(super) fn rule_out_restart(&self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        if self.newest(machine).is_none() {
            return;
        }
        let needs_beta = self.needs_beta(machine);
        self.machines.update(cx, |machines, cx| {
            let follows = match machines.status(machine) {
                Some(MachineStatus::OlderDaemon { .. }) => needs_beta,
                Some(MachineStatus::OlderRho { .. }) => true,
                _ => false,
            };
            if follows && machines.set_status(machine, MachineStatus::OlderRho { needs_beta }) {
                cx.notify();
            }
        });
    }

    /// The rho installed on `machine`, once a check found it, if its
    /// daemon runs another version, `running`: what a restart of the daemon
    /// would run instead. A restart into the same version changes nothing.
    pub(crate) fn restart_runs(&self, machine: &MachineId, running: &str) -> Option<&str> {
        self.installed(machine)
            .filter(|installed| *installed != running)
    }
}
