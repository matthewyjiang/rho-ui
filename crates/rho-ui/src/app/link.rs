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
//!
//! A page tries its own server's machine until a connection gets through,
//! whatever failed the tries but what trying can't fix
//! ([`DaemonTarget::redial`]), and at once when it comes back from behind
//! another tab, a freeze or a lost network ([`RhoApp::try_now`]).

use std::{rc::Rc, time::Duration};

use gpui_kit::{Context, Task, Window};
use rho_ui_core::{
    ConnectionFailure, Daemon, DaemonError, DaemonEvents, DaemonTarget, Redial, ServiceState,
    Start, DAEMON_RESTART_TIMEOUT, REDIAL_WAIT, RETRY_WAIT_MOST,
};
use web_time::{Instant, SystemTime};

use super::{pump, Ending, RhoApp};
use crate::machines::{Down, Hold, MachineId, MachineStatus};
use crate::session_view::Link;

/// How long a daemon that stopped is waited for where Rho's service starts
/// it: the service looks every minute, and a daemon takes at most
/// [`DAEMON_RESTART_TIMEOUT`] to answer.
pub(crate) const SERVICE_WAIT: Duration =
    DAEMON_RESTART_TIMEOUT.saturating_add(Duration::from_secs(60));

/// What connecting to a daemon came to.
pub(crate) type Connected = Result<(Daemon, DaemonEvents), DaemonError>;

/// Connects to `target`'s daemon, starting one if none runs as `start`
/// says.
pub(super) async fn connect(target: DaemonTarget, start: Start) -> Connected {
    match start {
        Start::IfNone => Daemon::connect(target).await,
        Start::Never => Daemon::connect_running(target).await,
    }
}

/// Tries to reach a machine again, one after another, until one gets
/// through.
pub(super) struct Redialing {
    /// Tells these from tries that took their place.
    token: Rc<()>,
    after: After,
    /// Whether the next try may start the daemon: until the machine answers
    /// the one who asked for it.
    start: Start,
    /// How long the next failure is waited out, where waits grow.
    wait: Duration,
    /// When the try under way began, in the app's time, which UI tests
    /// drive, and in wall time, as a laptop's sleep counts. `None` between
    /// tries.
    began: Option<(Instant, SystemTime)>,
    /// Stops them when dropped.
    task: Task<()>,
    /// The try these began beside. It may yet get through first.
    _beside: Option<Task<()>>,
}

/// What a machine is tried again after.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum After {
    /// Its link went down.
    Link(Down),
    /// Connecting to it failed. Its status says why, in the words of a
    /// failure of this kind.
    Unreached(Redial),
    /// Its daemon didn't come back from a restart, as its status says, in
    /// the words of a failure of this kind.
    NotBack(Redial),
    /// Its daemon stopped, and Rho's service there should have started it
    /// again by `until`. It says it stopped meanwhile, with Start.
    Stopped { until: Instant },
}

impl Redialing {
    /// How long to wait before the next try, now that one failed as `failed`
    /// says: until [`REDIAL_WAIT`] after the try began, or longer each time
    /// where the network keeps rho-ui from a machine it never reached.
    fn wait_after(&mut self, failed: Redial, now: Instant) -> Duration {
        let began = self.began.take();
        if let (After::Unreached(_), Redial::Again) = (self.after, failed) {
            let wait = self.wait.min(RETRY_WAIT_MOST);
            self.wait = wait * 2;
            return wait;
        }
        self.wait = REDIAL_WAIT;
        let took = began.map(|(began, _)| now.saturating_duration_since(began));
        REDIAL_WAIT.saturating_sub(took.unwrap_or_default())
    }

    /// Whether a try is under way that began within [`REDIAL_WAIT`] of
    /// `now`.
    #[cfg(any(target_family = "wasm", all(test, unix)))]
    fn just_began(&self, now: Instant) -> bool {
        self.began.is_some_and(|(began, wall)| {
            let wall = SystemTime::now().duration_since(wall).unwrap_or_default();
            now.saturating_duration_since(began).max(wall) < REDIAL_WAIT
        })
    }
}

