//! The daemon connection's heartbeat: whether anything still moves over
//! its TCP stream, as a plane's wifi may go dark under it for a while
//! without TCP noticing for minutes. A stream that moves nothing for a
//! while is stalled; connecting again then opens a fresh connection beside
//! it, and the stalled one can be cut at once ([`Pulse::cut`]). Every way
//! to reach a machine over the network has one: an ssh connection
//! (`ssh/connection.rs`), a WebSocket bridge's (`bridge.rs`), and a page's
//! to `rho-ui serve`, whose browser shows it no TCP stream, so it beats by
//! rules of its own (`server/heartbeat.rs`).
//!
//! What counts is the TCP stream's own traffic, under ssh or the
//! WebSocket: any byte read, as a keepalive's or a ping's answer, a window
//! adjust or the daemon's data, and a write that waited for room and then
//! went on, as only the host's acknowledgements make room. So a long
//! upload on a slow link counts as moving, though nothing is read while it
//! flushes.

#[cfg(feature = "test-support")]
use std::sync::{Mutex, MutexGuard};
#[cfg(not(target_family = "wasm"))]
use std::{future::Future, net::SocketAddr, sync::Weak};
use std::{
    pin::Pin,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    task::{Context, Poll},
    time::Duration,
};

use futures::task::AtomicWaker;
#[cfg(not(target_family = "wasm"))]
use tokio::net::{TcpStream, ToSocketAddrs};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    sync::watch,
};
use web_time::SystemTime;

#[cfg(not(target_family = "wasm"))]
use crate::exec::io;

/// How long nothing may move before rho-ui asks the host for an answer (a
/// keepalive, or a ping). See [`STALL_AFTER`].
pub(crate) const PROBE_AFTER: Duration = Duration::from_secs(2);

/// How long nothing may move before the connection counts as stalled: a
/// keepalive unanswered for 3 s. Of 150 small round trips over ssh on
/// emulated plane wifi (GEO, 3 % bursty loss), one took over 2 s; with the
/// same loss spread evenly, none took over 2.8 s. A false alarm costs a
/// connection opened beside the old one, which lets it go if the old one
/// speaks first. The idle cost is a keepalive and its answer about every
/// 2.8 s there: 0.74 and 0.78 kbit/s both ways over 60 s, against 0.14 and
/// 0.15 without the heartbeat.
#[cfg(not(target_family = "wasm"))]
const STALL_AFTER: Duration = Duration::from_secs(5);

/// How often the heartbeat looks at the connection, so a stall is seen
/// within 0.5 s of its time.
pub(crate) const LOOK_EVERY: Duration = Duration::from_millis(500);

/// The clock a connection's heartbeat counts its quiet time on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Clock {
    /// Wall time: a laptop's sleep counts, which `Instant` leaves out on
    /// Linux and macOS.
    Wall,
    /// Time that passes only when a test says so.
    #[cfg(feature = "test-support")]
    Test(HeartbeatClock),
}

impl Clock {
    /// Now, in milliseconds.
    fn now(&self) -> u64 {
        match self {
            Self::Wall => wall_millis(),
            #[cfg(feature = "test-support")]
            Self::Test(clock) => clock.time().now,
        }
    }

    /// When what a connection just read, or found room for, counts as
    /// heard, given that it last heard something at `last`; `None` if it
    /// doesn't count.
    #[cfg_attr(
        not(feature = "test-support"),
        expect(
            unused_variables,
            clippy::unnecessary_wraps,
            reason = "only a test's clock silences connections"
        )
    )]
    fn heard(&self, last: u64) -> Option<u64> {
        match self {
            Self::Wall => Some(wall_millis()),
            #[cfg(feature = "test-support")]
            Self::Test(clock) => {
                // Read whole, so a test silencing the connection now comes
                // wholly before this or wholly after it.
                let time = *clock.time();
                let silenced = time.silent_before.is_some_and(|before| last < before);
                (!silenced).then_some(time.now)
            }
        }
    }
}

/// A clock for tests, in place of wall time, for the heartbeats of the
/// connections given it: it stands still until the test calls
/// [`Self::silence`], so none stalls because this machine is slow.
#[cfg(feature = "test-support")]
#[derive(Clone, Debug, Default)]
pub struct HeartbeatClock(Arc<Mutex<TestTime>>);

/// What a [`HeartbeatClock`] says.
#[cfg(feature = "test-support")]
#[derive(Clone, Copy, Debug, Default)]
struct TestTime {
    /// Now, in milliseconds.
    now: u64,
    /// Connections that last heard something before this hear nothing.
    silent_before: Option<u64>,
}

