//! What a failed connection to a daemon means, and the rules for trying
//! again, the same in every app on this crate. Each app runs its own
//! connect and redial loop; only the rules and their meaning live here.
//!
//! - [`ConnectionFailure::of`] reads a [`DaemonError`] from connecting,
//!   with what only the app knows ([`Circumstances`]), as what the user is
//!   told and offered: restart an older daemon, update the app, fix the
//!   bridge's settings, or reconnect.
//! - [`DaemonError::redial`] says what a redial does after a try fails:
//!   try again, every [`REDIAL_WAIT`], while the network is what fails;
//!   stop otherwise; and when the bridge refused the app, cut a stalled
//!   connection too ([`Redial`]). A machine that couldn't be reached to
//!   begin with is tried again too, waiting twice as long each time, up to
//!   [`RETRY_WAIT_MOST`].
//! - [`DaemonTarget::redial`] says the same of one machine: a page's own
//!   server is tried on until its daemon answers.
//! - [`CONNECT_TIMEOUT`] bounds how long reaching a remote machine may take.
//! - [`RESTART_DEADLINE`] bounds how long a restarting daemon is waited for.

use std::time::Duration;

use rho_protocol::ClientError;

use crate::{
    bridge::BridgeRefusal,
    daemon::{
        DaemonError, DaemonTarget, Reach, RestartCost, VersionFix, VersionMismatch, UNREADABLE,
    },
    server,
};

/// How often an app tries a machine again while the network fails its
/// tries ([`Redial::Again`]), counted from when each began. A try into a
/// link that is down fails at once (no route, no name), and waits out the
/// rest of this; or it dials until its connect's deadline
/// ([`CONNECT_TIMEOUT`]), which puts a SYN on the link every second or few
/// meanwhile (each second on Linux 6.8), and the next try follows at once,
/// so a link that returns between them isn't left waiting a second more.
/// A second bounds how often a dead link is tried.
pub const REDIAL_WAIT: Duration = Duration::from_secs(1);

/// The longest an app waits between tries of a machine it couldn't reach to
/// begin with, as one that is off for days: the wait starts at
/// [`REDIAL_WAIT`] and doubles until this, about 4 minutes in. A machine
/// that comes back later waits at most this, and one that stays off costs
/// 20 tries an hour, each a SYN every second or few for up to
/// [`CONNECT_TIMEOUT`].
pub const RETRY_WAIT_MOST: Duration = Duration::from_secs(180);

/// How long reaching a remote machine may take before the try fails as
/// the network's ([`DaemonError::Offline`]). Over ssh, the TCP connection
/// and ssh's key exchange, not signing in, which may wait on the user to
/// approve a key agent's signature; over a bridge, the TCP connection, TLS,
/// and the WebSocket upgrade, which starts the daemon there if none runs.
/// A host that doesn't answer would otherwise wait out the kernel's SYN
/// retries (`tcp_syn_retries` = 6 on Linux, about 127 s). OpenSSH's whole
/// first connection to localhost, signing in included, took 2.6 s, so this
/// is far past any host that answers.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// How long rho's own clients wait for a daemon that restarts, or that
/// another replaces. It covers the up to 10 s a restart gives its sessions to
/// close (`RESTART_DRAIN_TIMEOUT`), then up to 45 s for a sign-in renewal to
/// save (`RENEWAL_TIMEOUT`), and a few seconds before both for the requests
/// the daemon had already read, which have no limit of their own.
pub const DAEMON_RESTART_TIMEOUT: Duration =
    Duration::from_secs(rho_protocol::DAEMON_RESTART_TIMEOUT_SECS);

/// How long an app waits for a daemon it expects back from a restart before
/// it says the daemon didn't come back: a tripwire just past
/// [`DAEMON_RESTART_TIMEOUT`], so that it never gives up before rho does.
pub const RESTART_DEADLINE: Duration =
    DAEMON_RESTART_TIMEOUT.saturating_add(Duration::from_secs(5));

/// What a redial does after a try fails ([`DaemonTarget::redial`]): an app
/// dials a machine again while its connection stalls or drops by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Redial {
    /// The network failed the try, so another may get through, as once a
    /// plane's wifi is back: try again, [`REDIAL_WAIT`] after this one
    /// began.
    Again,
    /// The machine answered and its daemon didn't, as while it restarts or
    /// the machine is slow: try again as after [`Self::Again`], and don't
    /// start the daemon.
    Later,
    /// The daemon, the machine or the user must fix what failed, and
    /// trying again won't help: stop, and say why. A stalled connection,
    /// still there, is left to recover by itself. So is one whose bridge's
    /// certificate the OS refused this time: the stalled one's was checked
    /// when it opened, and a network on the way, such as a hotel's sign-in
    /// page, may be what answered with another.
    Stop,
    /// The bridge, or `rho-ui serve`, refused the try, as for a token it
    /// doesn't know or a network the user hasn't trusted: stop, and cut a stalled connection
    /// too, rather than carry on over what the bridge or the user no longer
    /// accepts, and say why.
    Cut,
}

