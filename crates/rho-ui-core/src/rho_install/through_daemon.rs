//! Updating rho through its daemon, which runs rho's updater itself
//! (`rho/daemon/update`, rho 3.11 on), and moves onto the rho it installed
//! once it has said what it did (`rho/daemon/update/result`): on a machine
//! reached over its daemon's WebSocket bridge, which has no ssh to run
//! [`super::UPDATE_SCRIPT`] over, and on this machine, where `rho update`
//! can't update a Scoop install: Scoop skips an app while a program runs
//! from its folder, as that `rho update` does (rho#2386).
//!
//! Whether a newer rho is out there is the daemon's to say too
//! (`rho/daemon/update/check`), which looks it up on GitHub at each ask.
//!
//! The update, and the check, get a connection of their own, which a
//! daemon older than rho-ui still serves after refusing its hello for its
//! version: that is when an update is needed. rho-protocol's
//! `Client::handshake_or_refused` takes no handshake options, so this
//! connection asks for no zstd; it carries the updater's output alone.

use std::{future::Future, time::Duration};
#[cfg(local)]
use std::{
    io,
    path::PathBuf,
    pin::Pin,
    task::{Context, Poll},
};

use futures::channel::mpsc::UnboundedSender;
#[cfg(local)]
use rho_protocol::LocalDaemon;
use rho_protocol::{
    methods, Client, ClientError, DaemonFeature, DaemonUpdateCheck, DaemonUpdateCheckParams,
    DaemonUpdateParams, DaemonUpdateResponse, DaemonUpdateResultParams, Handshaken, HostStreamId,
    HostStreamReadParams, HostStreamReadResponse, RefusedClient, RefusedConnection, UpdateOutcome,
    UpdateRestarting, VersionFix,
};
use tokio::io::{AsyncRead, AsyncWrite};
#[cfg(local)]
use tokio::{io::ReadBuf, sync::watch};

use super::{cant_check, CheckJson, DaemonUpdate, RhoCheck, Update, UpdateProgress};
use crate::{
    bridge, daemon, exec,
    host::{self, HostError, READ_BYTES},
    BridgeTarget, DaemonError,
};
#[cfg(local)]
use crate::{platform, DaemonTarget};

/// How long the update waits for a daemon that said it restarts now to
/// close the connection, so that rho-ui then connects to the new one,
/// not the old: as long as rho-ui waits for a restarted daemon to answer
/// again (the app's `RESTART_DEADLINE`). A daemon that takes longer is
/// connected to anyway, as after any restart.
const RESTART_CLOSE: Duration = Duration::from_secs(15);