#[cfg(feature = "test-support")]
impl HeartbeatClock {
    /// Has every connection open on it now hear nothing for as long as it
    /// takes to stall, and nothing more until [`Self::resume`]: bytes that
    /// were on their way before their link went dark, which a slow machine
    /// may read only later, don't count. Connections opened after this are
    /// as any other. The test makes the link dark itself, first.
    pub fn silence(&self) {
        let mut time = self.time();
        time.advance(STALL_AFTER);
        time.silent_before = Some(time.now);
    }

    /// Has the connections [`Self::silence`] silenced hear again what
    /// comes. To call before their links are back, or the first word over
    /// them may go unheard.
    pub fn resume(&self) {
        self.time().silent_before = None;
    }

    fn time(&self) -> MutexGuard<'_, TestTime> {
        self.0
            .lock()
            .expect("the test clock's mutex is never held across a panic")
    }
}

#[cfg(feature = "test-support")]
impl TestTime {
    fn advance(&mut self, by: Duration) {
        self.now += u64::try_from(by.as_millis()).expect("a test's time fits in 64 bits");
    }
}

/// Whether both are the same clock, as clones are.
#[cfg(feature = "test-support")]
impl PartialEq for HeartbeatClock {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[cfg(feature = "test-support")]
impl Eq for HeartbeatClock {}

/// When anything last moved over a connection's stream, whether it has
/// stalled, and a switch that cuts the stream.
#[derive(Debug)]
pub(crate) struct Pulse {
    clock: Clock,
    /// When something last moved, in the clock's milliseconds.
    last: AtomicU64,
    /// How long nothing had moved when it stalled; `None` while it flows.
    stalled: watch::Sender<Option<Duration>>,
    /// Whether [`Self::cut`] ended the connection.
    cut: watch::Sender<bool>,
    reader: AtomicWaker,
    writer: AtomicWaker,
}

impl Pulse {
    pub(crate) fn new(clock: Clock) -> Self {
        Self {
            last: AtomicU64::new(clock.now()),
            clock,
            stalled: watch::Sender::new(None),
            cut: watch::Sender::new(false),
            reader: AtomicWaker::new(),
            writer: AtomicWaker::new(),
        }
    }

    /// Something moved: the connection flows again if it had stalled.
    pub(crate) fn hear(&self) {
        let Some(now) = self.clock.heard(self.last.load(Ordering::Relaxed)) else {
            return;
        };
        self.last.store(now, Ordering::Relaxed);
        self.stalled
            .send_if_modified(|stalled| stalled.take().is_some());
    }

    /// When something last moved, on the clock.
    pub(crate) fn last(&self) -> u64 {
        self.last.load(Ordering::Relaxed)
    }

    /// How long nothing has moved.
    pub(crate) fn quiet(&self) -> Duration {
        Duration::from_millis(self.clock.now().saturating_sub(self.last()))
    }

    /// Nothing has moved for `quiet`: the connection stalls, unless it
    /// had.
    pub(crate) fn stall(&self, quiet: Duration) {
        self.stalled.send_if_modified(|stalled| {
            let was = stalled.is_some();
            stalled.get_or_insert(quiet);
            !was
        });
    }

    /// Whether the connection is stalled now.
    pub(crate) fn is_stalled(&self) -> bool {
        self.stalled.borrow().is_some()
    }

    /// How long nothing had moved when the connection stalled, now and as
    /// it changes; `None` while it flows.
    pub(crate) fn watch(&self) -> watch::Receiver<Option<Duration>> {
        self.stalled.subscribe()
    }

    /// Waits until the connection stalls or is cut, for what doesn't watch
    /// its stream.
    pub(crate) async fn lost(&self) {
        let (mut stalled, mut cut) = (self.stalled.subscribe(), self.cut.subscribe());
        tokio::select! {
            _ = stalled.wait_for(Option::is_some) => {}
            _ = cut.wait_for(|&cut| cut) => {}
        }
    }

    /// Fails the stream's reads and writes from now on, so ssh or the
    /// WebSocket ends the connection at once: what waits on it, as a
    /// request whose prompt is still going out, fails rather than wait for
    /// a dead link to time out.
    pub(crate) fn cut(&self) {
        self.cut.send_replace(true);
        self.reader.wake();
        self.writer.wake();
    }

    /// Whether [`Self::cut`] ended the connection.
    pub(crate) fn is_cut(&self) -> bool {
        *self.cut.borrow()
    }

