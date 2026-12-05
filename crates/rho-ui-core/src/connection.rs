//! What a failed connection to a daemon means, and the rules for trying
//! again, the same in every app on this crate. Each app runs its own
//! connect and redial loop; only the rules and their meaning live here.
//!
//! - [`ConnectionFailure::of`] reads a [`DaemonError`] from connecting,
//!   with what only the app knows ([`Circumstances`]), as what the user is
//!   told and offered: restart an older daemon, update the app, fix the
//!   bridge's settings, or Retry.
//! - [`DaemonError::is_network_failure`] tells a failure the network caused,
//!   which a redial keeps trying, every [`REDIAL_WAIT`].
//! - [`CONNECT_TIMEOUT`] bounds how long reaching a remote machine may take.

use std::time::Duration;

use crate::{
    bridge::BridgeRefusal,
    daemon::{DaemonError, RestartCost, VersionFix, VersionMismatch},
};

/// How often an app tries a machine again while the network fails its
/// tries ([`DaemonError::is_network_failure`]), counted from when each
/// began. A try into a link that is down fails at once (no route, no
/// name), and waits out the rest of this; or it dials until its connect's
/// deadline ([`CONNECT_TIMEOUT`]), which puts a SYN on the link every
/// second or few meanwhile (each second on Linux 6.8), and the next try
/// follows at once, so a link that returns between them isn't left waiting
/// a second more. A second bounds how often a dead link is tried.
pub const REDIAL_WAIT: Duration = Duration::from_secs(1);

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

impl DaemonError {
    /// Whether the network failed the try, so trying again may get
    /// through, as once a plane's wifi is back: a redial keeps trying
    /// after it, every [`REDIAL_WAIT`]. Any other failure is the daemon's,
    /// the machine's or the user's to fix, and trying again won't help.
    pub fn is_network_failure(&self) -> bool {
        matches!(self, Self::Offline(_))
    }
}

/// What the app knew of a daemon when connecting to it failed, which the
/// error alone doesn't say ([`ConnectionFailure::of`]). The default knows
/// nothing, as for a plain connect.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Circumstances {
    /// The daemon stopped, as the user asked or a followed session heard,
    /// so the app starts it again only when asked. Whatever else failed,
    /// that is what the user is told.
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
    /// The machine's bridge refused the app, or the app didn't send it the
    /// token: what the user fixes in the machine's settings.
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
    /// stopped whatever failed, an older one that still refuses after its
    /// restart means the rho there is older too, and one that didn't come
    /// back from a restart says so.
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
        ];
        for (error, circumstances, expected) in cases {
            assert_eq!(
                ConnectionFailure::of(error, circumstances),
                expected,
                "{error:?} in {circumstances:?}"
            );
        }
    }

    /// Only a failure the network caused is redialed: one the daemon, the
    /// bridge or the user must fix ends the redial with why.
    #[test]
    fn only_the_networks_failures_are_redialed() {
        let cases = [
            (DaemonError::Offline("no route".to_owned()), true),
            (DaemonError::Unreachable("no daemon".to_owned()), false),
            (DaemonError::Closed, false),
            (DaemonError::Bridge(BridgeRefusal::Token), false),
            (mismatch(VersionFix::UpdateClient, None), false),
        ];
        for (error, redialed) in cases {
            assert_eq!(error.is_network_failure(), redialed, "{error:?}");
        }
    }
}
