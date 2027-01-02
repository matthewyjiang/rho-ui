//! Checking what is out, for the Updates dialog and Settings → About.

use gpui_kit::{App, Context};
use rho_ui_core::server::wire::Check;

use super::{run::Stage, RowState, Updates};
use crate::{app_update::AppUpdate, rho_install::Installs};

/// What says that checks are under way.
pub(super) const CHECKING: &str = "Checking for updates…";

impl Updates {
    /// Checks rho-ui and the Rho of each connected machine now, for a person
    /// who opens the Updates dialog. The rows of a run that ended before go:
    /// they say nothing of what is out now.
    pub(super) fn check_now(&mut self, cx: &mut Context<'_, Self>) {
        let now = cx.background_executor().now();
        (self.run).take_if(|run| matches!(run.stage, Stage::Done(until) if until <= now));
        self.app_update.update(cx, AppUpdate::check_now);
        self.installs.update(cx, Installs::check_connected);
        cx.notify();
    }

    /// Goes on with what waits for a machine, and checks rho-ui if a Rho now
    /// refuses it as too old.
    pub(super) fn machines_changed(&mut self, cx: &mut Context<'_, Self>) {
        (self.app_update).update(cx, |update, cx| update.check_if_refused(&self.machines, cx));
        self.advance(cx);
    }

    /// Whether a check of rho-ui or of a connected machine's Rho is under
    /// way.
    pub(crate) fn checking(&self, cx: &App) -> bool {
        self.app_update.read(cx).check() == Check::Pending
            || self.installs.read(cx).checking_connected(cx)
    }

    /// What to say while no update is out: that there is nothing to update
    /// only once every check ended and none failed.
    pub(crate) fn none_out(&self, cx: &App) -> &'static str {
        let check = if self.checking(cx) {
            Check::Pending
        } else if self.check_failed(cx) {
            Check::Failed
        } else {
            self.app_update.read(cx).check()
        };
        match check {
            Check::Done => "Nothing to update",
            Check::Pending => CHECKING,
            Check::Failed => "Couldn't check for updates",
            Check::Never => "This Rho UI doesn't update itself",
        }
    }

    /// Whether a check for a newer Rho failed on a connected machine, which
    /// no other row says.
    pub(super) fn check_failed(&self, cx: &App) -> bool {
        let rows = self.rows(cx);
        rows.iter().any(|row| row.state == RowState::CheckFailed)
    }
}
