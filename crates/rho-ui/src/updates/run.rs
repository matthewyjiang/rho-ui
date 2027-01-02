//! A run of the updates: what it installs, and what it is doing.

use std::collections::BTreeMap;

use gpui_kit::SharedString;
use web_time::Instant;

use super::{Hold, Item};
use crate::machines::MachineId;

/// Where a run is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    /// Installing.
    Running,
    /// Every install ended, and a row of it needs the user, until that row
    /// is fixed.
    NeedsYou,
    /// Every install ended: rho-ui restarts into its own at this instant.
    Countdown(Instant),
    /// Every install ended, and the countdown waits for this to end.
    Held(Hold),
    /// The user said Not now to the countdown: rho-ui restarts when asked.
    PutOff,
    /// A run without rho-ui ended; the footer says so until this instant.
    Done(Instant),
}

/// What a run updates: rho-ui if `app`, and the Rho on each machine of
/// `rho`, from the version it ran to the one it updates to.
#[derive(Debug)]
pub(super) struct Run {
    pub(super) app: bool,
    pub(super) rho: BTreeMap<MachineId, (Option<SharedString>, Option<SharedString>)>,
    pub(super) stage: Stage,
}

impl Run {
    pub(super) fn new() -> Self {
        Self {
            app: false,
            rho: BTreeMap::new(),
            stage: Stage::Running,
        }
    }

    pub(super) fn includes(&self, item: &Item) -> bool {
        match item {
            Item::App => self.app,
            Item::Rho(machine) => self.rho.contains_key(machine),
        }
    }

    /// Whether more may join it: not once rho-ui's restart was put off,
    /// or a run without rho-ui ended.
    pub(super) fn open(&self) -> bool {
        matches!(
            self.stage,
            Stage::Running | Stage::NeedsYou | Stage::Countdown(_) | Stage::Held(_)
        )
    }

    /// Whether it has yet to install everything.
    pub(super) fn installing(&self) -> bool {
        matches!(self.stage, Stage::Running | Stage::NeedsYou)
    }

    /// Whether it goes on by itself.
    pub(super) fn working(&self) -> bool {
        self.open() && self.stage != Stage::NeedsYou
    }
}
