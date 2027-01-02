//! What the last check of a machine's rho found, and what follows from it.

use gpui_kit::Context;
use rho_ui_core::{RhoCheck, Update};

use super::{Installs, State};
use crate::machines::{fit, MachineId, MachineStatus};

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
    /// beta, which this rho-ui is of: it runs the newest Stable.
    pub(crate) fn needs_beta(&self, machine: &MachineId) -> bool {
        matches!(
            self.found(machine),
            Some((current, Update::UpToDate)) if fit::needs_beta(current)
        )
    }

    /// Says of `machine`, whose daemon refused rho-ui for being older, that
    /// its rho is, once a check found that no restart helps.
    pub(super) fn rule_out_restart(&self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        if !self.needs_beta(machine) {
            return;
        }
        self.machines.update(cx, |machines, cx| {
            if matches!(
                machines.status(machine),
                Some(MachineStatus::OlderDaemon { .. })
            ) && machines.set_status(machine, MachineStatus::OlderRho)
            {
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
