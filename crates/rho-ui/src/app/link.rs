//! An ssh link or a bridge's WebSocket that stalls or drops by itself, as
//! on a plane's wifi or when a laptop sleeps: rho-ui dials the machine
//! again, never starting a daemon, for as long as the network is what
//! fails ([`REDIAL_WAIT`]), and the connection that gets through takes
//! over ([`RhoApp::take_over`]). A bridge starts its daemon for any
//! connection, a redial's too, so a bridge machine whose daemon crashed
//! comes back with a fresh one rather than waiting for Retry.
//! A stalled link stays meanwhile, and lets the fresh one go if it speaks
//! first; a message sent while it is down waits, and goes once a
//! connection follows its session again.

use std::time::Duration;

use gpui_kit::{Context, Task, Window};
use rho_ui_core::{Daemon, DaemonError, DaemonEvents};

use super::{pump, RhoApp};
use crate::machines::{Down, Hold, MachineId, MachineStatus};

/// How often rho-ui tries a machine again while the network fails its
/// tries ([`DaemonError::Offline`]), counted from when each began. A try
/// into a link that is down fails at once (no route, no name), and waits
/// out the rest of this; or it dials until its connect's deadline, which
/// puts a SYN on the link every second or few meanwhile (each second on
/// Linux 6.8), and the next try follows at once, so a link that returns
/// between them isn't left waiting a second more. A second bounds how
/// often a dead link is tried.
pub(crate) const REDIAL_WAIT: Duration = Duration::from_secs(1);

/// What a redial does with a failure the network didn't cause, such as a
/// daemon no longer running or a key refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refused {
    /// Leave it to the stalled connection, which is still there, unless a
    /// bridge refused it, as on a network the user hasn't trusted: that is
    /// theirs to fix, so the stalled connection is cut, rather than carry
    /// on over that network, and the machine says why.
    Leave,
    /// Say why, with Retry: the link is gone.
    Fail,
}

