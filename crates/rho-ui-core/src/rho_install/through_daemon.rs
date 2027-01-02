//! Updating rho through its daemon, which runs rho's updater itself
//! (`rho/daemon/update`, rho 3.11 on), and moves onto the rho it installed
//! once it has said what it did (`rho/daemon/update/result`). It goes over
//! whatever reaches the daemon: its WebSocket bridge; a [`Link`], which is
//! ssh or `rho-ui serve`; or its socket on this machine, where it also
//! updates a Scoop install, which `rho update` can't: Scoop skips an app
//! while a program runs from its folder, as that `rho update` does
//! (rho#2386).
//!
//! Whether a newer rho is out there is the daemon's to say too
//! (`rho/daemon/update/check`), which looks it up on GitHub at each ask.
//!
//! The update, and the check, get a connection of their own, which a
//! daemon older than rho-ui still serves after refusing its hello for its
//! version: that is when an update is needed. rho-protocol's
//! `Client::handshake_or_refused` takes no handshake options, so this
//! connection asks for no zstd; it carries the updater's output alone.

mod told;

#[cfg(local)]
use std::path::Path;
use std::{
    future::{pending, Future},
    io,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

use futures::{channel::mpsc::UnboundedSender, future::BoxFuture, FutureExt as _};
use rho_protocol::{
    methods, Client, ClientError, DaemonFeature, DaemonUpdateCheck, DaemonUpdateCheckParams,
    DaemonUpdateParams, DaemonUpdateResponse, DaemonUpdateResultParams, Handshaken, HostStreamId,
    HostStreamReadParams, HostStreamReadResponse, RefusedClient, RefusedConnection, ReleaseChannel,
    UpdateOutcome, UpdateRestarting, VersionFix,
};
#[cfg(local)]
use rho_protocol::{LocalDaemon, LocalDaemonError};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    sync::watch,
};

pub(super) use told::Told;

use super::{DaemonUpdate, RhoCheck, RhoSwitch, UpdateProgress};
#[cfg(not(target_family = "wasm"))]
use crate::{bridge, BridgeTarget};
use crate::{
    connection::RESTART_DEADLINE,
    daemon::{self, DaemonStream, Start, Wire},
    exec,
    host::{self, HostError, READ_BYTES},
    link::Link,
    setup, DaemonError, LinkedTarget,
};
#[cfg(local)]
use crate::{platform, DaemonTarget};

/// How long the update waits for a daemon that said it restarts now to
/// close the connection, so that rho-ui then connects to the new one,
/// not the old: as long as an app waits for a restarted daemon to answer
/// again. A daemon that takes longer is connected to anyway, as after any
/// restart.
const RESTART_CLOSE: Duration = RESTART_DEADLINE;

/// How a daemon answered on a connection of its own, and what resolves once
/// that closes; `None` when none answers there.
type Opened = Option<(Hello, Closed)>;

/// How long a link has been quiet, from its heartbeat; `None` for this
/// machine, which has none.
type Stalls = Option<watch::Receiver<Option<Duration>>>;

/// Updates rho through the daemon that `opened` reaches, `where_` in words
/// for an error, sending its progress to `progress`, and switches it to the
/// releases of `switch`, if any. `None` when none can.
/// The caller keeps the link whose `stalls` these are.
///
/// # Errors
///
/// `opened`'s; the update's; [`DaemonError::Offline`] once the link went
/// quiet.
async fn update_over(
    opened: impl Future<Output = Result<Opened, DaemonError>>,
    stalls: Stalls,
    where_: &str,
    switch: Option<ReleaseChannel>,
    progress: &UnboundedSender<UpdateProgress>,
) -> Result<Option<DaemonUpdate>, DaemonError> {
    let updated = async {
        let Some((hello, closed)) = opened.await? else {
            return Ok(None);
        };
        let ran = update(hello, switch, progress).await?;
        Ok(ran.map(|ran| (ran, closed)))
    };
    let updated = tokio::select! {
        updated = updated => updated,
        () = stalled(stalls.clone()) => Err(went_quiet(where_, "update")),
    };
    let Some((ran, closed)) = updated? else {
        return Ok(None);
    };
    let closed = async {
        tokio::select! {
            () = closed => {},
            () = stalled(stalls) => {},
        }
    };
    Ok(Some(ran.moved(closed, progress).await))
}