/// Updates the rho the daemon behind `target`'s bridge runs, sending its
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
    target: BridgeTarget,
    progress: UnboundedSender<UpdateProgress>,
) -> Result<DaemonUpdate, DaemonError> {
    exec::on_io(async move {
        let (stream, wire) = bridge::open(&target).await?;
        let behind = behind(&target);
        let ran = tokio::select! {
            ran = update(stream, &behind, &progress) => ran,
            () = stalled(&wire) => Err(went_quiet(&target, "update")),
        };
        let ran = ran?.ok_or_else(|| {
            DaemonError::Unreachable("Rho there is too old to update from here".into())
        })?;
        let closed = async {
            tokio::select! {
                () = wire.ended() => {},
                () = stalled(&wire) => {},
            }
        };
        Ok(ran.moved(closed, &progress).await)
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
/// update failed; else why the daemon that answered couldn't be asked.
#[cfg(local)]
pub(super) async fn update_through_local(
    daemon: DaemonTarget,
    progress: UnboundedSender<UpdateProgress>,
) -> Result<Option<DaemonUpdate>, DaemonError> {
    exec::on_io(async move {
        let Some((stream, socket)) = open_local(&daemon).await else {
            return Ok(None);
        };
        let closed = stream.closed();
        let Some(ran) = update(stream, &at(&socket), &progress).await? else {
            return Ok(None);
        };
        Ok(Some(ran.moved(closed, &progress).await))
    })
    .await?
}

/// Asks the daemon behind `target`'s bridge whether a newer rho is out.
/// The daemon looks it up on GitHub at each ask, so a caller asks when the
/// user looks, never on a timer. A daemon that accepted rho-ui answers
/// what a check of rho there finds, as `rho update --check` over ssh does:
/// [`Update::Unknown`] when its lookup failed, or it can't check, as rho
/// 3.11.0. One that refused rho-ui for being older answers `None` when it
/// can't check, as it names no rho version.
///
/// # Errors
///
/// Why a lookup on a refused connection failed; [`DaemonError::Offline`]
/// once the bridge's link went quiet; [`DaemonError::Incompatible`] for a
/// daemon newer than rho-ui; else why the bridge couldn't be reached.
pub async fn check_through_bridge(target: BridgeTarget) -> Result<Option<RhoCheck>, DaemonError> {
    exec::on_io(async move {
        let (stream, wire) = bridge::open(&target).await?;
        let behind = behind(&target);
        tokio::select! {
            check = check(stream, &behind) => check,
            () = stalled(&wire) => Err(went_quiet(&target, "check")),
        }
    })
    .await?
}

/// Asks this machine's daemon, at `daemon`'s rho home or socket, whether a
/// newer rho is out, as [`check_through_bridge`] asks one over a bridge;
/// `None` too when nothing listens there.
///
/// # Errors
///
/// As [`check_through_bridge`]'s, but for the bridge's.
#[cfg(local)]
pub(super) async fn check_through_local(
    daemon: DaemonTarget,
) -> Result<Option<RhoCheck>, DaemonError> {
    exec::on_io(async move {
        let Some((stream, socket)) = open_local(&daemon).await else {
            return Ok(None);
        };
        check(stream, &at(&socket)).await
    })
    .await?
}

/// Asks the daemon on a connection over `stream`, which it answers from
/// `where_` (as in "the Rho daemon at …"), whether a newer rho is out.
async fn check<S>(stream: S, where_: &str) -> Result<Option<RhoCheck>, DaemonError>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let handshaken = handshake(stream, where_).await?;
    let current = match &handshaken {
        Ok(Handshaken::Accepted(_, _, hello)) => Some(hello.daemon.version.clone()),
        _ => None,
    };
    let Some(checker) = Updater::of(handshaken, Asks::Check)? else {
        return Ok(current.map(|current| {
            let update = cant_check(&current);
            RhoCheck::Installed { current, update }
        }));
    };
    match (checker.check().await, current) {
        (Ok(check), _) => Ok(Some(found(check))),
        // Its lookup failed, as one over ssh can.
        (Err(ClientError::Rpc { error, .. }), Some(current)) => Ok(Some(RhoCheck::Installed {
            current,
            update: Update::Unknown(error.message),
        })),
        (Err(error), _) => Err(error.into()),
    }
}

/// What a check of rho finds, from the daemon's `check`, which has the
/// fields `rho update --check --json` prints.
fn found(check: DaemonUpdateCheck) -> RhoCheck {
    CheckJson {
        current: check.current,
        latest: check.latest,
        update_available: check.update_available,
        command: check.command,
        needs_terminal: check.needs_terminal,
    }
    .found()
}

/// Resolves once the heartbeat on `wire` finds its link quiet: a dead link
/// leaves a request unanswered until the OS gives up on it, minutes on.
async fn stalled(wire: &bridge::Wire) {
    let mut stalls = wire.stalls();
    let _ = stalls.wait_for(Option::is_some).await;
}

/// Why `what` didn't end: the link to `target` went quiet.
fn went_quiet(target: &BridgeTarget, what: &str) -> DaemonError {
    DaemonError::Offline(format!(
        "the link to the bridge at {} went quiet during the {what}",
        target.address()
    ))
}

/// Where the daemon behind `target`'s bridge is, in words for an error.
fn behind(target: &BridgeTarget) -> String {
    format!("behind the bridge at {}", target.address())
}

/// Where the daemon listening on `socket` is, in words for an error.
#[cfg(local)]
fn at(socket: &std::path::Path) -> String {
    format!("at {}", socket.display())
}

/// Opens a connection of its own to the daemon `daemon` reaches on this
/// machine, at its rho home or socket, and says where it listens. `None`
/// when nothing does, as when no daemon runs or rho isn't installed, and
/// for a target elsewhere; whatever else keeps it from the daemon, `rho
/// update` does without one.
#[cfg(local)]
async fn open_local(
    daemon: &DaemonTarget,
) -> Option<(
    Closes<impl AsyncRead + AsyncWrite + Unpin + Send + 'static>,
    PathBuf,
)> {
    let socket = match daemon {
        DaemonTarget::Home { home, .. } => LocalDaemon::new(home).endpoint().ok()??.socket,
        DaemonTarget::Socket(socket) => socket.clone(),
        _ => return None,
    };
    let stream = platform::endpoint::connect(&socket).await.ok()?;
    Some((Closes::new(stream), socket))
}

/// Says hello to the daemon over `stream`, which answers from `where_`, in
/// time, accepting it or refusing it.
async fn handshake<S>(
    stream: S,
    where_: &str,
) -> Result<Result<Handshaken, ClientError>, DaemonError>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    exec::within(
        daemon::HANDSHAKE_DEADLINE,
        Client::handshake_or_refused(stream, daemon::hello()),
    )
    .await
    .map_err(|_| {
        DaemonError::Unreachable(format!(
            "the Rho daemon {where_} didn't answer within {} s",
            daemon::HANDSHAKE_DEADLINE.as_secs()
        ))
    })
}

/// Runs the update on a connection over `stream` to the daemon, which
/// answers from `where_`, sending its output to `progress`. `None` when
/// the daemon can't update rho, as before 3.11.
async fn update<S>(
    stream: S,
    where_: &str,
    progress: &UnboundedSender<UpdateProgress>,
) -> Result<Option<Ran>, DaemonError>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let Some(updater) = Updater::of(handshake(stream, where_).await?, Asks::Update)? else {
        return Ok(None);
    };
    let started = updater.start().await?;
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
            update,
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
                if let DaemonUpdate::Installed { to } = &update {
                    let to = to.clone();
                    let _ = progress.unbounded_send(UpdateProgress::Restarts { to, waiting_for });
                }
                closed.await;
            }
            Moves::Waits(_) | Moves::Stays => {}
        }
        // The connection stays open until here.
        drop(updater);
        update
    }
}

