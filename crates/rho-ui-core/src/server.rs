//! Reaching a machine through `rho-ui serve`, as rho-ui's web build does: the
//! browser can't run a program or reach a Unix socket, so the server, on
//! that machine, does both for it, each over a WebSocket of its own
//! ([`wire`] lists them). It is the same work an ssh server does for the
//! desktop app's remote machines (`ssh.rs`), and rho-ui asks the same of
//! it: the setup script (`setup.rs`) starts the daemon and says
//! where it listens, the server relays that socket, and every script after
//! runs as `sh -s` there.

mod heartbeat;
mod linked;
pub mod settings;
mod state;
mod stream;
mod update;
pub mod wire;
mod ws;

use std::{future::Future, pin::pin, sync::Arc, time::Duration};

use futures::future::{pending, select, Either};
use rho_protocol::{Client, ClientHello, HelloResponse, Notifications};
use serde::{de::DeserializeOwned, Serialize};
use tokio::sync::watch;

pub use self::linked::{LinkedError, LinkedTarget};
pub use self::state::{SharedNews, SharedState, StateDone, StateWriter, NO_SERVER};
pub(crate) use self::stream::WsStream;
pub use self::update::{NoUpdate, ServerUpdate};
use self::ws::{Frame, Unopened};
pub use crate::setup::Setup;
use crate::{
    daemon::{handshake, DaemonError, Machine, Reach, Start},
    exec::{on_io, within},
    heartbeat::{Monitored, Pulse},
    host::served_environment,
    link::{Ending, Link, Output, ScriptError},
    setup,
};

/// What a page is told whose token the server refuses: each start of
/// `rho-ui serve` makes a new one, so a page from before a restart can't
/// come back by itself, nor by a reload.
const OLD_LINK: &str = "This page's link is out of date. Open the address that rho-ui serve \
                        printed when it last started.";

/// What a page is told that was opened without a token, as from a bookmark:
/// the page takes it out of the address bar.
pub const NO_KEY: &str =
    "This address is missing its key. Open the whole address that rho-ui serve \
                      printed when it last started.";

/// What a page is told that a server of another version refuses.
const UPDATED: &str = "Rho UI was updated. Reload this page.";

/// What a page is told whose own address isn't the one its requests name to
/// the server, as when a proxy in front puts another `Host` in.
const CHANGED_HOST: &str = "A proxy in front of Rho UI changed the Host header. Set it to \
                                pass Host on as the browser sent it, then reload this page.";

/// Whether `why` is what a page is told that the server refused for good.
pub fn refused_page(why: &str) -> bool {
    [OLD_LINK, NO_KEY, UPDATED, CHANGED_HOST].contains(&why)
}

/// How long a page tries the daemon before it runs the setup script. Several
/// round trips of a slow link fit, so only a daemon that is stuck, restarts or
/// still waits for its login shell takes longer.
const DIRECT_LIMIT: Duration = Duration::from_secs(5);

/// A machine reached through `rho-ui serve`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerTarget {
    /// Where the server listens, as `http://127.0.0.1:8765`.
    address: String,
    /// The token the server printed, which each WebSocket offers.
    token: String,
    /// The page's rho-ui version, which the server compares with its own.
    version: String,
    rho: String,
    /// The ssh host of the machine, when the server reaches a remote one
    /// for the browser; `None` for the server's own.
    machine: Option<String>,
}

impl ServerTarget {
    /// The machine of the server at `address`, an `http://` URL with no
    /// path, as `http://127.0.0.1:8765`, which printed `token`, for a page
    /// of rho-ui `version`. It runs the program `rho` there.
    pub fn new(
        address: impl Into<String>,
        token: impl Into<String>,
        version: impl Into<String>,
    ) -> Self {
        Self {
            address: address.into(),
            token: token.into(),
            version: version.into(),
            rho: "rho".to_owned(),
            machine: None,
        }
    }

    /// The remote machine at ssh host `host` instead, which the server
    /// reaches over ssh, as the desktop app on its machine would.
    #[must_use]
    pub fn with_machine(mut self, host: impl Into<String>) -> Self {
        self.machine = Some(host.into());
        self
    }

    /// Whether it is the server's own machine, not one it reaches over ssh.
    pub(crate) fn is_own(&self) -> bool {
        self.machine.is_none()
    }

    /// Lists SSH aliases on the server, or signs in to the host selected
    /// by [`Self::with_machine`], with the key the person just approved, if any.
    ///
    /// # Errors
    ///
    /// Returns the login problem or a failure to reach the server.
    pub async fn ssh(
        &self,
        trust: Option<wire::HostKeyOffer>,
    ) -> Result<Vec<String>, wire::SshProblem> {
        use wire::SshProblem;

        let server = self.clone();
        let ask = async move {
            let asked = server.ask(wire::SSH, &trust);
            within(crate::connection::CONNECT_TIMEOUT, asked).await
        };
        match on_io(ask).await {
            Ok(Ok(Ok(answer))) => answer,
            Ok(Ok(Err(error))) if !matches!(error, DaemonError::Offline(_)) => {
                Err(SshProblem::Failed(error.to_string()))
            }
            _ => Err(SshProblem::Offline),
        }
    }