/// Asks the daemon that `opened` reaches whether a newer rho is out, or
/// what switching to the releases of `switch` would install, as
/// [`update_over`] has it update. `None` when none answers there.
///
/// # Errors
///
/// As [`update_over`]'s.
async fn check_over(
    opened: impl Future<Output = Result<Opened, DaemonError>>,
    stalls: Stalls,
    where_: &str,
    switch: Option<ReleaseChannel>,
) -> Result<Option<Told>, DaemonError> {
    let checked = async {
        Ok(match opened.await? {
            Some((hello, _)) => Some(check(hello, switch).await),
            None => None,
        })
    };
    tokio::select! {
        checked = checked => checked,
        () = stalled(stalls) => Err(went_quiet(where_, "check")),
    }
}

/// Updates the rho the daemon behind `target`'s bridge runs, or switches it
/// to the releases of `switch`, sending its
/// progress to `progress` as it comes. Returns once the daemon said what
/// the update did, and, when it restarts onto the new rho at once, or
/// refused rho-ui for being older, has closed the connection: rho-ui then
/// connects to the new daemon. One that waits for work in progress before
/// it restarts, and accepted rho-ui, says so in its status.
///
/// # Errors
///
/// The daemon's words, with the end of what the updater printed, when the
/// update failed; [`DaemonError::Unreachable`] for a daemon that can't
/// update rho, as before 3.11; [`DaemonError::Offline`] once the bridge's
/// link went quiet; else why the bridge couldn't be reached.
pub async fn update_through_bridge(
    target: impl Into<Unscripted>,
    switch: Option<ReleaseChannel>,
    progress: UnboundedSender<UpdateProgress>,
) -> Result<DaemonUpdate, DaemonError> {
    let target = target.into();
    exec::on_io(async move {
        let where_ = target.where_();
        let (opened, wire) = target.hello(&where_).await?;
        update_over(opened, wire.stalls(), &where_, switch, &progress)
            .await?
            .ok_or_else(|| {
                DaemonError::Unreachable("Rho there is too old to update from here".into())
            })
    })
    .await?
}

/// Updates the rho `rho` names on the machine `link` reaches through the
/// daemon there, as [`update_through_bridge`] does over a bridge. `None`
/// when none can: none answers there, or it is from before rho 3.11, or, in
/// a browser, it refused rho-ui for being older ([`handshake`]).
///
/// # Errors
///
/// As [`update_through_bridge`]'s, but for the bridge's; a machine that
/// can't be reached is `None`, as what the caller then runs says why.
pub(super) async fn update_through_link(
    link: Link,
    rho: String,
    switch: Option<ReleaseChannel>,
    progress: UnboundedSender<UpdateProgress>,
) -> Result<Option<DaemonUpdate>, DaemonError> {
    exec::on_io(async move {
        let where_ = format!("on {}", link.name());
        // Boxed, as what holds it moves it: it is some 16 kB.
        let opened = Box::pin(hello_there(&link, &rho));
        update_over(opened, link.stalls(), &where_, switch, &progress).await
    })
    .await?
}

/// Updates this machine's rho through `daemon`'s, at its rho home or
/// socket, as [`update_through_bridge`] does over a bridge. `None` when
/// none can: nothing listens there, or the daemon is from before rho 3.11.
///
/// # Errors
///
/// The daemon's words, with the end of what the updater printed, when the
/// update failed; else why the daemon couldn't be reached or asked.
#[cfg(local)]
pub(super) async fn update_through_local(
    daemon: DaemonTarget,
    switch: Option<ReleaseChannel>,
    progress: UnboundedSender<UpdateProgress>,
) -> Result<Option<DaemonUpdate>, DaemonError> {
    exec::on_io(
        async move { update_over(hello_here(&daemon), None, "here", switch, &progress).await },
    )
    .await?
}