/// A stream to a daemon on this machine, which tells once the daemon
/// closed it, as a bridge's [`bridge::Wire`] does.
#[cfg(local)]
struct Closes<S> {
    stream: S,
    closed: watch::Sender<bool>,
}

#[cfg(local)]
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

#[cfg(local)]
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

#[cfg(local)]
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
    /// The connection `handshaken` opened, if it serves what it `asks`.
    ///
    /// # Errors
    ///
    /// The refusal of a daemon newer than rho-ui.
    fn of(
        handshaken: Result<Handshaken, ClientError>,
        asks: Asks,
    ) -> Result<Option<Self>, DaemonError> {
        match handshaken {
            Ok(Handshaken::Accepted(client, ..))
                if client.daemon_features().contains(&asks.feature()) =>
            {
                Ok(Some(Self::Accepted(client)))
            }
            Ok(Handshaken::Refused(client, refusal))
                if refusal.connection.is_some_and(|serves| asks.served(serves)) =>
            {
                Ok(Some(Self::Refused(client)))
            }
            Err(ClientError::VersionMismatch(mismatch))
                if mismatch.fix == VersionFix::UpdateClient =>
            {
                Err(DaemonError::Incompatible(mismatch))
            }
            Ok(_) | Err(ClientError::VersionMismatch(_)) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Whether a newer rho is out, which the daemon looks up now.
    async fn check(&self) -> Result<DaemonUpdateCheck, ClientError> {
        match self {
            Self::Accepted(client) => client
                .request::<methods::DaemonUpdateCheckMethod>(&DaemonUpdateCheckParams::default())
                .await,
            Self::Refused(client) => client.update_check().await,
        }
    }

    /// Starts the update, which restarts the daemon once nothing would be
    /// cut short.
    async fn start(&self) -> Result<DaemonUpdateResponse, ClientError> {
        let params = DaemonUpdateParams::default();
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
            let moves = match restart {
                UpdateRestarting::WhenIdle { waiting_for, .. }
                | UpdateRestarting::Replaced {
                    waiting_for: Some(waiting_for),
                    ..
                } if waiting_for > 0 => Moves::Waits(waiting_for),
                // A restart this rho-ui doesn't know is taken as now: a
                // reconnect then finds the daemon as it is.
                _ => Moves::Now,
            };
            (DaemonUpdate::Installed { to }, moves)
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
                "the daemon updated Rho in a way this rho-ui doesn't know; update rho-ui".into(),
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
