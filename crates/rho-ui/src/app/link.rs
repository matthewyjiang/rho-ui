//! An ssh link, or the WebSocket of a bridge or `rho-ui serve`, that stalls
//! or drops by itself, as on a plane's wifi or when a laptop sleeps: rho-ui dials the machine
//! again, never starting a daemon, for as long as the network is what
//! fails, by rho-ui-core's rules ([`REDIAL_WAIT`], [`Redial`]), and the
//! connection that gets through takes over ([`RhoApp::take_over`]). A
//! bridge starts its daemon for any connection, a redial's too, so a
//! bridge machine whose daemon crashed comes back with a fresh one rather
//! than waiting for Reconnect. A stalled link stays meanwhile, and lets the
//! fresh one go if it speaks first; a message sent while it is down waits,
//! and goes once a connection follows its session again.
//!
//! A machine the network kept rho-ui from reaching to begin with, as when
//! the app opens before the VPN is up, is dialed again too, less and less
//! often ([`RhoApp::keep_trying`]).

use std::time::Duration;

use gpui_kit::{Context, Task, Window};
use rho_ui_core::{Daemon, DaemonEvents, Redial, REDIAL_WAIT, RETRY_WAIT_MOST};

use super::{pump, RhoApp};
use crate::machines::{Down, Hold, MachineId, MachineStatus};
use crate::session_view::Link;

impl RhoApp {
    /// Dials `machine`, whose link is `down`, again until a connection
    /// gets through, as [`Redial`] says, unless the connection numbered now
    /// ends first. A try that stops the redial leaves a stalled link to
    /// recover by itself, unless it says to cut it ([`Redial::Cut`]); a
    /// dropped link is gone, so the machine says why, with Reconnect.
    fn redial(
        &mut self,
        machine: &MachineId,
        down: Down,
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
                Err(error) => error,
            };
            let cut = match error.redial() {
                Redial::Again => {
                    pause.await;
                    continue;
                }
                Redial::Stop => false,
                Redial::Cut => true,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.is_current(&id, epoch) {
                    return;
                }
                if let Some(connection) = this.connection_mut(&id) {
                    connection.redial = None;
                }
                match down {
                    Down::Dropped => this.failed(&id, &error, window, cx),
                    Down::Stalled if cut => {
                        if this.cut_stalled(&id, cx).is_some() {
                            this.failed(&id, &error, window, cx);
                        }
                    }
                    // Nothing dials it any more, so the views offer to.
                    Down::Stalled | Down::Silent => {
                        this.link_down(&id, Down::Silent, Duration::ZERO, cx);
                    }
                }
            });
            return;
        });
        if let Some(connection) = self.connection_mut(machine) {
            connection.redial = Some(task);
        }
    }

    /// The user's Reconnect. While `machine`'s link is redialed, it tries
    /// at once, in place of the try or the wait under way, and goes on
    /// trying as before if that fails. A stalled link that nothing redials
    /// is cut first, so what waits on it goes again over the new one.
    pub(super) fn connect_now(
        &mut self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let redialing = self
            .connection(machine)
            .is_some_and(|connection| connection.redial.is_some());
        match self.machines.read(cx).outage(machine) {
            Some(outage) if redialing => self.redial(machine, outage.down(), window, cx),
            Some(_) => {
                self.cut_stalled(machine, cx);
                self.connect(machine, window, cx);
            }
            None => self.connect(machine, window, cx),
        }
    }

    /// Tries `machine`, which the network kept rho-ui from reaching, again in
    /// the background until a connection gets through, starting its daemon if
    /// none runs, as the try that failed did. Each wait is twice the last,
    /// from [`REDIAL_WAIT`] up to [`RETRY_WAIT_MOST`]. Meanwhile the machine
    /// says why the last try failed, and Reconnect tries at once
    /// ([`Self::connect_now`], which starts this over if it fails). A try
    /// that fails by more than the network ends it too, for the user to fix.
    pub(super) fn keep_trying(
        &mut self,
        machine: &MachineId,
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
        connection.redial = Some(cx.spawn_in(window, async move |this, cx| {
            let mut wait = REDIAL_WAIT;
            loop {
                cx.background_executor().timer(wait).await;
                let tried = Daemon::connect(target.clone()).await;
                let still_offline = this.update_in(cx, |this, window, cx| match tried {
                    Ok((daemon, events)) => {
                        this.set_link(&id, &Link::Reconnecting, window, cx);
                        // Its drafts wait for it, rather than fail again.
                        this.set_status(&id, MachineStatus::Connecting, cx);
                        this.take_over(&id, epoch, &daemon, events, window, cx);
                        false
                    }
                    Err(error) if error.redial() == Redial::Again => {
                        let why = error.to_string().into();
                        this.set_status(&id, MachineStatus::Offline(why), cx);
                        true
                    }
                    Err(error) => {
                        if let Some(connection) = this.connection_mut(&id) {
                            connection.redial = None;
                        }
                        this.failed(&id, &error, window, cx);
                        false
                    }
                });
                if !matches!(still_offline, Ok(true)) {
                    return;
                }
                wait = (wait * 2).min(RETRY_WAIT_MOST);
            }
        }));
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

    /// `machine`'s link dropped: its sessions wait, and it is dialed again.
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
        self.redial(machine, Down::Dropped, window, cx);
        cx.notify();
    }

    /// Nothing has moved over `machine`'s link, connection `epoch`,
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
        self.redial(machine, Down::Stalled, window, cx);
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
