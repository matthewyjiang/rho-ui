//! One machine's connection over its life: dial, follow, and dial again.
//!
//! The phone's life is simpler than the desktop's: the app closes every
//! socket when it goes to the background ([`crate::Client::suspend`]) and
//! dials again when it comes back ([`crate::Client::resume_now`]). In
//! between, a connection that drops, or stalls on its heartbeat, is cut
//! and dialed again, with growing pauses; nothing keeps a stalled link alive
//! beside a fresh one. A connection that gets through attaches the open
//! sessions again, each from its cursor, before it reads the job list.
//!
//! ```text
//! Connecting ──ok──▶ Connected ──drop──▶ Reconnecting ──ok──▶ Connected
//!     │                  │stall                │
//!     │failed/15 s       ▼                     │failed
//!     ▼              Stalled ──▶ Reconnecting  ▼
//!  Failed ──network recovers──▶ Connected     Failed
//! ```

use std::{sync::Arc, time::Duration};

use rho_ui_core::{
    Circumstances, ConnectionFailure, Daemon, DaemonError, DaemonEvent, DaemonEvents, Redial,
    CONNECT_TIMEOUT, REDIAL_WAIT,
};
use tokio::{
    sync::{mpsc, Notify},
    task::JoinHandle,
    time::{sleep_until, Instant},
};

use crate::{
    client::{Inner, MachineLink},
    event::ConnectionState,
};

/// How long a first connect, or one the app asked for on resuming, waits
/// before showing the network error while it keeps trying:
/// rho-ui-core's [`CONNECT_TIMEOUT`] for one try, as the plan's 15 s, here
/// for all of them.
pub(crate) const FIRST_CONNECT_DEADLINE: Duration = CONNECT_TIMEOUT;

/// How a machine is dialed: rho-ui-core's [`REDIAL_WAIT`] and
/// [`FIRST_CONNECT_DEADLINE`],
/// which a test may shorten (`Client::set_timing`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Timing {
    pub(crate) redial_wait: Duration,
    pub(crate) first_connect: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            redial_wait: REDIAL_WAIT,
            first_connect: FIRST_CONNECT_DEADLINE,
        }
    }
}

/// What the app asks of a machine's connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    /// Dial again now, cutting any connection there is.
    ResumeNow,
    /// Close the connection, and dial nothing until [`Self::ResumeNow`].
    Suspend,
}

/// Why a connection ended.
enum Ended {
    /// It dropped, or was cut after it stalled: dial again.
    Dropped,
    /// The app asked to dial again now.
    Resume,
    /// The app went to the background.
    Suspend,
    /// The machine was removed, or the client dropped.
    Gone,
}

/// Runs `machine`'s connection until the machine is removed.
pub(crate) async fn drive(
    inner: Arc<Inner>,
    machine: Arc<MachineLink>,
    mut commands: mpsc::UnboundedReceiver<Command>,
) {
    let mut first = true;
    loop {
        let state = if first {
            ConnectionState::Connecting
        } else {
            ConnectionState::Reconnecting
        };
        machine.set_state(state);
        let timing = *inner
            .timing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let deadline = first.then(|| Instant::now() + timing.first_connect);
        let dialed = tokio::select! {
            dialed = dial(&machine, timing.redial_wait, deadline) => dialed,
            command = commands.recv() => match command {
                None => return,
                Some(Command::ResumeNow) => {
                    first = true;
                    continue;
                }
                Some(Command::Suspend) => {
                    if !suspended(&machine, &mut commands).await {
                        return;
                    }
                    first = true;
                    continue;
                }
            },
        };
        let ended = match dialed {
            Ok((daemon, events)) => run(&inner, &machine, daemon, events, &mut commands).await,
            Err(error) => {
                // The phone knows nothing more of the daemon than the error:
                // it neither stops nor restarts one.
                let failure = ConnectionFailure::of(&error, Circumstances::default());
                let state = ConnectionState::Failed { failure };
                machine.set_state(state);
                match commands.recv().await {
                    None => Ended::Gone,
                    Some(Command::ResumeNow) => Ended::Resume,
                    Some(Command::Suspend) => Ended::Suspend,
                }
            }
        };
        first = match ended {
            Ended::Dropped => false,
            Ended::Resume => true,
            Ended::Suspend => {
                if !suspended(&machine, &mut commands).await {
                    return;
                }
                true
            }
            Ended::Gone => return,
        };
    }
}