/// Asks the daemon behind `target`'s bridge whether a newer rho is out.
/// The daemon looks it up on GitHub at each ask, so a caller asks when the
/// user looks, never on a timer. A daemon that accepted rho-ui answers
/// what a check of rho there finds, as `rho update --check` over ssh does:
/// [`Update::Unknown`] when its lookup failed, [`Update::CantCheck`] when it
/// can't, as rho 3.11.0. One that refused rho-ui for being older answers
/// `None` when it can't check, as it names no rho version.
///
/// # Errors
///
/// Why a lookup on a refused connection failed; [`DaemonError::Offline`]
/// once the bridge's link went quiet; [`DaemonError::Incompatible`] for a
/// daemon newer than rho-ui; else why the bridge couldn't be reached.
pub async fn check_through_bridge(
    target: impl Into<Unscripted>,
) -> Result<Option<RhoCheck>, DaemonError> {
    Told::check(ask_bridge(target.into(), None).await?)
}

/// Asks the daemon behind `target`'s bridge what switching its machine to
/// the releases of `channel` would do.
///
/// # Errors
///
/// As [`check_through_bridge`]'s, and why its lookup failed.
pub async fn check_switch_through_bridge(
    target: impl Into<Unscripted>,
    channel: ReleaseChannel,
) -> Result<RhoSwitch, DaemonError> {
    Told::switch(ask_bridge(target.into(), Some(channel)).await?, channel)
}

/// What the daemon behind `target`'s bridge says to a check.
async fn ask_bridge(
    target: Unscripted,
    switch: Option<ReleaseChannel>,
) -> Result<Option<Told>, DaemonError> {
    exec::on_io(async move {
        let where_ = target.where_();
        let (opened, wire) = target.hello(&where_).await?;
        check_over(opened, wire.stalls(), &where_, switch).await
    })
    .await?
}

/// Asks the daemon of the rho `rho` names on the machine `link` reaches
/// whether a newer rho is out, or what switching to the releases of `switch`
/// would do; `None` when none answers there.
///
/// # Errors
///
/// As [`check_through_bridge`]'s, but for the bridge's.
pub(super) async fn check_through_link(
    link: Link,
    rho: String,
    switch: Option<ReleaseChannel>,
) -> Result<Option<Told>, DaemonError> {
    exec::on_io(async move {
        let link = link.watched();
        let where_ = format!("on {}", link.name());
        let opened = Box::pin(hello_there(&link, &rho));
        check_over(opened, link.stalls(), &where_, switch).await
    })
    .await?
}

/// Asks this machine's daemon, at `daemon`'s rho home or socket, whether a
/// newer rho is out, or what switching to the releases of `switch` would do;
/// `None` when nothing listens there.
///
/// # Errors
///
/// As [`check_through_bridge`]'s, but for the bridge's.
#[cfg(local)]
pub(super) async fn check_through_local(
    daemon: DaemonTarget,
    switch: Option<ReleaseChannel>,
) -> Result<Option<Told>, DaemonError> {
    exec::on_io(async move { check_over(hello_here(&daemon), None, "here", switch).await }).await?
}

/// Asks the daemon that answered `hello` whether a newer rho is out, or
/// what switching to the releases of `switch` would install.
async fn check(hello: Hello, switch: Option<ReleaseChannel>) -> Told {
    let current = match &hello {
        Hello::Accepted { version, .. } => Some(version.clone()),
        _ => None,
    };
    let Some(checker) = Updater::of(hello, Asks::Check, switch) else {
        return Told::CantTell { current };
    };
    match checker.check(switch).await {
        Ok(check) => Told::Found(check),
        Err(error) => Told::Failed { current, error },
    }
}

/// Resolves once a link's heartbeat, whose `stalls` these are, finds it
/// quiet: a dead link leaves a request unanswered until the OS gives up on
/// it, minutes on. Never, for a link without one.
async fn stalled(stalls: Stalls) {
    match stalls {
        Some(mut stalls) => {
            let _ = stalls.wait_for(Option::is_some).await;
        }
        None => pending().await,
    }
}

/// Why `what` didn't end: the link to the daemon `where_` went quiet.
fn went_quiet(where_: &str, what: &str) -> DaemonError {
    DaemonError::Offline(format!(
        "the link to Rho {where_} went quiet during the {what}"
    ))
}