    fn check_cut(&self) -> std::io::Result<()> {
        if self.is_cut() {
            Err(std::io::ErrorKind::ConnectionAborted.into())
        } else {
            Ok(())
        }
    }
}

/// Milliseconds since the Unix epoch; 0 on a clock set before it.
fn wall_millis() -> u64 {
    let since = SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
}

/// How long one TCP connect may wait for the host's answer before it is
/// dialed again. A dial into a link that is down retries its SYN after 1,
/// 3 and 7 s, so a link that comes back would wait for the next of those;
/// dialing afresh every 3 s puts a SYN on the link within about a second
/// of its return. 3 s covers one lost SYN (Linux's first retry is at 1 s)
/// and a plane's round trip (764 ms at the median, 820 ms at p99 of 150
/// on emulated GEO wifi).
#[cfg(not(target_family = "wasm"))]
const SYN_WAIT: Duration = Duration::from_secs(3);

/// Opens TCP to `addrs`, dialing again every [`SYN_WAIT`] until the host
/// answers or refuses, with no delay on small writes, such as a
/// keystroke's or a request's, and watched by `pulse`. The caller bounds
/// how long it may take.
///
/// # Errors
///
/// Every address refused the connection, or `addrs` resolve to nothing.
#[cfg(not(target_family = "wasm"))]
pub(crate) async fn dial(
    addrs: impl ToSocketAddrs,
    pulse: Arc<Pulse>,
) -> std::io::Result<Monitored<TcpStream>> {
    let mut addrs: Vec<SocketAddr> = tokio::net::lookup_host(addrs).await?.collect();
    // Dial again each time, rather than wait out the SYN's backoff, from
    // the next address: the first may be one that never answers.
    let stream = loop {
        let dialed = TcpStream::connect(addrs.as_slice());
        if let Ok(connected) = tokio::time::timeout(SYN_WAIT, dialed).await {
            break connected?;
        }
        addrs.rotate_left(1);
    };
    let _ = stream.set_nodelay(true);
    Ok(Monitored::new(stream, pulse))
}

/// A connection's TCP stream, which tells its [`Pulse`] what moves.
#[derive(Debug)]
pub(crate) struct Monitored<S> {
    stream: S,
    pulse: Arc<Pulse>,
    /// Whether the last write waited for room.
    blocked: bool,
}

impl<S> Monitored<S> {
    pub(crate) fn new(stream: S, pulse: Arc<Pulse>) -> Self {
        Self {
            stream,
            pulse,
            blocked: false,
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Monitored<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        self.pulse.reader.register(cx.waker());
        self.pulse.check_cut()?;
        let before = buf.filled().len();
        let read = Pin::new(&mut self.stream).poll_read(cx, buf);
        if matches!(read, Poll::Ready(Ok(()))) && buf.filled().len() > before {
            self.pulse.hear();
        }
        read
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Monitored<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        self.pulse.writer.register(cx.waker());
        self.pulse.check_cut()?;
        let written = Pin::new(&mut self.stream).poll_write(cx, buf);
        match written {
            Poll::Pending => self.blocked = true,
            // Room for a write that waited: the host acknowledged data.
            Poll::Ready(Ok(n)) if n > 0 && std::mem::take(&mut self.blocked) => {
                self.pulse.hear();
            }
            Poll::Ready(_) => self.blocked = false,
        }
        written
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        self.pulse.writer.register(cx.waker());
        self.pulse.check_cut()?;
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// A connection with a heartbeat: what [`beat`] watches.
#[cfg(not(target_family = "wasm"))]
pub(crate) trait Beating: Send + Sync + 'static {
    /// What moves over it, and whether it stalled.
    fn pulse(&self) -> &Pulse;
    /// Whether it is gone, which ends its heartbeat.
    fn is_closed(&self) -> bool;
    /// Whether anything waits on it now. A connection lingering for the
    /// next user, as an ssh connection does, is let be.
    fn is_in_use(&self) -> bool;
    /// Asks the host for an answer, which is read off the stream and so
    /// counts. A stalled host may never answer; the connection's end then
    /// ends the wait.
    fn probe(self: Arc<Self>) -> impl Future<Output = ()> + Send;
}

/// Keeps `connection`'s [`Pulse`] on its clock, on the I/O runtime, while
/// it is in use, until it closes or nothing holds it: probes the host
/// after [`PROBE_AFTER`] with nothing, and stalls after [`STALL_AFTER`].
#[cfg(not(target_family = "wasm"))]
pub(crate) fn beat<C: Beating>(connection: &Arc<C>) {
    let weak: Weak<C> = Arc::downgrade(connection);
    io().spawn(async move {
        let mut probe: Option<tokio::task::JoinHandle<()>> = None;
        loop {
            tokio::time::sleep(LOOK_EVERY).await;
            let Some(connection) = weak.upgrade() else {
                return;
            };
            if connection.is_closed() {
                return;
            }
            if !connection.is_in_use() {
                continue;
            }
            let pulse = connection.pulse();
            let quiet = pulse.quiet();
            if quiet >= STALL_AFTER {
                pulse.stall(quiet);
            }
            let probing = probe.as_ref().is_some_and(|probe| !probe.is_finished());
            if quiet >= PROBE_AFTER && !probing {
                // Its own task, as the answer may never come.
                probe = Some(io().spawn(connection.probe()));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;

    /// A write that waited for room counts once the other end reads, as
    /// on a slow link the host's acknowledgements make room; a write that
    /// finds room at once, as into a link gone dark, doesn't.
    #[test]
    fn only_a_write_that_waited_and_then_went_on_counts() {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime")
            .block_on(async {
                let (near, mut far) = tokio::io::duplex(64);
                let pulse = Arc::new(Pulse::new(Clock::Wall));
                let mut stream = Monitored::new(near, Arc::clone(&pulse));
                let heard = || pulse.last.load(Ordering::Relaxed);
                // Heard last at the epoch, so a write heard now says so.
                pulse.last.store(0, Ordering::Relaxed);
                let opened = heard();
                stream
                    .write_all(&[0; 64])
                    .await
                    .expect("room for one write");
                assert_eq!(heard(), opened, "a write into room");

                let mut writing = Box::pin(stream.write_all(&[0; 64]));
                assert!(futures::poll!(writing.as_mut()).is_pending(), "no room");
                assert_eq!(heard(), opened, "still waiting");
                let mut read = [0; 64];
                far.read_exact(&mut read).await.expect("the first write");
                writing.await.expect("room once read");
                assert_ne!(heard(), opened, "it went on");
            });
    }

    /// How long a test waits on a heartbeat before it fails: far longer
    /// than its next look, [`LOOK_EVERY`] away.
    const WAIT: Duration = Duration::from_secs(10);

    /// A connection that is only its pulse, whose host never answers the
    /// probes it counts.
    struct Quiet {
        pulse: Pulse,
        probes: watch::Sender<usize>,
    }

    impl Quiet {
        fn new(clock: Clock) -> Arc<Self> {
            Arc::new(Self {
                pulse: Pulse::new(clock),
                probes: watch::Sender::new(0),
            })
        }
    }

    impl Beating for Quiet {
        fn pulse(&self) -> &Pulse {
            &self.pulse
        }

        fn is_closed(&self) -> bool {
            false
        }

        fn is_in_use(&self) -> bool {
            true
        }

        async fn probe(self: Arc<Self>) {
            self.probes.send_modify(|probes| *probes += 1);
        }
    }

    /// The heartbeat the app runs, on wall time, stalls a connection whose
    /// last word is long past, as after a laptop's sleep. The other tests
    /// of a stall run on a [`HeartbeatClock`].
    #[test]
    fn a_long_quiet_connection_stalls_on_wall_time() {
        let quiet = Quiet::new(Clock::Wall);
        // Heard last at the epoch.
        quiet.pulse.last.store(0, Ordering::Relaxed);
        let mut stalls = quiet.pulse.watch();
        beat(&quiet);
        let stalled = io().block_on(crate::exec::within(WAIT, stalls.wait_for(Option::is_some)));
        assert!(matches!(stalled, Ok(Ok(_))), "no stall within {WAIT:?}");
    }

    /// What only waits on a connection hears that it was cut, which stalls
    /// nothing.
    #[test]
    fn a_cut_connection_is_lost() {
        let pulse = Pulse::new(Clock::Wall);
        let lost = async { tokio::join!(pulse.lost(), async { pulse.cut() }) };
        let told = io().block_on(crate::exec::within(WAIT, lost));
        assert!(told.is_ok(), "not told within {WAIT:?}");
    }

    /// A quiet connection is probed before it counts as stalled, so an
    /// idle one, whose host answers the probe, never does.
    #[test]
    fn a_quiet_connection_is_probed_before_it_stalls() {
        let clock = HeartbeatClock::default();
        let quiet = Quiet::new(Clock::Test(clock.clone()));
        let mut probes = quiet.probes.subscribe();
        beat(&quiet);
        clock.time().advance(PROBE_AFTER);
        let asked = io().block_on(crate::exec::within(WAIT, probes.wait_for(|&n| n > 0)));
        assert!(matches!(asked, Ok(Ok(_))), "no probe within {WAIT:?}");
        assert_eq!(*quiet.pulse.watch().borrow(), None, "stalled already");
    }
}