/// Waits, suspended, for the app to resume; `false` once the machine is
/// gone.
async fn suspended(machine: &MachineLink, commands: &mut mpsc::UnboundedReceiver<Command>) -> bool {
    machine.set_state(ConnectionState::Suspended);
    loop {
        match commands.recv().await {
            None => return false,
            Some(Command::ResumeNow) => return true,
            Some(Command::Suspend) => {}
        }
    }
}

/// A phone in use should wait at most one connect timeout for a bridge
/// that comes back without a route change, not the desktop's three minutes.
async fn dial(
    machine: &MachineLink,
    minimum: Duration,
    mut deadline: Option<Instant>,
) -> Result<(Daemon, DaemonEvents), DaemonError> {
    let mut wait = minimum;
    let mut began = Instant::now();
    let mut dialed = Daemon::connect_running(machine.target.clone()).await;
    while let Err(error) = &dialed {
        if error.redial() != Redial::Again {
            break;
        }
        let delay = wait;
        wait = (wait * 2).min(CONNECT_TIMEOUT);
        let next = async {
            pause(&machine.retry, began, minimum, delay).await;
            began = Instant::now();
            Daemon::connect_running(machine.target.clone()).await
        };
        tokio::pin!(next);
        dialed = if let Some(until) = deadline {
            tokio::select! {
                result = &mut next => result,
                () = sleep_until(until) => {
                    let failure = ConnectionFailure::of(error, Circumstances::default());
                    machine.set_state(ConnectionState::Failed { failure });
                    deadline = None;
                    next.await
                }
            }
        } else {
            next.await
        };
    }
    dialed
}

/// Repeated changes of route can't start more than one try per second.
async fn pause(retry: &Notify, began: Instant, minimum: Duration, wait: Duration) {
    tokio::select! {
        () = retry.notified() => sleep_until(began + minimum).await,
        () = sleep_until(began + wait) => (),
    }
}

/// Follows a connection until it ends: attaches the open sessions again
/// and reads the session list, while routing the daemon's events.
async fn run(
    inner: &Arc<Inner>,
    machine: &Arc<MachineLink>,
    daemon: Daemon,
    mut events: DaemonEvents,
    commands: &mut mpsc::UnboundedReceiver<Command>,
) -> Ended {
    let (open, generation) = machine.connected(daemon.clone());
    // Ends with the connection, or with this task when the machine goes.
    let sync = Aborting(inner.spawn(MachineLink::resync(
        Arc::clone(inner),
        Arc::clone(machine),
        daemon.clone(),
        open,
        generation,
    )));
    let ended = loop {
        tokio::select! {
            event = events.recv() => match event {
                None => break Ended::Dropped,
                Some(DaemonEvent::Stalled { .. }) => {
                    // Cut: its events end, and a fresh connection follows.
                    machine.set_state(ConnectionState::Stalled);
                    daemon.close();
                }
                Some(event) => machine.route(inner, &daemon, event),
            },
            command = commands.recv() => {
                daemon.close();
                break match command {
                    None => Ended::Gone,
                    Some(Command::ResumeNow) => Ended::Resume,
                    Some(Command::Suspend) => Ended::Suspend,
                };
            }
        }
    };
    drop(sync);
    machine.disconnected(inner);
    ended
}

/// A task that is aborted when this is dropped.
struct Aborting(JoinHandle<()>);

impl Drop for Aborting {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Route changes shorten this pause, never the next, and can't defeat
    /// the minimum spacing if the route flaps.
    #[tokio::test(start_paused = true)]
    async fn a_returning_route_wakes_only_the_current_wait() {
        let retry = Notify::new();
        for (signal, elapsed) in [(Some(3), 3), (Some(0), 1), (None, 8)] {
            let began = Instant::now();
            let wake = async {
                if let Some(seconds) = signal {
                    tokio::time::advance(Duration::from_secs(seconds)).await;
                    retry.notify_waiters();
                    retry.notify_waiters();
                }
            };
            tokio::join!(biased; pause(&retry, began, REDIAL_WAIT, Duration::from_secs(8)), wake);
            assert_eq!(began.elapsed(), Duration::from_secs(elapsed));
        }
    }
}
