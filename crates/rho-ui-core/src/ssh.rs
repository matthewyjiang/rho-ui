//! Reaching a rho daemon on another machine over ssh, with an ssh client
//! in this process (russh), so Windows reaches Unix machines as Linux and
//! macOS do.
//!
//! One ssh connection per host carries everything ([`connection`]):
//! [`connect`] opens it, or takes the open one, runs a setup script on
//! the machine that starts its daemon and reports where it listens and
//! the login environment ([`crate::setup`]), then opens a `direct-streamlocal`
//! channel to the daemon's socket, as `ssh -W` does, and speaks rho's
//! protocol over it. Every script after that runs in a session channel
//! of its own on the same connection ([`script`]), 5 at once, half the
//! sessions sshd allows a connection by default; the rest wait their
//! turn. A terminal's shell runs through the daemon, as every machine's
//! does ([`crate::Shells::open`]). A new connection costs a key
//! signature, which an agent such as 1Password's asks the user to
//! approve, so the user approves once per host while the app uses the host
//! and the link stays up; a connection nothing uses closes 10 minutes
//! later.
//!
//! The daemon's connection has a heartbeat: one nothing comes over for a
//! while is stalled ([`crate::DaemonEvent::Stalled`]), and connecting
//! again then opens a fresh connection beside it. Connecting again without
//! starting the daemon goes straight to the socket the last setup script
//! reported, and runs the script only if nothing listens there.
//!
//! The connection follows the user's ssh config as `ssh -G` resolves it
//! ([`config`]), checks the host's key against `known_hosts` and
//! `RevokedHostKeys` (only Add can trust a new key; see [`host_key`]), and
//! signs in with the key agent's keys and certificates, or key files
//! that need no passphrase and their certificates ([`auth`]). The files
//! are read on Tokio's blocking threads, not the I/O runtime's one worker.

mod auth;
mod config;
mod connection;
mod host_key;
mod script;

use std::{
    collections::HashMap,
    pin::Pin,
    sync::{Arc, Mutex, OnceLock},
    task::{Context, Poll},
    time::Duration,
};

use rho_protocol::{Client, ClientHello, HelloResponse, Notifications};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::heartbeat::Clock;
pub(crate) use config::Resolved;
#[cfg(feature = "test-support")]
pub(crate) use config::{AgentKeys, IdentityAgent};
use connection::Lease;

use crate::{
    daemon::{handshake, DaemonError, Machine, Reach, Start},
    exec::on_io,
    link::{Link, ScriptError},
    server::wire::{self, HostKeyOffer, SshProblem},
    setup::{self, Setup},
};

/// A rho daemon on another machine, reached over ssh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SshTarget {
    host: String,
    rho: String,
    /// How to reach the host, when not as the user's ssh config says: a
    /// test's own server.
    route: Option<Box<Resolved>>,
    /// What its connection's heartbeat runs on.
    clock: Clock,
}

impl SshTarget {
    /// Literal aliases in the user's SSH config. Reads disk synchronously.
    pub fn suggestions() -> Vec<String> {
        config::suggestions()
    }

    /// Sign in for Add machine. Pass back the exact offer only after the
    /// user approves it. The next daemon connection shares this link.
    ///
    /// # Errors
    ///
    /// Returns [`SshProblem::Trust`] for a new key, or why sign-in failed.
    pub async fn sign_in(&self, trust: Option<HostKeyOffer>) -> Result<SshLink, SshProblem> {
        if !config::destination(&self.host) {
            return Err(SshProblem::Failed("Enter an SSH host or user@host".into()));
        }
        let target = self.clone();
        on_io(async move {
            let lease = connection::sign_in(&target, trust).await?;
            Ok(SshLink {
                lease: Arc::new(lease),
            })
        })
        .await
        .map_err(|error| SshProblem::Failed(error.to_string()))?
    }

