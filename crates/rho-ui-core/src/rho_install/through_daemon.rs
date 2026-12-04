//! Updating rho on a machine reached over its daemon's WebSocket bridge,
//! which has no ssh to run [`super::UPDATE_SCRIPT`] over: the daemon runs
//! rho's updater itself (`rho/daemon/update`, rho 3.11 on), and moves onto
//! the rho it installed once it has said what it did
//! (`rho/daemon/update/result`).
//!
//! Whether a newer rho is out there is the daemon's to say too
//! (`rho/daemon/update/check`), which looks it up on GitHub at each ask.
//!
//! The update, and the check, get a connection of their own, which a
//! daemon older than rho-ui still serves after refusing its hello for its
//! version: that is when an update is needed. rho-protocol's
//! `Client::handshake_or_refused` takes no handshake options, so this
//! connection asks for no zstd; it carries the updater's output alone.

use std::time::Duration;

use futures::channel::mpsc::UnboundedSender;
use rho_protocol::{
    methods, Client, ClientError, DaemonFeature, DaemonUpdateCheck, DaemonUpdateCheckParams,
    DaemonUpdateParams, DaemonUpdateResponse, DaemonUpdateResultParams, FrameStream, Handshaken,
    HostStreamId, HostStreamReadParams, HostStreamReadResponse, RefusedClient, RefusedConnection,
    UpdateOutcome, UpdateRestarting, VersionFix,
};

use super::{cant_check, CheckJson, RhoCheck, Update};
use crate::{
    bridge, daemon, exec,
    host::{self, HostError, READ_BYTES},
    BridgeTarget, DaemonError,
};

/// How long the update waits for a daemon that said it restarts now to
/// close the connection, so that rho-ui then connects to the new one,
/// not the old: as long as rho-ui waits for a restarted daemon to answer
/// again (the app's `RESTART_DEADLINE`). A daemon that takes longer is
/// connected to anyway, as after any restart.
const RESTART_CLOSE: Duration = Duration::from_secs(15);

/// What updating rho through its daemon did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DaemonUpdate {
    /// rho `to` is installed, and the daemon moves onto it: now, or once
    /// what is in progress there ends, as its status then says.
    Installed {
        /// The version installed.
        to: String,
    },
    /// The newest rho runs already.
    UpToDate {
        /// Its version.
        current: String,
    },
    /// Only a person at a terminal there can update rho, as when its
    /// package manager asks for a password.
    InTerminal {
        /// The version it runs.
        current: String,
        /// The newest version out.
        latest: String,
        /// What installs it.
        command: String,
    },
}

impl DaemonUpdate {
    /// What a check of rho there would find now.
    #[must_use]
    pub fn check(&self) -> RhoCheck {
        let (current, update) = match self {
            Self::Installed { to } => (to.clone(), Update::UpToDate),
            Self::UpToDate { current } => (current.clone(), Update::UpToDate),
            Self::InTerminal {
                current,
                latest,
                command,
            } => (
                current.clone(),
                Update::InTerminal {
                    latest: latest.clone(),
                    command: command.clone(),
                },
            ),
        };
        RhoCheck::Installed { current, update }
    }
}

/// How an update through the daemon is coming along.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateProgress {
    /// The updater printed this line, the newest whole one.
    Said(String),
    /// rho `to` is installed, and the daemon, which refused rho-ui for
    /// being older, restarts onto it once the `waiting_for` jobs, logins
    /// and turns in progress there end: the update returns then.
    Restarts {
        /// The version installed.
        to: String,
        /// What it waits for.
        waiting_for: u64,
    },
}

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
        let update = tokio::select! {
            update = update(&target, stream, &progress) => update,
            () = stalled(&wire) => Err(went_quiet(&target, "update")),
        };
        // The connection stays open until the daemon closes it.
        let (update, moves, updater) = update?;
        let refused = matches!(updater, Updater::Refused(_));
        let restarted = async {
            tokio::select! {
                () = wire.ended() => {},
                () = stalled(&wire) => {},
            }
        };
        match moves {
            Moves::Now => {
                let _ = exec::within(RESTART_CLOSE, restarted).await;
            }
            // A refused connection is rho-ui's one way to hear it restart.
            Moves::Waits(waiting_for) if refused => {
                if let DaemonUpdate::Installed { to } = &update {
                    let to = to.clone();
                    let _ = progress.unbounded_send(UpdateProgress::Restarts { to, waiting_for });
                }
                restarted.await;
            }
            Moves::Waits(_) | Moves::Stays => {}
        }
        drop(updater);
        Ok(update)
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
        let check = async {
            let handshaken = handshake(&target, stream).await?;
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
                (Err(ClientError::Rpc { error, .. }), Some(current)) => {
                    Ok(Some(RhoCheck::Installed {
                        current,
                        update: Update::Unknown(error.message),
                    }))
                }
                (Err(error), _) => Err(error.into()),
            }
        };
        tokio::select! {
            check = check => check,
            () = stalled(&wire) => Err(went_quiet(&target, "check")),
        }
    })
    .await?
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

/// Says hello to `target`'s daemon over `stream`, which answers in time,
/// accepting it or refusing it.
async fn handshake(
    target: &BridgeTarget,
    stream: FrameStream,
) -> Result<Result<Handshaken, ClientError>, DaemonError> {
    exec::within(
        daemon::HANDSHAKE_DEADLINE,
        Client::handshake_or_refused(stream, daemon::hello()),
    )
    .await
    .map_err(|_| {
        DaemonError::Unreachable(format!(
            "the Rho daemon behind the bridge at {} didn't answer within {} s",
            target.address(),
            daemon::HANDSHAKE_DEADLINE.as_secs()
        ))
    })
}

/// Runs the update on a connection over `stream` to `target`'s daemon,
/// sending its output to `progress`: what it did, when the daemon moves
/// onto a rho it installed, and the connection, still open.
async fn update(
    target: &BridgeTarget,
    stream: FrameStream,
    progress: &UnboundedSender<UpdateProgress>,
) -> Result<(DaemonUpdate, Moves, Updater), DaemonError> {
    let updater =
        Updater::of(handshake(target, stream).await?, Asks::Update)?.ok_or_else(|| {
            DaemonError::Unreachable("Rho there is too old to update from here".into())
        })?;
    let started = updater.start().await?;
    follow(&updater, &started.progress, progress).await?;
    let outcome = updater.result(started.progress).await?;
    let (update, moves) = read_outcome(outcome, started.from)?;
    Ok((update, moves, updater))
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
