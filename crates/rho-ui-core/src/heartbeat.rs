//! The daemon connection's heartbeat: whether anything still moves over
//! its TCP stream, as a plane's wifi may go dark under it for a while
//! without TCP noticing for minutes. A stream that moves nothing for a
//! while is stalled; connecting again then opens a fresh connection beside
//! it, and the stalled one can be cut at once ([`Pulse::cut`]). Both ways
//! to reach another machine have one: an ssh connection
//! (`ssh/connection.rs`) and a WebSocket bridge's (`bridge.rs`).
//!
//! What counts is the TCP stream's own traffic, under ssh or the
//! WebSocket: any byte read, as a keepalive's or a ping's answer, a window
//! adjust or the daemon's data, and a write that waited for room and then
//! went on, as only the host's acknowledgements make room. So a long
//! upload on a slow link counts as moving, though nothing is read while it
//! flushes.

use std::{
    future::Future,
    net::SocketAddr,
    pin::Pin,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Weak,
    },
    task::{Context, Poll},
    time::{Duration, SystemTime},
};

use futures::task::AtomicWaker;
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpStream, ToSocketAddrs},
    sync::watch,
};

use crate::exec::io;

/// When the daemon's connection counts as stalled: rho-ui asks the host
/// for an answer (a keepalive, or a ping) once nothing has moved for
/// `probe_after`, and a connection with nothing for `stall_after` is
/// stalled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Heartbeat {
    pub(crate) probe_after: Duration,
    pub(crate) stall_after: Duration,
}

impl Heartbeat {
    /// 2 s, then 5 s: a stall is a keepalive unanswered for 3 s. Of 150
    /// small round trips over ssh on emulated plane wifi (GEO, 3 % bursty
    /// loss), one took over 2 s; with the same loss spread evenly, none
    /// took over 2.8 s. A false alarm costs a connection opened beside
    /// the old one, which lets it go if the old one speaks first. The
    /// idle cost is a keepalive and its answer about every 2.8 s there:
    /// 0.74 and 0.78 kbit/s both ways over 60 s, against 0.14 and 0.15
    /// without the heartbeat.
    pub(crate) const DEFAULT: Self = Self {
        probe_after: Duration::from_secs(2),
        stall_after: Duration::from_secs(5),
    };

    /// How often the heartbeat looks at the connection: a stall is seen
    /// within a quarter of `probe_after` of its time, 0.5 s by default.
    fn tick(self) -> Duration {
        self.probe_after / 4
    }
}

/// When anything last moved over a connection's stream, whether it has
/// stalled, and a switch that cuts the stream.
#[derive(Debug)]
pub(crate) struct Pulse {
    /// When something last moved, in milliseconds of wall time: a laptop's
    /// sleep counts, which `Instant` leaves out on Linux and macOS.
    last: AtomicU64,
    /// How long nothing had moved when it stalled; `None` while it flows.
    stalled: watch::Sender<Option<Duration>>,
    cut: AtomicBool,
    reader: AtomicWaker,
    writer: AtomicWaker,
}

impl Pulse {
    pub(crate) fn new() -> Self {
        Self {
            last: AtomicU64::new(wall_millis()),
            stalled: watch::Sender::new(None),
            cut: AtomicBool::new(false),
            reader: AtomicWaker::new(),
            writer: AtomicWaker::new(),
        }
    }

    /// Something moved: the connection flows again if it had stalled.
    pub(crate) fn hear(&self) {
        self.last.store(wall_millis(), Ordering::Relaxed);
        self.stalled
            .send_if_modified(|stalled| stalled.take().is_some());
    }

    /// How long nothing has moved.
    fn quiet(&self) -> Duration {
        let last = self.last.load(Ordering::Relaxed);
        Duration::from_millis(wall_millis().saturating_sub(last))
    }

    /// Nothing has moved for `quiet`: the connection stalls, unless it
    /// had.
    fn stall(&self, quiet: Duration) {
        self.stalled.send_if_modified(|stalled| {
            let was = stalled.is_some();
            stalled.get_or_insert(quiet);
            !was
        });
    }

    /// Whether the connection is stalled now, for ssh, which shares a
    /// connection only while it flows.
    #[cfg(ssh)]
    pub(crate) fn is_stalled(&self) -> bool {
        self.stalled.borrow().is_some()
    }

    /// How long nothing had moved when the connection stalled, now and as
    /// it changes; `None` while it flows.
    pub(crate) fn watch(&self) -> watch::Receiver<Option<Duration>> {
        self.stalled.subscribe()
    }

    /// Fails the stream's reads and writes from now on, so ssh or the
    /// WebSocket ends the connection at once: what waits on it, as a
    /// request whose prompt is still going out, fails rather than wait for
    /// a dead link to time out.
    pub(crate) fn cut(&self) {
        self.cut.store(true, Ordering::Relaxed);
        self.reader.wake();
        self.writer.wake();
    }

    fn check_cut(&self) -> std::io::Result<()> {
        if self.cut.load(Ordering::Relaxed) {
            Err(std::io::ErrorKind::ConnectionAborted.into())
        } else {
            Ok(())
        }
    }
}

/// Milliseconds since the Unix epoch; 0 on a clock set before it.
fn wall_millis() -> u64 {
    let since = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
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
const SYN_WAIT: Duration = Duration::from_secs(3);

/// Opens TCP to `addrs`, dialing again every [`SYN_WAIT`] until the host
/// answers or refuses, with no delay on small writes, such as a
/// keystroke's or a request's, and watched by `pulse`. The caller bounds
/// how long it may take.
///
/// # Errors
///
/// Every address refused the connection, or `addrs` resolve to nothing.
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

/// Keeps `connection`'s [`Pulse`] as `heartbeat` says, on the I/O
/// runtime, while it is in use, until it closes or nothing holds it.
pub(crate) fn beat<C: Beating>(connection: &Arc<C>, heartbeat: Heartbeat) {
    let weak: Weak<C> = Arc::downgrade(connection);
    io().spawn(async move {
        let mut probe: Option<tokio::task::JoinHandle<()>> = None;
        loop {
            tokio::time::sleep(heartbeat.tick()).await;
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
            if quiet >= heartbeat.stall_after {
                pulse.stall(quiet);
            }
            let probing = probe.as_ref().is_some_and(|probe| !probe.is_finished());
            if quiet >= heartbeat.probe_after && !probing {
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
                let pulse = Arc::new(Pulse::new());
                let mut stream = Monitored::new(near, Arc::clone(&pulse));
                let heard = || pulse.last.load(Ordering::Relaxed);
                let opened = heard();
                // Past its first millisecond, so a write heard says so.
                tokio::time::sleep(Duration::from_millis(5)).await;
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
}