/// A daemon behind a bridge, where rho-ui runs no script, so only the
/// daemon can check for and install a newer rho.
#[derive(Clone, Debug)]
pub enum Unscripted {
    /// This app reaches the bridge itself.
    #[cfg(not(target_family = "wasm"))]
    Bridge(BridgeTarget),
    /// A `rho-ui serve` reaches it.
    Linked(LinkedTarget),
}

#[cfg(not(target_family = "wasm"))]
impl From<BridgeTarget> for Unscripted {
    fn from(target: BridgeTarget) -> Self {
        Self::Bridge(target)
    }
}

impl From<LinkedTarget> for Unscripted {
    fn from(target: LinkedTarget) -> Self {
        Self::Linked(target)
    }
}

impl Unscripted {
    /// Where the daemon is, in words for an error.
    fn where_(&self) -> String {
        match self {
            #[cfg(not(target_family = "wasm"))]
            Self::Bridge(target) => format!("behind the bridge at {}", target.address()),
            Self::Linked(target) => target.where_(),
        }
    }

    /// Opens a connection of its own to the daemon, `where_`, which `Wire`
    /// carries, and says hello on it once polled.
    ///
    /// # Errors
    ///
    /// Why the bridge couldn't be reached.
    async fn hello<'a>(
        &self,
        where_: &'a str,
    ) -> Result<
        (
            impl Future<Output = Result<Opened, DaemonError>> + use<'a>,
            Wire,
        ),
        DaemonError,
    > {
        let (stream, wire): (Box<dyn DaemonStream + Unpin>, Wire) = match self {
            #[cfg(not(target_family = "wasm"))]
            Self::Bridge(target) => {
                let (stream, wire) = bridge::open(target).await?;
                (Box::new(stream), Wire::Bridge(wire))
            }
            Self::Linked(target) => {
                let (stream, link) = target.open().await?;
                (Box::new(stream), Wire::Server(link))
            }
        };
        let opened = async move { hello_over(stream, where_).await.map(Some) };
        Ok((opened, wire))
    }
}

/// Resolves once a connection to the daemon has closed.
type Closed = BoxFuture<'static, ()>;

/// Says hello to the daemon `daemon` reaches on this machine, at its rho
/// home or socket, on a connection of its own, and says what resolves once
/// that closes. `None` when nothing listens there, as when no daemon runs
/// or rho isn't installed, and for a target elsewhere, which only a home or
/// a socket here is not.
///
/// A home's daemon is reached through rho-protocol's `LocalDaemon`, as the
/// app's own connection is: on Windows it refuses a pipe another user made,
/// and waits out one whose instances are all taken. `LocalDaemon` keeps no
/// connection the daemon refused, though, so for one that refused rho-ui
/// for its version, which may still serve the update, this connects to the
/// pipe again itself, without those, moments after `LocalDaemon` found it
/// this user's.
///
/// # Errors
///
/// Why a daemon there couldn't be reached, or answered as one newer than
/// rho-ui that serves it nothing.
#[cfg(local)]
async fn hello_here(daemon: &DaemonTarget) -> Result<Opened, DaemonError> {
    let home = match daemon {
        DaemonTarget::Home { home, .. } => LocalDaemon::new(home),
        DaemonTarget::Socket(socket) => return hello_at(socket).await,
        _ => return Ok(None),
    };
    let Some(endpoint) = home.endpoint().map_err(|error| unreachable(&error))? else {
        return Ok(None);
    };
    let where_ = format!("at {}", endpoint.socket.display());
    let connected = exec::within(daemon::HANDSHAKE_DEADLINE, home.connect(daemon::hello()))
        .await
        .map_err(|_| late(&where_))?;
    match connected {
        Ok(Some((client, mut notifications, hello))) => {
            let closed = async move { while notifications.recv().await.is_some() {} };
            let version = hello.daemon.version;
            Ok(Some((Hello::Accepted { client, version }, closed.boxed())))
        }
        Ok(None) => Ok(None),
        Err(LocalDaemonError::Handshake(ClientError::VersionMismatch(_))) => {
            hello_at(&endpoint.socket).await
        }
        Err(LocalDaemonError::Handshake(error)) => read_hello(Err(error)).map(|_| None),
        Err(error) => Err(unreachable(&error)),
    }
}