    /// Sends `asked` to `endpoint` over a WebSocket of its own, and returns
    /// what the server answers, both as JSON. Call it on the I/O runtime.
    pub(crate) async fn ask<R: DeserializeOwned>(
        &self,
        endpoint: &str,
        asked: &(impl Serialize + Sync),
    ) -> Result<R, DaemonError> {
        let garbled = |error: serde_json::Error| DaemonError::Unreachable(error.to_string());
        let gone = || DaemonError::Offline("the connection to rho-ui serve closed".to_owned());
        let asked = serde_json::to_string(asked).map_err(garbled)?;
        let url = self.link().url(endpoint, &[]);
        let (mut send, mut receive) = Box::pin(ws::open(&url, self))
            .await
            .map_err(|error| self.refused(error))?;
        send.send_text(&asked).await.map_err(|_| gone())?;
        match receive.recv().await {
            Some(Frame::Text(json)) => serde_json::from_str(&json).map_err(garbled),
            _ => Err(gone()),
        }
    }

    /// Runs `rho` on the machine to start its daemon: a name looked up on
    /// the server's PATH, or a path.
    #[must_use]
    pub fn with_rho(mut self, rho: impl Into<String>) -> Self {
        self.rho = rho.into();
        self
    }

    /// The subprotocols each WebSocket to it offers.
    fn protocols(&self) -> [String; 2] {
        [
            wire::token_protocol(&self.token),
            wire::version_protocol(&self.version),
        ]
    }

    /// Why a WebSocket that opens for any page of the server's didn't.
    fn refused(&self, error: Unopened) -> DaemonError {
        DaemonError::Unreachable(
            match error {
                Unopened::Away(why) => {
                    return DaemonError::Offline(format!("couldn't reach rho-ui serve: {why}"));
                }
                Unopened::Page(why) => why,
                Unopened::Updated(_) => UPDATED,
                Unopened::Refused(_) if self.token.is_empty() => NO_KEY,
                Unopened::Refused(_) => OLD_LINK,
            }
            .to_owned(),
        )
    }

    /// The `rho` program it runs on the machine; see [`Self::with_rho`].
    pub(crate) fn rho(&self) -> &str {
        &self.rho
    }

    /// A link to the server, for scripts to run there whether or not its
    /// daemon answers. Opening one costs nothing: each script opens a
    /// WebSocket of its own.
    pub(crate) fn link(&self) -> ServerLink {
        ServerLink {
            target: Arc::new(self.clone()),
            pulse: None,
        }
    }
}

/// The server one [`ServerTarget`]'s connection reached. Links are equal
/// when they came from one connection.
#[derive(Clone, Debug)]
pub struct ServerLink {
    target: Arc<ServerTarget>,
    /// The heartbeat of the daemon connection it came from, or its own
    /// ([`Self::watched`]).
    pulse: Option<Arc<Pulse>>,
}

impl PartialEq for ServerLink {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.target, &other.target)
    }
}

impl Eq for ServerLink {}

impl ServerLink {
    /// The machine, as messages name it: its ssh host, or the server's
    /// address.
    pub(crate) fn name(&self) -> &str {
        self.target
            .machine
            .as_deref()
            .unwrap_or(&self.target.address)
    }

    /// This link with a heartbeat of its own, which beats while anything
    /// holds it: for a connection to the daemon, or a script with no deadline.
    pub(crate) fn watched(&self) -> Self {
        Self {
            target: Arc::clone(&self.target),
            pulse: Some(heartbeat::start(&self.target)),
        }
    }

    /// Whether its heartbeat ended or stalled.
    fn is_lost(&self) -> bool {
        (self.pulse.as_ref()).is_some_and(|pulse| pulse.is_cut() || pulse.is_stalled())
    }

