//! Checking a machine's rho: when, and what becomes of the answer.

use std::time::Duration;

use futures::{future::LocalBoxFuture, FutureExt as _};
use gpui_kit::{App, Context, SharedString};
use rho_ui_core::{DaemonError, RhoCheck, Update};
use web_time::Instant;

use super::{found::State, Installs};
use crate::machines::{Connection, MachineId, MachineStatus};

/// How long a check that found rho stays fresh. Each check asks GitHub's
/// API once, which allows 60 unauthenticated requests an hour from one
/// address, shared with rho's terminal UI, which asks at every start; one
/// an hour per machine leaves it the rest.
const CHECK_EVERY: Duration = Duration::from_hours(1);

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

/// Whether the update that `last` found still stands after a check that
/// `found` nothing out, as when GitHub refused it: a failed lookup takes no
/// release back. Not once rho is another version.
fn still_out(last: &State, found: &State) -> bool {
    let State::Checked {
        check:
            RhoCheck::Installed {
                current: before,
                update: Update::Available { .. } | Update::InTerminal { .. },
            },
        ..
    } = last
    else {
        return false;
    };
    match found {
        State::CheckFailed(_) => true,
        State::Checked {
            check:
                RhoCheck::Installed {
                    current,
                    update: Update::Unknown(_),
                },
            ..
        } => current == before,
        _ => false,
    }
}

impl Installs {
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

    /// Checks the rho of each connected machine now, also one whose daemon
    /// refused rho-ui, but not where a check or change is under way, or a
    /// change failed, which stays until tried again: when the user opens the
    /// Updates dialog.
    pub(crate) fn check_connected(&mut self, cx: &mut Context<'_, Self>) {
        let machines = self.machines.read(cx).iter();
        let connected: Vec<MachineId> = machines
            .map(|machine| machine.id.clone())
            .filter(|id| self.is_connected(id, cx))
            .filter(|id| self.rho(id, cx).is_some() || self.updates_through_daemon(id, cx))
            .collect();
        for machine in connected {
            if !matches!(
                self.states.get(&machine),
                Some(State::Checking { .. } | State::Changing(_) | State::Failed { .. })
            ) {
                self.run_check(&machine, cx);
            }
        }
    }

    /// Whether `machine`'s daemon answers, if only to refuse rho-ui.
    fn is_connected(&self, machine: &MachineId, cx: &App) -> bool {
        let status = self.machines.read(cx).status(machine);
        matches!(
            Connection::of(status),
            Connection::Connected | Connection::Outdated
        )
    }

    /// Whether a check of some connected machine's rho is under way.
    pub(crate) fn checking_connected(&self, cx: &App) -> bool {
        self.states
            .keys()
            .any(|machine| self.checking(machine) && self.is_connected(machine, cx))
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
    pub(super) fn last(&self, machine: &MachineId) -> Option<&State> {
        match self.states.get(machine)? {
            State::Checking { last } => last.as_deref(),
            state => Some(state),
        }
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
        if is_fresh(self.states.get(machine), running) {
            self.rule_out_restart(machine, cx);
        } else {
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

    /// Checks `machine`'s rho with its `rho`, or through its daemon, over
    /// its bridge. A machine checked by neither, as one whose daemon is
    /// too old to tell, keeps nothing a check found: what its last update
    /// found, or why it failed, goes once it is stale.
    pub(super) fn run_check(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let check: LocalBoxFuture<'static, Result<Option<RhoCheck>, DaemonError>> =
            match (self.rho(machine, cx), self.bridge(machine, cx)) {
                (Some(rho), _) => async move { rho.check().await.map(Some) }.boxed_local(),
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
                let found = match checked {
                    Ok(Some(check)) => {
                        let at = Instant::now();
                        State::Checked { check, at }
                    }
                    // Its daemon can't tell.
                    Ok(None) => {
                        this.states.remove(&id);
                        cx.notify();
                        return;
                    }
                    Err(error) => State::CheckFailed(error.to_string().into()),
                };
                let known = (this.last(&id))
                    .filter(|last| this.is_connected(&id, cx) && still_out(last, &found))
                    .cloned();
                this.states.insert(id.clone(), known.unwrap_or(found));
                this.rule_out_restart(&id, cx);
                cx.notify();
            });
        });
        self.tasks.insert(machine.clone(), task);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