/// Says hello to the daemon of the rho `rho` names on the machine `link`
/// reaches, on a connection of its own to the socket that rho says it
/// listens on, and says what resolves once that closes. `None` when none
/// answers there: no daemon runs, rho isn't there, or neither can be
/// reached.
///
/// # Errors
///
/// As [`handshake`]'s.
async fn hello_there(link: &Link, rho: &str) -> Result<Opened, DaemonError> {
    let Ok(setup) = setup::run(link, rho, Start::Never).await else {
        return Ok(None);
    };
    let socket = &setup.socket;
    let where_ = format!("at {socket} on {}", link.name());
    match link {
        #[cfg(ssh)]
        Link::Ssh(ssh) => match ssh.open_socket(socket).await {
            Ok(stream) => hello_over(stream, &where_).await.map(Some),
            Err(_) => Ok(None),
        },
        Link::Server(server) => match server.socket(socket).await {
            Ok(stream) => hello_over(stream, &where_).await.map(Some),
            Err(_) => Ok(None),
        },
    }
}

/// Says hello to the daemon `where_` over `stream`, and says what resolves
/// once that closes.
///
/// # Errors
///
/// As [`handshake`]'s.
async fn hello_over<S>(stream: S, where_: &str) -> Result<(Hello, Closed), DaemonError>
where
    S: DaemonStream + Unpin,
{
    let stream = Closes::new(stream);
    let closed = stream.closed().boxed();
    Ok((handshake(stream, where_).await?, closed))
}

/// [`hello_here`] for the daemon listening on `socket`, connected to
/// directly.
///
/// # Errors
///
/// As [`hello_here`]'s.
#[cfg(local)]
async fn hello_at(socket: &Path) -> Result<Opened, DaemonError> {
    let stream = match platform::endpoint::connect(socket).await {
        Ok(stream) => stream,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None);
        }
        Err(error) => {
            return Err(DaemonError::Unreachable(format!(
                "couldn't reach Rho at {}: {error}",
                socket.display()
            )))
        }
    };
    hello_over(stream, &format!("at {}", socket.display()))
        .await
        .map(Some)
}

/// Why a daemon on this machine couldn't be reached, in rho-protocol's
/// words, which name the socket or command.
#[cfg(local)]
fn unreachable(error: &LocalDaemonError) -> DaemonError {
    DaemonError::Unreachable(error.to_string())
}

/// The daemon `where_` (as in "Rho at …") didn't answer the
/// hello in time.
fn late(where_: &str) -> DaemonError {
    DaemonError::Unreachable(format!(
        "Rho {where_} didn't answer within {} s",
        daemon::HANDSHAKE_DEADLINE.as_secs()
    ))
}

/// Says hello to the daemon over `stream`, which answers from `where_`, in
/// time, accepting it or refusing it.
///
/// # Errors
///
/// As [`read_hello`]'s, or the daemon didn't answer in time.
async fn handshake(stream: impl DaemonStream, where_: &str) -> Result<Hello, DaemonError> {
    #[cfg(not(target_family = "wasm"))]
    let handshaken = Client::handshake_or_refused(stream, daemon::hello());
    // `handshake_or_refused` spawns on Tokio, which a browser lacks, so here
    // a daemon that refuses rho-ui for being older is `Hello::Nothing`, and
    // `rho update` updates it, showing no progress. Once rho-protocol has a
    // `_with_io` twin of it, as `handshake_with_io` is of `handshake`, that
    // goes here, and such a daemon updates itself as elsewhere.
    #[cfg(target_family = "wasm")]
    let handshaken = async move {
        let (handshake, io) = Client::handshake_with_io(stream, daemon::hello());
        exec::spawn_io(io);
        let (client, notifications, hello) = handshake.await?;
        Ok(Handshaken::Accepted(client, notifications, Box::new(hello)))
    };
    let handshaken = exec::within(daemon::HANDSHAKE_DEADLINE, handshaken)
        .await
        .map_err(|_| late(where_))?;
    read_hello(handshaken)
}

/// How a daemon answered rho-ui's hello on a connection for the update or
/// the check.
enum Hello {
    /// It accepted rho-ui, and runs rho `version`.
    Accepted { client: Client, version: String },
    /// It refused rho-ui for its version, keeping the connection for what
    /// `serves` says: one older than rho-ui, or, from rho 4.0, newer.
    Refused {
        client: RefusedClient,
        serves: RefusedConnection,
    },
    /// It refused rho-ui for being older and kept nothing, as before rho
    /// 3.11, or answered in a way this rho-ui doesn't know.
    Nothing,
}