impl Reach {
    /// What `error` means, from a Rho `where_` that didn't answer the
    /// handshake. A bridge, or a proxy in front of it, takes connections
    /// while its Rho is away and then closes them: that is the network's
    /// failure, and another try may get through.
    pub(crate) fn unanswered(self, where_: &str, error: ClientError) -> DaemonError {
        let why = format!("couldn't reach Rho {where_}: {error}");
        match (self, DaemonError::from(error)) {
            (Self::Bridge, DaemonError::Closed) => DaemonError::Offline(why),
            _ => DaemonError::Unreachable(why),
        }
    }
}

impl DaemonError {
    /// What a redial does after a try fails with this.
    pub fn redial(&self) -> Redial {
        match self {
            Self::Offline(_) => Redial::Again,
            #[cfg(feature = "ssh")]
            Self::Ssh(SshFailure::Offline(_)) => Redial::Again,
            #[cfg(feature = "ssh")]
            Self::Ssh(_) => Redial::Stop,
            // The server takes this page no more, so its connections are gone.
            Self::Unreachable(why) if server::refused_page(why) => Redial::Cut,
            Self::Bridge(BridgeRefusal::Certificate { .. })
            | Self::Unreachable(_)
            | Self::NotRunning(_)
            | Self::SessionMissing(_)
            | Self::Refused(_)
            | Self::StoreUnavailable(_)
            | Self::StoreOverridden(_)
            | Self::Busy(_)
            | Self::LoginBusy(_)
            | Self::Stopping(_)
            | Self::StoppedEarly
            | Self::Conflict(_)
            | Self::HandoffFailed(_)
            | Self::ModeUnsupported(_)
            | Self::Closed
            | Self::NoAnswer
            | Self::Incompatible(_) => Redial::Stop,
            Self::Bridge(_) => Redial::Cut,
        }
    }

    /// As [`Self::redial`], of a daemon that something else starts: one that
    /// doesn't answer yet is tried again later.
    pub fn redial_awaited(&self) -> Redial {
        match self {
            // As a Rho newer than the app sent it, so the next will too.
            Self::Unreachable(why) if why == UNREADABLE => Redial::Stop,
            Self::Unreachable(_)
            | Self::NotRunning(_)
            | Self::Closed
            | Self::Stopping(_)
            | Self::Busy(_)
                if self.redial() == Redial::Stop =>
            {
                Redial::Later
            }
            _ => self.redial(),
        }
    }
}

/// What prevented an SSH connection and what would let it through.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SshFailure {
    /// SSH needs a usable key; the app cannot prompt for passwords.
    #[error("{}", if *.offered {
        format!("{host} rejected your SSH key")
    } else {
        format!("No SSH key available for {host}")
    })]
    KeyRejected {
        /// The destination as entered, including the user if given.
        host: String,
        /// Which keys were tried or skipped and why.
        detail: String,
        /// A key was offered and the agent did not fail to sign.
        offered: bool,
    },
    /// The machine did not answer. Retrying may get through.
    #[error("{0}")]
    Offline(String),
    /// Setup found no Rho program on this host.
    #[error("Rho isn't installed on {0}")]
    Missing(String),
    /// The installed Rho on this host needs updating.
    #[error("Rho update required on {0}")]
    Update(String),
    /// The running Rho is too old; try the installed version.
    #[error("Rho there is out of date. Restart it to use the installed version.")]
    Restart,
    /// The SSH server identified itself as Windows OpenSSH.
    #[error("SSH doesn't support Windows")]
    Windows,
    /// Another failure, in SSH’s or Rho’s words.
    #[error("{0}")]
    Other(String),
}

impl SshFailure {
    /// Classifies a failed connect to `host`. After a restart, a second
    /// refusal means even the installed Rho is too old.
    pub fn of(host: &str, error: &DaemonError, circumstances: Circumstances) -> Self {
        match error {
            #[cfg(feature = "ssh")]
            DaemonError::Ssh(failure) => failure.clone(),
            DaemonError::Offline(why) => Self::Offline(why.clone()),
            _ => match ConnectionFailure::of(error, circumstances) {
                ConnectionFailure::OlderDaemon { .. } => Self::Restart,
                ConnectionFailure::OlderRho => Self::Update(host.to_owned()),
                _ => Self::Other(error.to_string()),
            },
        }
    }
}

impl DaemonTarget {
    /// Whether an app tries this machine until a connection gets through:
    /// a page does its own server's, which costs its user nothing. Another
    /// machine's, the server's over ssh included, may ask the user to
    /// approve a key each time.
    pub fn is_tried_on(&self) -> bool {
        matches!(self, Self::Server(server) if server.is_own())
    }