impl RhoApp {
    /// Dials `machine`, whose link is `down`, again until a connection
    /// gets through, as [`Redial`] says, unless the connection numbered now
    /// ends first. The first try starts the daemon as `start` says. A try
    /// that stops the redial leaves a stalled link to recover by itself,
    /// unless it says to cut it ([`Redial::Cut`]); a dropped link is gone,
    /// so the machine says why, with Reconnect.
    fn redial(
        &mut self,
        machine: &MachineId,
        down: Down,
        start: Start,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.try_again(
            machine,
            After::Link(down),
            start,
            Duration::ZERO,
            window,
            cx,
        );
    }

    /// Tries `machine` again in `first`, and then on until a connection gets
    /// through or a try fails for good ([`Self::tried`]), in place of the
    /// tries going on. One of theirs under way goes on beside these where
    /// that costs the user nothing ([`DaemonTarget::is_tried_on`]), as a
    /// slow machine may be about to answer it.
    fn try_again(
        &mut self,
        machine: &MachineId,
        after: After,
        start: Start,
        first: Duration,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(target) = self.target(machine, cx) else {
            return;
        };
        let now = cx.background_executor().now();
        let Some(connection) = self.connection_mut(machine) else {
            return;
        };
        let beside = connection
            .redial
            .take()
            .filter(|_| target.is_tried_on())
            .map(|redial| redial.task);
        let (id, epoch) = (machine.clone(), connection.epoch);
        let token = Rc::new(());
        let ours = Rc::clone(&token);
        let task = cx.spawn_in(window, async move |this, cx| {
            let mut wait = first;
            loop {
                if !wait.is_zero() {
                    cx.background_executor().timer(wait).await;
                }
                let begun = this.update(cx, |this, cx| this.begin_try(&id, &ours, cx));
                let Ok(Some(start)) = begun else {
                    return;
                };
                let tried = connect(target.clone(), start).await;
                let next = this.update_in(cx, |this, window, cx| match tried {
                    Ok((daemon, events)) => {
                        this.got_through(&id, epoch, &daemon, events, window, cx);
                        None
                    }
                    Err(error) => this.tried(&id, &ours, &target, &error, window, cx),
                });
                match next {
                    Ok(Some(next)) => wait = next,
                    _ => return,
                }
            }
        });
        if let Some(connection) = self.connection_mut(machine) {
            connection.redial = Some(Redialing {
                token,
                after,
                start,
                wait: (first * 2).max(REDIAL_WAIT),
                began: first.is_zero().then(|| (now, SystemTime::now())),
                task,
                _beside: beside,
            });
        }
    }

    /// The tries of `machine` that `token` names, unless others took their
    /// place.
    fn redialing(&mut self, machine: &MachineId, token: &Rc<()>) -> Option<&mut Redialing> {
        self.connection_mut(machine)?
            .redial
            .as_mut()
            .filter(|redial| Rc::ptr_eq(&redial.token, token))
    }

    /// One of the tries of `machine` that `token` names begins now: whether
    /// it may start the daemon, or `None` if others took their place.
    fn begin_try(
        &mut self,
        machine: &MachineId,
        token: &Rc<()>,
        cx: &Context<'_, Self>,
    ) -> Option<Start> {
        let now = cx.background_executor().now();
        let redial = self.redialing(machine, token)?;
        redial.began = Some((now, SystemTime::now()));
        Some(redial.start)
    }