/// How the daemon answered, from what `Client::handshake_or_refused` got.
///
/// # Errors
///
/// The refusal of a daemon newer than rho-ui that serves it nothing; else
/// why the hello failed.
fn read_hello(handshaken: Result<Handshaken, ClientError>) -> Result<Hello, DaemonError> {
    match handshaken {
        Ok(Handshaken::Accepted(client, _, hello)) => Ok(Hello::Accepted {
            client,
            version: hello.daemon.version,
        }),
        Ok(Handshaken::Refused(client, refusal)) => Ok(refusal
            .connection
            .map_or(Hello::Nothing, |serves| Hello::Refused { client, serves })),
        Err(ClientError::VersionMismatch(mismatch)) if mismatch.fix == VersionFix::UpdateClient => {
            Err(DaemonError::Incompatible(mismatch))
        }
        Ok(_) | Err(ClientError::VersionMismatch(_)) => Ok(Hello::Nothing),
        Err(error) => Err(error.into()),
    }
}

/// Runs the update on the connection to the daemon that answered `hello`,
/// switching it to the releases of `switch`, if any, and sending its output
/// to `progress`. `None` when the daemon can't, as before rho 3.11.
async fn update(
    hello: Hello,
    switch: Option<ReleaseChannel>,
    progress: &UnboundedSender<UpdateProgress>,
) -> Result<Option<Ran>, DaemonError> {
    let Some(updater) = Updater::of(hello, Asks::Update, switch) else {
        return Ok(None);
    };
    let started = updater.start(switch).await?;
    follow(&updater, &started.progress, progress).await?;
    let outcome = updater.result(started.progress).await?;
    let (update, moves) = read_outcome(outcome, started.from)?;
    Ok(Some(Ran {
        update,
        moves,
        updater,
    }))
}

/// An update the daemon ran: what it did, when the daemon moves onto a rho
/// it installed, and the connection it ran on, still open.
struct Ran {
    update: DaemonUpdate,
    moves: Moves,
    updater: Updater,
}

impl Ran {
    /// What the update did, once the daemon closed the connection, as
    /// `closed` resolves, when that is how rho-ui connects to the new
    /// daemon rather than the old: it restarts onto it now, or, having
    /// refused rho-ui for being older, once the work it waits for ends,
    /// which `progress` hears of.
    async fn moved(
        self,
        closed: impl Future<Output = ()>,
        progress: &UnboundedSender<UpdateProgress>,
    ) -> DaemonUpdate {
        let Self {
            mut update,
            moves,
            updater,
        } = self;
        let refused = matches!(updater, Updater::Refused(_));
        match moves {
            Moves::Now => {
                let _ = exec::within(RESTART_CLOSE, closed).await;
            }
            // A refused connection is rho-ui's one way to hear it restart.
            Moves::Waits(waiting_for) if refused => {
                if let DaemonUpdate::Installed { to, .. } = &update {
                    let to = to.clone();
                    let _ = progress.unbounded_send(UpdateProgress::Restarts { to, waiting_for });
                }
                closed.await;
                if let DaemonUpdate::Installed { waiting_for, .. } = &mut update {
                    *waiting_for = 0;
                }
            }
            Moves::Waits(_) | Moves::Stays => {}
        }
        // The connection stays open until here.
        drop(updater);
        update
    }
}

/// A stream to a daemon, which tells once the daemon closed it, as a
/// bridge's `Wire` does.
struct Closes<S> {
    stream: S,
    closed: watch::Sender<bool>,
}

impl<S> Closes<S> {
    fn new(stream: S) -> Self {
        Self {
            stream,
            closed: watch::Sender::new(false),
        }
    }