    /// The daemon on `host`, any destination ssh accepts (`user@host`, or a
    /// `Host` alias from `~/.ssh/config`). It runs the program `rho` there;
    /// change it with [`Self::with_rho`].
    pub fn new(host: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            rho: "rho".to_owned(),
            route: None,
            clock: Clock::Wall,
        }
    }

    /// The daemon on `host`, reached as `route` says rather than as the
    /// user's ssh config does, its heartbeat on `clock`: `fake_sshd`'s
    /// server.
    #[cfg(feature = "test-support")]
    pub(crate) fn routed(host: String, route: Resolved, clock: Clock) -> Self {
        Self {
            host,
            rho: "rho".to_owned(),
            route: Some(Box::new(route)),
            clock,
        }
    }

    /// Runs `rho` on the machine to start its daemon: a name looked up on
    /// the PATH of a non-interactive ssh command, or a path, where a
    /// leading `~/` means that machine's home.
    #[must_use]
    pub fn with_rho(mut self, rho: impl Into<String>) -> Self {
        self.rho = rho.into();
        self
    }

    /// The `rho` program it runs on the machine; see [`Self::with_rho`].
    pub(crate) fn rho(&self) -> &str {
        &self.rho
    }

    /// The link to the machine, opening its connection if none is open,
    /// for scripts to run there whether or not its daemon answers.
    ///
    /// # Errors
    ///
    /// Fails if ssh can't reach the machine.
    pub async fn link(&self) -> Result<SshLink, DaemonError> {
        let target = self.clone();
        on_io(async move { target.open_link().await }).await?
    }

    /// [`Self::link`], on the I/O runtime.
    async fn open_link(&self) -> Result<SshLink, DaemonError> {
        let host = &self.host;
        if host.is_empty() || host.starts_with('-') {
            return Err(DaemonError::Unreachable(format!(
                "{host:?} is not an ssh destination"
            )));
        }
        let lease = connection::shared(host, self.route.as_deref(), &self.clock).await?;
        Ok(SshLink {
            lease: Arc::new(lease),
        })
    }
}

/// Connects to the daemon `target` names, starting it there first if none
/// runs and `start` says to, and completes the handshake as `hello`. Runs
/// on the I/O runtime.
///
/// Without `start`, as when connecting again, it opens the socket the last
/// setup script on the host reported, and sessions get the login
/// environment it read; it runs the script again only if nothing listens
/// there. That saves the script's round trips on a slow link.
pub(crate) async fn connect(
    target: &SshTarget,
    hello: ClientHello,
    start: Start,
) -> Result<(Client, Notifications, HelloResponse, Machine), DaemonError> {
    let link = target.open_link().await?;
    let connection = Arc::clone(link.lease.connection());
    let link = Link::Ssh(link);
    let learned = (start == Start::Never)
        .then(|| learned_setups().get(target))
        .flatten();
    let reached = async {
        let opened = match learned {
            Some(setup) => connection
                .daemon(&setup.socket)
                .await
                .ok()
                .map(|stream| (setup, stream)),
            None => None,
        };
        let (setup, stream) = if let Some(opened) = opened {
            opened
        } else {
            let setup = setup::run(&link, &target.rho, start).await?;
            let stream = connection.daemon(&setup.socket).await?;
            learned_setups().learn(target, setup.clone());
            (setup, stream)
        };
        let (client, notifications, hello) = handshake(
            stream,
            hello,
            &format!("on {} at {}", connection.host(), setup.socket),
            Reach::Remote,
        )
        .await?;
        Ok((client, notifications, hello, setup))
    };
    // The one place a failure past signing in is told apart: the link
    // failed under the script or the handshake.
    let (client, notifications, hello, setup) = reached.await.map_err(|error| match error {
        DaemonError::Unreachable(why) | DaemonError::NotRunning(why)
            if connection.is_closed() || connection.pulse().is_stalled() =>
        {
            DaemonError::Offline(why)
        }
        other => other,
    })?;
    let machine = Machine {
        environment: setup.environment,
        home: Some(setup.home),
        paths: client
            .host_info()
            .map_or(crate::HostPathStyle::Unix, |info| info.paths),
        link: Some(link),
        wire: None,
    };
    Ok((client, notifications, hello, machine))
}

/// What the last setup script on each host reported, for connecting again
/// without running it ([`connect`]).
#[derive(Default)]
struct LearnedSetups(Mutex<HashMap<(String, String), Setup>>);

impl LearnedSetups {
    fn get(&self, target: &SshTarget) -> Option<Setup> {
        self.0
            .lock()
            .expect("the learned setups' mutex is never held across a panic")
            .get(&(target.host.clone(), target.rho.clone()))
            .cloned()
    }

