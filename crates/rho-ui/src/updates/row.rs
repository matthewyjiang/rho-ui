//! One row of the updates: what it is about, and how its update is doing.

use gpui_kit::{App, SharedString};

use super::SwitchState;
use crate::{
    machines::{MachineId, Machines},
    rho_install::{Installs, Offer},
};

/// What a row is about.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Item {
    /// rho-ui itself.
    App,
    /// The Rho on a machine.
    Rho(MachineId),
}

/// One row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) item: Item,
    /// The version it runs, as far as known.
    pub(crate) from: Option<SharedString>,
    /// The version an update brings, as far as known.
    pub(crate) to: Option<SharedString>,
    pub(crate) state: RowState,
}

/// How a row's update is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RowState {
    /// An update is out, which the next run installs unless left out.
    Available,
    /// A newer Rho is out, which `command` installs in a terminal.
    InTerminal { command: SharedString },
    /// Installing.
    Installing,
    /// Installed, and its daemon, or `rho-ui serve`, restarting into it.
    Restarting,
    /// rho-ui: installed, waiting to restart into it.
    Installed,
    /// Installed, and its daemon, or `rho-ui serve`, restarts into it once
    /// `tasks` end.
    Waits { tasks: u64 },
    /// Updated in the last run.
    Done,
    /// The update failed; why, in the script's or rho's words.
    Failed {
        why: SharedString,
        /// The shell command that puts the version before back, if it isn't.
        command: Option<SharedString>,
    },
    /// Its daemon, or `rho-ui serve`, didn't come back from a restart; why.
    NotBack { why: SharedString },
    /// Rho: its daemon is older than rho-ui, so it doesn't connect, until
    /// `fix`.
    Older { fix: OlderFix },
    /// Rho: its daemon is newer than rho-ui, so it doesn't connect.
    Newer,
    /// Rho: connected, but older than this rho-ui needs ([`Fit::Older`](crate::machines::Fit::Older)),
    /// with no update known to be out. `installed` is the Rho a restart
    /// would run instead, if that is new enough.
    Behind { installed: Option<SharedString> },
    /// Rho: connected, but the check for a newer one failed.
    CheckFailed,
    /// Rho: the machine can't be reached.
    Unreachable,
    /// Asked about a switch of releases, and not [`Self::Available`].
    Switch(SwitchState),
}

/// What makes a daemon older than rho-ui connect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OlderFix {
    /// Rho's update, which is out.
    Update,
    /// A restart, which runs the newer Rho installed there.
    Restart,
    /// A switch to the beta: it runs the newest Stable.
    Switch,
    /// An update rho-ui can't run, as none is known to be out.
    ByHand,
}

impl OlderFix {
    /// Of `id`'s daemon, which refused rho-ui.
    pub(super) fn of(id: &MachineId, machines: &Machines, installs: &Installs, cx: &App) -> Self {
        // An older daemon over a bridge updates rho itself.
        let update_out = matches!(installs.offer(id, cx), Some(Offer::Update { .. }))
            || installs.offers_daemon_update(id, cx);
        if update_out {
            Self::Update
        } else if installs.needs_beta(id) {
            Self::Switch
        } else if machines.restarts_older(id) {
            Self::Restart
        } else {
            Self::ByHand
        }
    }
}

impl RowState {
    /// Whether the user has to act: an update failed, or Rho there doesn't
    /// connect after it.
    pub(crate) fn needs_you(&self) -> bool {
        matches!(
            self,
            Self::Failed { .. } | Self::NotBack { .. } | Self::Older { .. } | Self::Newer
        )
    }

    /// Whether work on it is under way.
    pub(crate) fn busy(&self) -> bool {
        matches!(self, Self::Installing | Self::Restarting)
    }

    /// Whether the dialog can switch a row in this state.
    pub(super) fn switches(&self) -> bool {
        matches!(
            self,
            Self::Available | Self::Switch(SwitchState::NothingNewer(_))
        )
    }
}