    /// Resolves once the daemon closed the stream, it failed, or it was
    /// dropped.
    fn closed(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut closed = self.closed.subscribe();
        async move {
            let _ = closed.wait_for(|closed| *closed).await;
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Closes<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let room = buf.remaining() > 0;
        let before = buf.filled().len();
        let read = Pin::new(&mut self.stream).poll_read(cx, buf);
        let ended = match &read {
            // Nothing read into room for it: the end of the stream.
            Poll::Ready(Ok(())) => room && buf.filled().len() == before,
            Poll::Ready(Err(_)) => true,
            Poll::Pending => false,
        };
        if ended {
            self.closed.send_replace(true);
        }
        read
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Closes<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// When the daemon moves onto the rho an update installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Moves {
    /// At once.
    Now,
    /// Once this many jobs, logins and turns in progress end.
    Waits(u64),
    /// Nothing was installed.
    Stays,
}

/// What a connection to the daemon is opened to ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asks {
    /// To update rho.
    Update,
    /// Whether a newer rho is out.
    Check,
}

impl Asks {
    /// The feature of a daemon that serves it.
    fn feature(self) -> DaemonFeature {
        match self {
            Self::Update => DaemonFeature::DaemonUpdate,
            Self::Check => DaemonFeature::DaemonUpdateCheck,
        }
    }

    /// Whether a connection whose hello the daemon refused serves it.
    fn served(self, connection: RefusedConnection) -> bool {
        match self {
            Self::Update => connection.update,
            Self::Check => connection.update_check,
        }
    }
}

/// A connection that serves the update, or the check: one whose hello the
/// daemon accepted, or refused for its version.
enum Updater {
    Accepted(Client),
    Refused(RefusedClient),
}

impl Updater {
    /// The connection to the daemon that answered `hello`, if it serves
    /// what it `asks`, and knows releases to `switch` to, if any: an
    /// earlier one would take that for a plain update.
    fn of(hello: Hello, asks: Asks, switch: Option<ReleaseChannel>) -> Option<Self> {
        match hello {
            Hello::Accepted { client, .. }
                if client.daemon_features().contains(&asks.feature())
                    && (switch.is_none()
                        || client
                            .daemon_features()
                            .contains(&DaemonFeature::ReleaseChannels)) =>
            {
                Some(Self::Accepted(client))
            }
            Hello::Refused { client, serves }
                if asks.served(serves) && (switch.is_none() || serves.release_channels) =>
            {
                Some(Self::Refused(client))
            }
            Hello::Accepted { .. } | Hello::Refused { .. } | Hello::Nothing => None,
        }
    }

    /// Whether a newer rho is out, or what switching to the releases of
    /// `switch` would install, which the daemon looks up now.
    async fn check(
        &self,
        switch: Option<ReleaseChannel>,
    ) -> Result<DaemonUpdateCheck, ClientError> {
        let params = switch.map_or_default(DaemonUpdateCheckParams::switching_to);
        match self {
            Self::Accepted(client) => {
                client
                    .request::<methods::DaemonUpdateCheckMethod>(&params)
                    .await
            }
            Self::Refused(client) => client.update_check(&params).await,
        }
    }

    /// Starts the update, or the switch to the releases of `switch`, which
    /// restarts the daemon once nothing would be cut short.
    async fn start(
        &self,
        switch: Option<ReleaseChannel>,
    ) -> Result<DaemonUpdateResponse, ClientError> {
        let params = switch.map_or_default(|to| DaemonUpdateParams::default().switching_to(to));
        match self {
            Self::Accepted(client) => client.request::<methods::DaemonUpdateMethod>(&params).await,
            Self::Refused(client) => client.update(&params).await,
        }
    }

    async fn read(
        &self,
        params: &HostStreamReadParams,
    ) -> Result<HostStreamReadResponse, ClientError> {
        match self {
            Self::Accepted(client) => client.request::<methods::HostStreamRead>(params).await,
            Self::Refused(client) => client.read_stream(params).await,
        }
    }