    fn learn(&self, target: &SshTarget, setup: Setup) {
        self.0
            .lock()
            .expect("the learned setups' mutex is never held across a panic")
            .insert((target.host.clone(), target.rho.clone()), setup);
    }
}

/// This process's [`LearnedSetups`].
fn learned_setups() -> &'static LearnedSetups {
    static LEARNED: OnceLock<LearnedSetups> = OnceLock::new();
    LEARNED.get_or_init(LearnedSetups::default)
}

/// Runs `work`, which reads files, on Tokio's blocking threads, so the
/// I/O runtime's one worker, which every daemon socket shares, never
/// waits on the disk. Call it on the I/O runtime.
///
/// # Errors
///
/// [`DaemonError::Closed`] if `work` panicked.
async fn read_files<T, F>(work: F) -> Result<T, DaemonError>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| DaemonError::Closed)
}

/// The ssh connection to one remote machine, shared by its daemon
/// connection and every script run there. The connection stays open while
/// any link to it does, and 10 minutes after. Links are equal when they
/// share a connection.
#[derive(Clone)]
pub struct SshLink {
    lease: Arc<Lease>,
}

impl PartialEq for SshLink {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(self.lease.connection(), other.lease.connection())
    }
}

impl Eq for SshLink {}

impl std::fmt::Debug for SshLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshLink")
            .field("host", &self.lease.connection().host())
            .finish_non_exhaustive()
    }
}

impl SshLink {
    /// The host, as the user named it.
    pub(crate) fn host(&self) -> &str {
        self.lease.connection().host()
    }

    /// Closes the connection, as one a fresh connection replaced.
    pub(crate) fn close(&self) {
        self.lease.connection().close();
    }

    /// How long nothing had moved when the connection stalled, now and as
    /// it changes; `None` while it flows.
    pub(crate) fn stalls(&self) -> tokio::sync::watch::Receiver<Option<Duration>> {
        self.lease.connection().pulse().watch()
    }

    /// Runs `input` with `sh -s` on the host, on the I/O runtime, within
    /// `deadline` if any. It runs only on the connection the daemon
    /// connection opened: once that is gone this fails rather than connect
    /// again, which could ask the user's key agent for another approval.
    /// Dropping the future stops the script.
    pub(crate) async fn script(
        &self,
        input: Vec<u8>,
        deadline: Option<Duration>,
    ) -> Result<Vec<u8>, ScriptError> {
        let lease = Arc::clone(&self.lease);
        on_io(async move { script::run(lease.connection(), &input, deadline).await })
            .await
            .map_err(ScriptError::Session)?
    }

    /// Runs `input` with `sh -s` on the host, as `rho-ui serve` runs a
    /// browser's script there ([`wire::SCRIPT`]), and returns what it
    /// printed and how it ended, in the server's words; `None` if the
    /// connection went with no word of how. Dropping the future stops the
    /// script.
    pub async fn relay_script(&self, input: Vec<u8>) -> Option<(Vec<u8>, wire::ScriptEnd)> {
        let lease = Arc::clone(&self.lease);
        let ran = on_io(async move {
            let connection = lease.connection();
            script::sh(connection, connection.script_slot().await, &input).await
        })
        .await
        .and_then(|ran| ran);
        crate::server::script_end(ran, self.host())
    }

    /// A stream to the Unix socket at `path` on the host, such as the rho
    /// daemon's, as `rho-ui serve` relays one for a browser
    /// ([`wire::SOCKET`]). It keeps the host's connection while open, as a
    /// link does, so the scripts after it never sign in again.
    ///
    /// # Errors
    ///
    /// Fails if sshd won't forward to the socket, or nothing listens there.
    pub async fn open_socket(
        &self,
        path: &str,
    ) -> Result<impl AsyncRead + AsyncWrite + Send + Unpin + 'static, DaemonError> {
        let lease = Arc::clone(&self.lease);
        let path = path.to_owned();
        let stream = on_io(async move { lease.connection().daemon(&path).await }).await??;
        Ok(Leased {
            stream,
            _lease: Arc::clone(&self.lease),
        })
    }
}

/// A stream that keeps its host's connection while open
/// ([`SshLink::open_socket`]).
struct Leased<S> {
    stream: S,
    _lease: Arc<Lease>,
}

impl<S: AsyncRead + Unpin> AsyncRead for Leased<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Leased<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.get_mut().stream).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_shutdown(cx)
    }
}