    /// Resolves once its heartbeat stalls or ends; never for a link with
    /// none.
    fn lost(&self) -> impl Future<Output = ()> + 'static {
        let watched = self.pulse.clone().map(|pulse| (pulse.watch(), pulse));
        async move {
            let Some((mut stalls, pulse)) = watched else {
                return pending().await;
            };
            // Any change: a stall may end before this is polled.
            if stalls.borrow().is_none() {
                select(pin!(stalls.changed()), pin!(pulse.lost())).await;
            }
        }
    }

    pub(crate) fn over_ssh(&self) -> bool {
        self.target.machine.is_some()
    }

    /// How long the server had been silent when the daemon connection
    /// stalled, now and as it changes; see [`Link::stalls`].
    pub(crate) fn stalls(&self) -> Option<watch::Receiver<Option<Duration>>> {
        self.pulse.as_ref().map(|pulse| pulse.watch())
    }

    /// Closes the daemon connection it came from.
    pub(crate) fn close(&self) {
        if let Some(pulse) = &self.pulse {
            pulse.cut();
        }
    }

    /// The WebSocket URL of `endpoint`, one of [`wire`]'s, with `query`
    /// and the machine's `machine=` ([`wire::MACHINE`]).
    fn url(&self, endpoint: &str, query: &[(&str, &str)]) -> String {
        let address = &self.target.address;
        let address = address
            .strip_prefix("http")
            .map_or_else(|| address.clone(), |rest| format!("ws{rest}"));
        let machine = self
            .target
            .machine
            .as_deref()
            .map(|host| (wire::MACHINE, host));
        let query: Vec<String> = query
            .iter()
            .copied()
            .chain(machine)
            .map(|(key, value)| format!("{key}={}", percent_encode(value)))
            .collect();
        match query.as_slice() {
            [] => format!("{address}{endpoint}"),
            _ => format!("{address}{endpoint}?{}", query.join("&")),
        }
    }

    /// Runs `input` with `sh -s` there, within `deadline` if any, and
    /// returns what it printed. Dropping the future closes the WebSocket,
    /// and the server kills the script.
    ///
    /// The script's WebSocket is its own: a lost network can leave it dead,
    /// yet open, while the daemon's recovers. So without a deadline it ends
    /// once this link's heartbeat stalls or ends. A link without one waits on
    /// ([`ServerTarget::link`]).
    pub(crate) async fn script(
        &self,
        input: Vec<u8>,
        deadline: Option<Duration>,
        on_restart: wire::OnRestart,
    ) -> Result<Vec<u8>, ScriptError> {
        let query: &[_] = match on_restart {
            wire::OnRestart::Waits => &[],
            wire::OnRestart::Ends => &[("on_restart", "ends")],
        };
        let url = self.url(wire::SCRIPT, query);
        let target = Arc::clone(&self.target);
        let ran = async move {
            let (mut send, mut receive) = ws::open(&url, &target)
                .await
                .map_err(|error| ScriptError::Session(target.refused(error)))?;
            // It says how a script ended, so without that the link went.
            let gone = || {
                let why = "the connection to rho-ui serve closed".to_owned();
                ScriptError::Session(DaemonError::Offline(why))
            };
            if send.send(input).await.is_err() {
                return Err(gone());
            }
            let mut stdout = Vec::new();
            while let Some(frame) = receive.recv().await {
                match frame {
                    Frame::Binary(bytes) => stdout.extend(bytes),
                    Frame::Text(json) => {
                        let end: wire::ScriptEnd =
                            serde_json::from_str(&json).map_err(|error| {
                                ScriptError::Failed(format!(
                                    "rho-ui serve said something else: {error}"
                                ))
                            })?;
                        #[cfg(feature = "ssh")]
                        if let Some(failure) = end.ssh {
                            return Err(ScriptError::Session(DaemonError::Ssh(failure)));
                        }
                        let ending = match end.ending {
                            wire::Ending::Exited(code) => Ending::Exited(code),
                            wire::Ending::Killed(signal) => Ending::Killed(signal),
                            wire::Ending::NotStarted(why) if end.offline => {
                                return Err(ScriptError::Session(DaemonError::Offline(why)));
                            }
                            wire::Ending::NotStarted(why) => Ending::NotStarted(why),
                        };
                        let output = Output {
                            stdout,
                            stderr: end.stderr.into_bytes(),
                            ending,
                        };
                        return output.result();
                    }
                }
            }
            Err(gone())
        };
        let lost = self.lost();
        let ran = async move {
            match deadline {
                Some(deadline) => Box::pin(within(deadline, ran))
                    .await
                    .unwrap_or(Err(ScriptError::TimedOut(deadline))),
                None => match select(pin!(ran), pin!(lost)).await {
                    Either::Left((ran, _)) => ran,
                    Either::Right(_) => {
                        let why = "the connection to rho-ui serve was lost".to_owned();
                        Err(ScriptError::Session(DaemonError::Offline(why)))
                    }
                },
            }
        };
        Box::pin(on_io(ran)).await.map_err(ScriptError::Session)?
    }

    /// Whether the server can't be reached now.
    async fn is_away(&self) -> bool {
        let url = self.url(wire::PULSE, &[]);
        let opened = Box::pin(ws::open(&url, &self.target)).await;
        matches!(opened, Err(Unopened::Away(_)))
    }

    /// A stream to the Unix socket `socket` there, the daemon's, which fails
    /// once the link's heartbeat ends, one of its own if the link has none
    /// ([`Self::watched`]): its WebSocket alone may never hear of a lost
    /// network.
    pub(crate) async fn socket(&self, socket: &str) -> Result<Monitored<WsStream>, DaemonError> {
        let url = self.url(wire::SOCKET, &[("path", socket)]);
        let (send, receive) = ws::open(&url, &self.target).await.map_err(|error| {
            let why = format!(
                "couldn't reach Rho's socket {socket} through {}: {error}",
                self.name()
            );
            match error {
                Unopened::Away(_) => DaemonError::Offline(why),
                Unopened::Refused(_) => DaemonError::Unreachable(why),
                Unopened::Page(why) => DaemonError::Unreachable(why.to_owned()),
                Unopened::Updated(_) => DaemonError::Unreachable(UPDATED.to_owned()),
            }
        })?;
        let pulse = self
            .pulse
            .clone()
            .unwrap_or_else(|| heartbeat::start(&self.target));
        Ok(Monitored::new(WsStream::new(send, receive), pulse))
    }
}

