//! What the views say of a machine whose daemon doesn't connect.

use super::{Failure, MachineId, MachineStatus, Machines};

/// What the views say of a daemon that refused rho-ui for its older
/// protocol ([`MachineStatus::OlderDaemon`]).
pub(crate) const OLDER_DAEMON: &str =
    "Rho there is out of date. Restart it to use the installed version.";

/// What the views say of a machine whose daemon still refused rho-ui after
/// a restart ([`MachineStatus::OlderRho`]).
pub(crate) const OLDER_RHO: &str = "Rho there is too old. Update it to connect.";

/// [`OLDER_RHO`], where only a beta is new enough.
pub(crate) const STABLE_RHO: &str = "Rho there is too old. Switch it to the 4.0 beta to connect.";

/// What the views say of a daemon that refused rho-ui for its newer
/// protocol ([`MachineStatus::NewerDaemon`]).
pub(crate) const NEWER_DAEMON: &str =
    "Rho there is newer than Rho UI. Update or restart Rho UI to connect.";

/// Why `machine`'s daemon can't be asked yet, in a line for the user;
/// `None` once it is connected.
pub(crate) fn unreachable_note(machines: &Machines, machine: &MachineId) -> Option<String> {
    let label = machines.label(machine);
    match machines.status(machine) {
        None | Some(MachineStatus::Connecting) => Some(format!("Connecting to {label}…")),
        Some(MachineStatus::Offline(why) | MachineStatus::Failed(Failure { why, .. })) => {
            Some(format!("Can't reach {label}: {why}"))
        }
        Some(MachineStatus::Refused(why)) => Some(format!("Can't reach {label}: {why}")),
        Some(MachineStatus::OlderDaemon { .. }) => Some(format!(
            "Rho on {label} is older than Rho UI: restart it to connect"
        )),
        Some(MachineStatus::OlderRho { needs_beta: true }) => Some(format!(
            "Rho on {label} is older than Rho UI: switch it to the 4.0 beta to connect"
        )),
        Some(MachineStatus::OlderRho { needs_beta: false }) => Some(format!(
            "Rho on {label} is older than Rho UI: update it there to connect"
        )),
        Some(MachineStatus::NewerDaemon) => Some(format!(
            "Rho on {label} is newer than Rho UI: update Rho UI to connect"
        )),
        Some(MachineStatus::NotBack(why)) => {
            Some(format!("Rho on {label} didn't come back: {why}"))
        }
        Some(MachineStatus::Stopped) => Some(format!("Rho on {label} is stopped")),
        Some(MachineStatus::Ready { .. }) => None,
    }
}