impl RhoApp {
    /// Dials `machine` again until a connection gets through, as
    /// [`REDIAL_WAIT`] says, unless the connection numbered now ends first.
    pub(super) fn redial(
        &mut self,
        machine: &MachineId,
        refused: Refused,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(target) = self.target(machine, cx) else {
            return;
        };
        let Some(connection) = self.connection_mut(machine) else {
            return;
        };
        let (id, epoch) = (machine.clone(), connection.epoch);
        let task: Task<()> = cx.spawn_in(window, async move |this, cx| loop {
            // Counts from now, while the try runs.
            let pause = cx.background_executor().timer(REDIAL_WAIT);
            let error = match Daemon::connect_running(target.clone()).await {
                Ok((daemon, events)) => {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.take_over(&id, epoch, &daemon, events, window, cx);
                    });
                    return;
                }
                Err(DaemonError::Offline(_)) => {
                    pause.await;
                    continue;
                }
                Err(error) => error,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.is_current(&id, epoch) {
                    return;
                }
                if let Some(connection) = this.connection_mut(&id) {
                    connection.redial = None;
                }
                match refused {
                    Refused::Fail => this.failed(&id, &error, window, cx),
                    Refused::Leave if matches!(error, DaemonError::Bridge(_)) => {
                        if this.cut_stalled(&id, cx).is_some() {
                            this.failed(&id, &error, window, cx);
                        }
                    }
                    // Nothing dials it any more: the views stop saying so.
                    Refused::Leave => this.end_outage(&id, cx),
                }
            });
            return;
        });
        if let Some(connection) = self.connection_mut(machine) {
            connection.redial = Some(task);
        }
    }

    /// Cuts `machine`'s stalled connection, if it is still there, and
    /// numbers the next one: its epoch, or `None` for a machine gone from
    /// the settings. Renewed first, so the stalled one's end is ignored.
    fn cut_stalled(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) -> Option<u64> {
        let stalled = self
            .connection_mut(machine)
            .and_then(|connection| connection.daemon.take());
        let epoch = self.renew(machine, cx)?;
        if let Some(stalled) = stalled {
            stalled.close();
        }
        Some(epoch)
    }

    /// `machine`'s ssh link dropped: its sessions wait, and it is dialed
    /// again.
    pub(super) fn link_dropped(
        &mut self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.renew(machine, cx).is_none() {
            return;
        }
        self.wait_on_link(machine, window, cx);
        self.set_status(machine, MachineStatus::Connecting, cx);
        self.link_down(machine, Down::Dropped, Duration::ZERO, cx);
        self.restart_drafts(machine, window, cx);
        self.redial(machine, Refused::Fail, window, cx);
        cx.notify();
    }

    /// Nothing has moved over `machine`'s ssh link, connection `epoch`,
    /// for `quiet`: its sessions wait, and a fresh connection opens beside
    /// it, unless the old one speaks first ([`Self::flowing`]).
    pub(super) fn stalled(
        &mut self,
        machine: &MachineId,
        epoch: u64,
        quiet: Duration,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let redialing = self
            .connection(machine)
            .is_some_and(|connection| connection.redial.is_some());
        if !self.is_current(machine, epoch) || redialing {
            return;
        }
        self.wait_on_link(machine, window, cx);
        self.link_down(machine, Down::Stalled, quiet, cx);
        self.redial(machine, Refused::Leave, window, cx);
    }

    /// `machine`'s open sessions wait on its link, each knowing whether a
    /// connection followed it until now ([`Hold`]).
    fn wait_on_link(&self, machine: &MachineId, window: &mut Window, cx: &mut Context<'_, Self>) {
        let open: Vec<_> = self
            .sessions
            .iter()
            .filter(|open| open.id.machine == *machine)
            .map(|open| {
                let hold = match open.let_go {
                    None => Hold::Followed,
                    Some(_) => Hold::LetGo,
                };
                (open.view.clone(), hold)
            })
            .collect();
        for (view, hold) in open {
            view.update(cx, |view, cx| view.stalled(hold, window, cx));
        }
    }

    /// The views stop saying `machine`'s link is down.
    fn end_outage(&self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.machines.update(cx, |machines, cx| {
            if machines.end_outage(machine) {
                cx.notify();
            }
        });
    }

    /// Records for the views that `machine`'s link is `down`, after
    /// nothing came over it for `quiet`.
    fn link_down(
        &self,
        machine: &MachineId,
        down: Down,
        quiet: Duration,
        cx: &mut Context<'_, Self>,
    ) {
        let now = cx.background_executor().now();
        self.machines.update(cx, |machines, cx| {
            if machines.link_down(machine, down, now, quiet) {
                cx.notify();
            }
        });
    }

    /// `machine`'s stalled link, connection `epoch`, speaks again before a
    /// fresh one got through: the fresh one is let go, and its sessions
    /// carry on, sending what waited.
    pub(super) fn flowing(
        &mut self,
        machine: &MachineId,
        epoch: u64,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.is_current(machine, epoch) {
            return;
        }
        if let Some(connection) = self.connection_mut(machine) {
            connection.redial = None;
        }
        self.end_outage(machine, cx);
        for open in self.sessions_on(machine) {
            open.update(cx, |view, cx| view.flowing(window, cx));
        }
        // One let go and shown meanwhile is followed now.
        self.sync_following(window, cx);
    }

    /// A redial of `machine`, begun while connection `epoch` was current,
    /// got through: it takes over, and the connection it replaces, if it
    /// is still there stalled, is cut, which ends the requests still
    /// waiting on it as closed, for their sessions to send again. Each
    /// session follows again from where its events left off.
    fn take_over(
        &mut self,
        machine: &MachineId,
        epoch: u64,
        daemon: &Daemon,
        events: DaemonEvents,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.is_current(machine, epoch) {
            return;
        }
        let Some(epoch) = self.cut_stalled(machine, cx) else {
            return;
        };
        let id = machine.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            pump(&this, &id, epoch, events, cx).await;
        });
        if let Some(connection) = self.connection_mut(machine) {
            connection.task = task;
        }
        self.restart_drafts(machine, window, cx);
        self.connected(machine, daemon, window, cx);
    }
}