/// How `rho-ui serve` says a script it ran over ssh ended, `ran`, on the
/// remote machine at `host`: the inverse of what [`ServerLink::script`]
/// reads. `None` if the connection went with no word of how.
#[cfg(ssh)]
pub(crate) fn script_end(
    ran: Result<Output, DaemonError>,
    host: &str,
) -> Option<(Vec<u8>, wire::ScriptEnd)> {
    let output = match ran {
        Ok(output) => output,
        Err(error) => return Some((Vec::new(), (&error).into())),
    };
    let ending = match output.ending {
        Ending::Exited(code) => wire::Ending::Exited(code),
        Ending::Killed(signal) => wire::Ending::Killed(signal),
        Ending::NotStarted(why) => wire::Ending::NotStarted(why),
        Ending::Refused => wire::Ending::NotStarted(format!("{host}'s sshd wouldn't run sh")),
        Ending::Cut => return None,
    };
    let end = wire::ScriptEnd {
        ssh: None,
        ending,
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        offline: false,
    };
    Some((output.stdout, end))
}

/// Connects to the daemon on `target`'s machine, starting it there first
/// if none runs and `start` says to, and completes the handshake as
/// `hello`. Runs on the I/O runtime.
pub(crate) async fn connect(
    target: &ServerTarget,
    hello: ClientHello,
    start: Start,
) -> Result<(Client, Notifications, HelloResponse, Machine), DaemonError> {
    let server = target.link().watched();
    let link = Link::Server(server.clone());
    let through = async |socket: String| {
        let stream = server.socket(&socket).await?;
        let where_ = format!("at {socket} through {}", server.name());
        handshake(stream, hello.clone(), &where_, Reach::Remote).await
    };
    // What the server knows itself, so nothing runs there.
    let own = async || {
        let asked = target.ask::<Option<Setup>>(wire::SETUP, &());
        within(DIRECT_LIMIT, asked).await.ok()?.ok()?
    };
    let directly = async {
        if !target.is_own() {
            return None;
        }
        let own = own().await?;
        let reached = through(own.socket.clone()).await.ok()?;
        // Without it, sessions need the script's environment.
        reached.0.host_info()?;
        Some((reached, own))
    };
    let reached = async {
        if let Ok(Some(reached)) = within(DIRECT_LIMIT, Box::pin(directly)).await {
            return Ok(reached);
        }
        // Whatever failed: a browser can't tell a socket nobody listens on
        // from a server that is away. The script starts or replaces the
        // daemon, or says what is wrong.
        let mut setup = setup::run(&link, target.rho(), start).await?;
        let reached = through(setup.socket.clone()).await?;
        if target.is_own() && reached.0.host_info().is_some() {
            if let Some(own) = own().await {
                setup.environment = own.environment;
            }
        }
        Ok((reached, setup))
    };
    let ((client, notifications, hello), setup) = match Box::pin(reached).await {
        // The link failed under the script or the handshake.
        Err(DaemonError::Unreachable(why) | DaemonError::NotRunning(why))
            if server.is_lost() || server.is_away().await =>
        {
            return Err(DaemonError::Offline(why));
        }
        reached => reached?,
    };
    let environment = match client.host_info() {
        Some(info) if target.is_own() => {
            served_environment(setup.environment, info.login_environment.clone())
        }
        _ => setup.environment,
    };
    let machine = Machine {
        environment,
        home: Some(setup.home),
        paths: client
            .host_info()
            .map_or(crate::HostPathStyle::Unix, |info| info.paths),
        link: Some(link),
        wire: None,
    };
    Ok((client, notifications, hello, machine))
}

/// `text` for a URL's query: bytes other than letters, digits and `-._~/`
/// as `%XX`.
fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}