    /// What the update whose output is `progress` did, once it is over.
    async fn result(&self, progress: HostStreamId) -> Result<UpdateOutcome, ClientError> {
        let params = DaemonUpdateResultParams::new(progress);
        let result = match self {
            Self::Accepted(client) => {
                client
                    .request::<methods::DaemonUpdateResultMethod>(&params)
                    .await
            }
            Self::Refused(client) => client.update_result(&params).await,
        };
        result.map(|result| result.outcome)
    }
}

/// Reads the updater's output on `stream` to its end, sending each line
/// to `progress`. However the stream ends, the update's result says how
/// the update went.
async fn follow(
    updater: &Updater,
    stream: &HostStreamId,
    progress: &UnboundedSender<UpdateProgress>,
) -> Result<(), DaemonError> {
    let mut offset = 0_u64;
    let mut pending = Vec::new();
    loop {
        let params = HostStreamReadParams::new(stream.clone(), offset, READ_BYTES);
        let read = updater.read(&params).await?;
        let bytes = host::decode(&read.data).map_err(|error| match error {
            HostError::Daemon(error) => error,
            other => DaemonError::Unreachable(other.to_string()),
        })?;
        offset += u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if let Some(line) = newest_line(&mut pending, &bytes) {
            // The update goes on without anyone watching it.
            let _ = progress.unbounded_send(UpdateProgress::Said(line));
        }
        if read.end.is_some() {
            return Ok(());
        }
    }
}

/// The newest whole line once `chunk` of the updater's output follows
/// `pending`, which keeps the part of a line still to come, undecoded, as
/// a read may end inside a character. A carriage return ends a line too,
/// as a progress bar redraws its own.
fn newest_line(pending: &mut Vec<u8>, chunk: &[u8]) -> Option<String> {
    let ends = |byte: &u8| matches!(byte, b'\n' | b'\r');
    pending.extend_from_slice(chunk);
    let end = pending.iter().rposition(ends)?;
    let rest = pending.split_off(end + 1);
    let whole = std::mem::replace(pending, rest);
    whole
        .rsplit(ends)
        .map(|line| String::from_utf8_lossy(line).trim().to_owned())
        .find(|line| !line.is_empty())
}

/// What `outcome` says the update did, with the daemon at `from` before,
/// and when the daemon moves onto a rho it installed.
///
/// # Errors
///
/// [`DaemonError::Unreachable`] for an outcome this rho-ui doesn't know.
fn read_outcome(
    outcome: UpdateOutcome,
    from: String,
) -> Result<(DaemonUpdate, Moves), DaemonError> {
    Ok(match outcome {
        UpdateOutcome::UpToDate => (DaemonUpdate::UpToDate { current: from }, Moves::Stays),
        UpdateOutcome::Installed { to, restart, .. } => {
            let (moves, waiting_for) = match restart {
                UpdateRestarting::WhenIdle { waiting_for, .. } if waiting_for > 0 => {
                    (Moves::Waits(waiting_for), waiting_for)
                }
                // It stops once they end, rather than restart onto it.
                UpdateRestarting::Replaced {
                    waiting_for: Some(waiting_for),
                    ..
                } if waiting_for > 0 => (Moves::Waits(waiting_for), 0),
                // A restart this rho-ui doesn't know is taken as now: a
                // reconnect then finds the daemon as it is.
                _ => (Moves::Now, 0),
            };
            (DaemonUpdate::Installed { to, waiting_for }, moves)
        }
        UpdateOutcome::NeedsTerminal {
            latest, command, ..
        } => (
            DaemonUpdate::InTerminal {
                current: from,
                latest,
                command,
            },
            Moves::Stays,
        ),
        _ => {
            return Err(DaemonError::Unreachable(
                "Rho updated itself in a way Rho UI doesn't know; update Rho UI".into(),
            ))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each chunk shows the newest line it completes: never a line still
    /// being written, nor the blank one a redraw leaves.
    #[test]
    fn the_newest_whole_line_shows() {
        let mut pending = Vec::new();
        let split = "✓ Installed\n".as_bytes();
        let cases: [(&[u8], Option<&str>); 7] = [
            (
                b"    Updating crates.io index\n   Compil",
                Some("Updating crates.io index"),
            ),
            (b"ing rho v3.12.0\n", Some("Compiling rho v3.12.0")),
            (b"Downloading 10%", None),
            (b"\rDownloading 60%\r", Some("Downloading 60%")),
            (b"\n\n", None),
            // A character split across two reads.
            (&split[..2], None),
            (&split[2..], Some("✓ Installed")),
        ];
        for (chunk, shown) in cases {
            assert_eq!(
                newest_line(&mut pending, chunk).as_deref(),
                shown,
                "after {chunk:?}"
            );
        }
    }
}