    /// What a redial of this machine does after a try fails with `error`:
    /// as the error says ([`DaemonError::redial`]), but where
    /// [`Self::is_tried_on`], as [`DaemonError::redial_awaited`] does.
    pub fn redial(&self, error: &DaemonError) -> Redial {
        if self.is_tried_on() {
            error.redial_awaited()
        } else {
            error.redial()
        }
    }
}

/// What the app knew of a daemon when connecting to it failed, which the
/// error alone doesn't say ([`ConnectionFailure::of`]). The default knows
/// nothing, as for a plain connect.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Circumstances {
    /// The daemon stopped, as the user asked or a followed session heard,
    /// so the app starts it again only when asked. Whatever else failed,
    /// that is what the user is told, unless the server refuses the page.
    pub stopped: bool,
    /// The app restarted the daemon, which refused it for its older
    /// protocol, into the rho installed there, then connected again.
    pub restarted_older: bool,
    /// The app waited for the daemon to come back from a restart, and its
    /// deadline passed.
    pub restart_overdue: bool,
}

/// Why a machine's daemon isn't connected, as the app tells the user, from
/// the error connecting returned ([`ConnectionFailure::of`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionFailure {
    /// The daemon refused the app for speaking an older protocol;
    /// restarting it into the rho installed there lets the app connect, if
    /// that rho is new enough.
    OlderDaemon {
        /// What the restart would cut short, when the daemon said.
        cost: Option<RestartCost>,
    },
    /// The daemon still refused the app after the app restarted it: the
    /// rho installed there is older than the app too, and must be updated.
    OlderRho,
    /// The daemon refused the app for speaking a newer protocol: the app
    /// must be updated, or restarted if it was updated while it ran.
    NewerDaemon,
    /// The machine's bridge refused the app, the app didn't send it the
    /// token, or the OS refused the bridge's certificate: what the user
    /// fixes ([`BridgeRefusal`]).
    Refused(BridgeRefusal),
    /// The daemon restarted, as the app expected, but didn't answer again
    /// in time; why the last try failed, in rho's or ssh's words.
    NotBack(String),
    /// Couldn't connect, or the connection closed; why, in rho's or ssh's
    /// words.
    Failed(String),
    /// The daemon stopped ([`Circumstances::stopped`]). The app starts it
    /// again only when the user asks.
    Stopped,
}

