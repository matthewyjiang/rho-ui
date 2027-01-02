//! What a daemon says to a check for a newer rho or a switch of releases.

use rho_protocol::{ClientError, DaemonUpdateCheck, ReleaseChannel, UpdateMethod};

use crate::{
    rho_install::{CheckJson, RhoCheck, RhoSwitch, Update},
    DaemonError,
};

/// What a daemon said to a check: `current` is the version it named in its
/// hello, which one that refused rho-ui doesn't.
pub(in crate::rho_install) enum Told {
    /// What it found.
    Found(DaemonUpdateCheck),
    /// Its lookup, or the ask, failed.
    Failed {
        current: Option<String>,
        error: ClientError,
    },
    /// It serves no such check.
    CantTell { current: Option<String> },
}

impl Told {
    /// What `told` says of the releases the machine follows. `None` when
    /// none answered, or one that refused rho-ui can't tell.
    ///
    /// # Errors
    ///
    /// Why the ask failed, or the lookup on a refused connection.
    pub(in crate::rho_install) fn check(
        told: Option<Self>,
    ) -> Result<Option<RhoCheck>, DaemonError> {
        let (current, update) = match told {
            None | Some(Self::CantTell { current: None }) => return Ok(None),
            Some(Self::Found(check)) => return Ok(Some(found(check))),
            Some(Self::CantTell {
                current: Some(current),
            }) => (current, Update::CantCheck),
            // Its lookup failed, as one over ssh can.
            Some(Self::Failed {
                current: Some(current),
                error: ClientError::Rpc { error, .. },
            }) => (current, Update::Unknown(error.message)),
            Some(Self::Failed { error, .. }) => return Err(error.into()),
        };
        Ok(Some(RhoCheck::Installed { current, update }))
    }

    /// What `told` says of switching the machine to the releases of
    /// `channel`.
    ///
    /// # Errors
    ///
    /// Why the ask or the lookup failed, or that no daemon answered.
    pub(in crate::rho_install) fn switch(
        told: Option<Self>,
        channel: ReleaseChannel,
    ) -> Result<RhoSwitch, DaemonError> {
        let check = match told {
            None => return Err(DaemonError::Unreachable("Rho isn't running there".into())),
            Some(Self::CantTell { .. }) => return Ok(RhoSwitch::TooOld),
            Some(Self::Failed { error, .. }) => return Err(error.into()),
            Some(Self::Found(check)) => check,
        };
        if check.channel != Some(channel) {
            let installer = installer(check.method);
            return Ok(RhoSwitch::OnlyStable { installer });
        }
        Ok(match found(check) {
            RhoCheck::Installed { current, update } => RhoSwitch::Would { current, update },
            RhoCheck::Missing => RhoSwitch::TooOld,
        })
    }
}

/// What people call the package manager of `method`.
fn installer(method: UpdateMethod) -> &'static str {
    match method {
        UpdateMethod::Cargo => "Cargo",
        UpdateMethod::Mise => "mise",
        UpdateMethod::Pacman => "pacman",
        UpdateMethod::Dnf => "dnf",
        UpdateMethod::Scoop | UpdateMethod::ScoopGlobal => "Scoop",
        _ => "another installer",
    }
}

/// What a check of rho finds, from the daemon's `check`, which has the
/// fields `rho update --check --json` prints.
fn found(check: DaemonUpdateCheck) -> RhoCheck {
    CheckJson {
        current: check.current,
        latest: check.latest,
        update_available: check.update_available,
        command: check.command,
        needs_terminal: check.needs_terminal,
    }
    .found()
}