    /// One of the tries of `machine`, at `target`, that `token` names failed
    /// with `error`: how long to wait for the next, or `None` if that was
    /// the last.
    fn tried(
        &mut self,
        machine: &MachineId,
        token: &Rc<()>,
        target: &DaemonTarget,
        error: &DaemonError,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<Duration> {
        let now = cx.background_executor().now();
        let redial = self.redialing(machine, token)?;
        let after = redial.after;
        let failed = match after {
            After::Stopped { until } if now >= until => {
                if let Some(connection) = self.connection_mut(machine) {
                    connection.redial = None;
                }
                return None;
            }
            After::Stopped { .. } => error.redial_awaited(),
            _ => target.redial(error),
        };
        let ends = match (after, failed) {
            // The user asked for the daemon, and this is why it doesn't run.
            (After::Link(Down::Dropped), Redial::Later) => redial.start == Start::IfNone,
            (_, Redial::Again | Redial::Later) => false,
            (_, Redial::Stop | Redial::Cut) => true,
        };
        if ends {
            self.end_tries(machine, after, failed, error, window, cx);
            return None;
        }
        if failed == Redial::Later {
            redial.start = Start::Never;
        }
        let wait = redial.wait_after(failed, now);
        let (After::Unreached(said) | After::NotBack(said)) = after else {
            // A stalled link may yet move again, so it says only that.
            if after == After::Link(Down::Dropped) {
                let down = match error {
                    DaemonError::NotRunning(_) => Down::NoRho,
                    _ => Down::Dropped,
                };
                self.link_down(machine, down, Duration::ZERO, cx);
            }
            return Some(wait);
        };
        // Else it says already what the machine answered when asked to start
        // the daemon, which is more than that it doesn't answer since.
        if failed == Redial::Again || said != failed {
            let why = error.to_string().into();
            let status = match &mut redial.after {
                After::NotBack(said) => {
                    *said = failed;
                    MachineStatus::NotBack(why)
                }
                after => {
                    *after = After::Unreached(failed);
                    MachineStatus::Offline(why)
                }
            };
            self.set_status(machine, status, cx);
        }
        Some(wait)
    }

    /// The tries of `machine` end with `error`, which `failed` says what to
    /// do after. A stalled link is left to recover, unless it is to be cut.
    fn end_tries(
        &mut self,
        machine: &MachineId,
        after: After,
        failed: Redial,
        error: &DaemonError,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(connection) = self.connection_mut(machine) {
            connection.redial = None;
            // It runs again, so the machine says why it can't connect.
            if matches!(after, After::Stopped { .. }) {
                connection.ending = Ending::Unexpected;
            }
        }
        if let After::Link(Down::Stalled | Down::Silent) = after {
            if failed != Redial::Cut {
                // Nothing dials it any more, so the views offer to.
                self.link_down(machine, Down::Silent, Duration::ZERO, cx);
                return;
            }
            if self.cut_stalled(machine, cx).is_none() {
                return;
            }
        }
        self.failed(machine, error, window, cx);
    }

    /// Whether `machine` is being tried again.
    #[cfg(test)]
    pub(crate) fn is_tried_again(&self, machine: &MachineId) -> bool {
        self.connection(machine)
            .is_some_and(|connection| connection.redial.is_some())
    }

    /// The user's Reconnect. While `machine`'s link is redialed, it tries
    /// at once, in place of the try or the wait under way, and goes on
    /// trying as before if that fails. Where rho-ui redials until the
    /// daemon answers, the user's try starts one that doesn't run. A stalled
    /// link that nothing redials is cut first, so what waits on it goes
    /// again over the new one.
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
            Some(outage) if redialing => {
                let start = match self.target(machine, cx) {
                    Some(target) if target.is_tried_on() => Start::IfNone,
                    _ => Start::Never,
                };
                let down = match outage.down() {
                    Down::NoRho => Down::Dropped,
                    down => down,
                };
                self.redial(machine, down, start, window, cx);
            }
            Some(_) => {
                self.cut_stalled(machine, cx);
                self.connect(machine, window, cx);
            }
            None => self.connect(machine, window, cx),
        }
    }

    /// The page came back: it shows again after another tab did, runs again
    /// after the browser froze it, or has a network again. Each machine that
    /// waits for its next try is tried at once, and its waits start over. A
    /// try from before the page went may wait on a link that went meanwhile,
    /// so another begins beside it.
    #[cfg(any(target_family = "wasm", all(test, unix)))]
    pub(crate) fn try_now(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let now = cx.background_executor().now();
        let tried: Vec<_> = self
            .connections
            .iter_mut()
            .filter_map(|connection| {
                let redial = connection.redial.as_mut()?;
                redial.wait = REDIAL_WAIT;
                let waits = redial.began.is_none();
                let due = waits || !redial.just_began(now);
                due.then(|| {
                    (
                        connection.machine.clone(),
                        waits,
                        redial.after,
                        redial.start,
                    )
                })
            })
            .collect();
        for (machine, waits, after, start) in tried {
            let beside = self
                .target(&machine, cx)
                .is_some_and(|target| target.is_tried_on());
            if waits || beside {
                self.try_again(&machine, after, start, Duration::ZERO, window, cx);
            }
        }
    }

    /// Tries `machine`, connecting to which failed with `error`, again in
    /// the background until a connection gets through, where that may help:
    /// where the network is what failed, or [`DaemonTarget::is_tried_on`].
    /// Returns whether it does. While the network fails it, a try starts the
    /// daemon if none runs, as the one that failed did; one that didn't come
    /// back from a restart, or that the machine said doesn't run, is only
    /// waited for. Each wait is twice the last, from [`REDIAL_WAIT`] up to
    /// [`RETRY_WAIT_MOST`], or [`REDIAL_WAIT`] where the machine answers.
    /// Meanwhile the machine says why, as `failure` does, and
    /// Reconnect tries at once ([`Self::connect_now`], which starts this
    /// over if it fails). A try that fails for good ends it, for the user to
    /// fix. A daemon that stopped is waited for only where Rho's service
    /// starts it again, for [`SERVICE_WAIT`].
    pub(super) fn keep_trying(
        &mut self,
        machine: &MachineId,
        failure: &ConnectionFailure,
        error: &DaemonError,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Some(target) = self.target(machine, cx) else {
            return false;
        };
        let failed = target.redial(error);
        let serviced = self.machines.read(cx).service(machine) == Some(ServiceState::On);
        let (after, start) = match (failure, failed) {
            (ConnectionFailure::Stopped, _)
                if serviced && matches!(error.redial_awaited(), Redial::Again | Redial::Later) =>
            {
                let until = cx.background_executor().now() + SERVICE_WAIT;
                (After::Stopped { until }, Start::Never)
            }
            (ConnectionFailure::Failed(_), Redial::Again) => {
                (After::Unreached(failed), Start::IfNone)
            }
            (ConnectionFailure::Failed(_), Redial::Later) => {
                (After::Unreached(failed), Start::Never)
            }
            (ConnectionFailure::NotBack(_), Redial::Again | Redial::Later)
                if target.is_tried_on() =>
            {
                (After::NotBack(failed), Start::Never)
            }
            _ => return false,
        };
        self.try_again(machine, after, start, REDIAL_WAIT, window, cx);
        true
    }

    /// A try of `machine`, begun while connection `epoch` was current, got
    /// through: it takes over.
    fn got_through(
        &mut self,
        machine: &MachineId,
        epoch: u64,
        daemon: &Daemon,
        events: DaemonEvents,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let after = self
            .connection(machine)
            .and_then(|connection| connection.redial.as_ref())
            .map(|redial| redial.after);
        if matches!(
            after,
            Some(After::Unreached(_) | After::NotBack(_) | After::Stopped { .. })
        ) {
            self.set_link(machine, &Link::Reconnecting, window, cx);
            // Its drafts wait for it, rather than fail again.
            self.set_status(machine, MachineStatus::Connecting, cx);
        }
        self.take_over(machine, epoch, daemon, events, window, cx);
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
        self.redial(machine, Down::Dropped, Start::Never, window, cx);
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
        self.redial(machine, Down::Stalled, Start::Never, window, cx);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A machine is tried every second, counted from when the last try began,
    /// but one never reached waits longer each time for its network.
    #[test]
    fn waits_grow_only_for_the_network_of_a_machine_never_reached() {
        use Redial::{Again, Later};

        let now = Instant::now();
        let waits = |after, took, failures: &[Redial]| -> Vec<u128> {
            let mut redial = Redialing {
                token: Rc::new(()),
                after,
                start: Start::Never,
                wait: REDIAL_WAIT,
                began: None,
                task: Task::ready(()),
                _beside: None,
            };
            let mut wait = |&failed| {
                redial.began = Some((now, SystemTime::now()));
                redial.wait_after(failed, now + took).as_millis()
            };
            failures.iter().map(&mut wait).collect()
        };
        let link = After::Link(Down::Dropped);
        let (quick, slow) = (Duration::from_millis(300), Duration::from_secs(9));
        assert_eq!(waits(link, slow, &[Later, Again]), [0, 0]);
        assert_eq!(waits(link, quick, &[Later, Later, Again]), [700; 3]);
        let unreached = After::Unreached(Later);
        assert_eq!(
            waits(unreached, quick, &[Later, Later, Again, Again, Later]),
            [700, 700, 1000, 2000, 700]
        );
        let unreached = waits(After::Unreached(Again), quick, &[Again; 9]);
        assert_eq!(unreached[..3], [1000, 2000, 4000]);
        assert_eq!(unreached[7..], [128_000, 180_000]);
    }
}