impl ConnectionFailure {
    /// What connecting failing with `error` means, in `circumstances`.
    pub fn of(error: &DaemonError, circumstances: Circumstances) -> Self {
        let Circumstances {
            stopped,
            restarted_older,
            restart_overdue,
        } = circumstances;
        match error {
            // The server takes this page no more, whatever its daemon does.
            DaemonError::Unreachable(why) if server::refused_page(why) => Self::Failed(why.clone()),
            _ if stopped => Self::Stopped,
            DaemonError::Incompatible(VersionMismatch {
                fix: VersionFix::RestartDaemon,
                ..
            }) if restarted_older => Self::OlderRho,
            DaemonError::Incompatible(VersionMismatch {
                fix: VersionFix::RestartDaemon,
                restart,
                ..
            }) => Self::OlderDaemon { cost: *restart },
            DaemonError::Incompatible(VersionMismatch {
                fix: VersionFix::UpdateClient,
                ..
            }) => Self::NewerDaemon,
            DaemonError::Bridge(refusal) => Self::Refused(refusal.clone()),
            other if restart_overdue => Self::NotBack(other.to_string()),
            other => Self::Failed(other.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use rho_protocol::{ProtocolVersion, PROTOCOL_VERSION};

    use super::*;
    use crate::{bridge::CertificateProblem, keychain::KeychainError, ServerTarget};

    /// The daemon's refusal of this crate's protocol, which `fix` names,
    /// with what a restart would cost.
    fn mismatch(fix: VersionFix, restart: Option<RestartCost>) -> DaemonError {
        let daemon = match fix {
            VersionFix::RestartDaemon => ProtocolVersion::new(0, 0),
            VersionFix::UpdateClient => ProtocolVersion::new(PROTOCOL_VERSION.major + 1, 0),
        };
        let mismatch = VersionMismatch::between(daemon, PROTOCOL_VERSION).expect("incompatible");
        assert_eq!(mismatch.fix, fix, "the versions ask for {fix:?}");
        DaemonError::Incompatible(VersionMismatch {
            restart,
            ..mismatch
        })
    }

    /// Each failure reads as what the user is told: a refusal for either
    /// side's protocol says which side to update, the bridge's refusal
    /// what to fix there, and anything else why, in rho's words. What the
    /// app knew comes first where it changes that: a stopped daemon is
    /// stopped whatever else failed, an older one that still refuses after its
    /// restart means the rho there is older too, and one that didn't come
    /// back from a restart says so. A page its server refuses hears only that.
    #[test]
    fn a_failed_connect_reads_as_what_the_user_is_told() {
        use ConnectionFailure::*;

        let cost = RestartCost {
            in_progress: 2,
            clients: 1,
        };
        let older = mismatch(VersionFix::RestartDaemon, Some(cost));
        let newer = mismatch(VersionFix::UpdateClient, None);
        let refused = DaemonError::Bridge(BridgeRefusal::Token);
        let gone = DaemonError::Unreachable("no daemon".to_owned());
        let closed = DaemonError::Closed;
        let refused_page = DaemonError::Unreachable(server::NO_KEY.to_owned());
        let plain = Circumstances::default();
        let stopped = Circumstances {
            stopped: true,
            ..plain
        };
        let restarted = Circumstances {
            restarted_older: true,
            ..plain
        };
        let overdue = Circumstances {
            restart_overdue: true,
            ..plain
        };
        let why = |error: &DaemonError| error.to_string();
        let cases = [
            (&older, plain, OlderDaemon { cost: Some(cost) }),
            (&older, overdue, OlderDaemon { cost: Some(cost) }),
            (&older, restarted, OlderRho),
            (&older, stopped, Stopped),
            (&newer, plain, NewerDaemon),
            (&newer, restarted, NewerDaemon),
            (&refused, plain, Refused(BridgeRefusal::Token)),
            (&refused, overdue, Refused(BridgeRefusal::Token)),
            (&gone, plain, Failed(why(&gone))),
            (&gone, restarted, Failed(why(&gone))),
            (&gone, overdue, NotBack(why(&gone))),
            (&gone, stopped, Stopped),
            (&closed, plain, Failed(why(&closed))),
            (&refused_page, overdue, Failed(why(&refused_page))),
            (&refused_page, stopped, Failed(why(&refused_page))),
        ];
        for (error, circumstances, expected) in cases {
            assert_eq!(
                ConnectionFailure::of(error, circumstances),
                expected,
                "{error:?} in {circumstances:?}"
            );
        }
    }

    /// What a redial does after each failure: only the network's is tried
    /// again; a bridge's refusal cuts a stalled connection too, unless it
    /// is of a certificate, which a network on the way may have shown.
    #[test]
    fn only_the_networks_failures_are_redialed_and_a_bridges_refusal_cuts() {
        use Redial::{Again, Cut, Stop};

        let certificate = BridgeRefusal::Certificate {
            host: "devbox".to_owned(),
            problem: CertificateProblem::UnknownIssuer,
        };
        let cases = [
            (DaemonError::Offline("no route".to_owned()), Again),
            (DaemonError::Unreachable("no daemon".to_owned()), Stop),
            (DaemonError::Closed, Stop),
            (mismatch(VersionFix::UpdateClient, None), Stop),
            (DaemonError::Bridge(certificate), Stop),
            (DaemonError::Bridge(BridgeRefusal::Token), Cut),
            (DaemonError::Bridge(KeychainError::Locked.into()), Cut),
        ];
        for (error, redial) in cases {
            assert_eq!(error.redial(), redial, "{error:?}");
        }
    }

    /// A page tries its own server on while the daemon there doesn't answer,
    /// and stops for what trying can't fix. A machine the server reaches over
    /// ssh stops as any ssh machine does, as each try may ask for a key.
    #[test]
    fn a_page_tries_its_own_server_until_the_daemon_answers() {
        use Redial::{Again, Cut, Later, Stop};

        let server = ServerTarget::new("http://127.0.0.1:8765", "token", "1.0.0");
        let over_ssh = DaemonTarget::Server(server.clone().with_machine("box"));
        let own = DaemonTarget::Server(server);
        let unreachable = |why: &str| DaemonError::Unreachable(why.to_owned());
        // (what failed, its own server, one over ssh)
        let cases = [
            (DaemonError::Offline("no route".to_owned()), Again, Again),
            (unreachable("Rho isn't answering there yet"), Later, Stop),
            (DaemonError::NotRunning("none".to_owned()), Later, Stop),
            (DaemonError::Closed, Later, Stop),
            (DaemonError::Stopping("restarting".to_owned()), Later, Stop),
            (DaemonError::Busy("busy".to_owned()), Later, Stop),
            (unreachable(server::NO_KEY), Cut, Cut),
            (unreachable(UNREADABLE), Stop, Stop),
            (mismatch(VersionFix::UpdateClient, None), Stop, Stop),
        ];
        for (error, of_own, of_ssh) in cases {
            assert_eq!(own.redial(&error), of_own, "its own: {error:?}");
            assert_eq!(over_ssh.redial(&error), of_ssh, "over ssh: {error:?}");
        }
    }
}
