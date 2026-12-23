//! An ssh server for tests, in the test's own process: russh's server
//! side on 127.0.0.1, with a host key and a client key of its own, that
//! signs in only that client key. It runs each `exec` request with this
//! machine's `sh`, in a home of the test's choosing and an environment of
//! only `HOME`, `PATH` (`bin` in that home, where a test puts stand-ins,
//! then `/usr/bin:/bin`) and `SHELL` (`/bin/sh`), and the variables the
//! client sets (as an sshd whose `AcceptEnv` names them all). It refuses a
//! connection's session channels past [`MAX_SESSIONS`] open at once, as
//! sshd's `MaxSessions` does.
//! [`FakeSshd::hold_sessions`] leaves the session channels asked for
//! unconfirmed, as a slow link does for a moment, and it counts those it
//! took and those over. It forwards each `direct-streamlocal` channel to
//! the local socket it names, such as a [`FakeDaemon`](crate::fake_daemon::FakeDaemon)'s.
//!
//! [`FakeSshd::stall`] makes every connection open then go quiet both
//! ways and count as stalled, as a link that went dark for a while does,
//! while new ones work, as after a wifi handoff; [`FakeSshd::resume`]
//! brings them back, and [`FakeSshd::cut`] drops them.
//! [`FakeSshd::unreachable`] drops each new connection at once, as a host
//! the network can't reach, until [`FakeSshd::reachable`].
//!
//! [`FakeSshd::target`] reaches it with a client set up as the test asks:
//! which `known_hosts` file vouches for the host, and which key files it
//! signs in with. The client uses no key agent. Its heartbeat runs on the
//! server's own clock, which moves only as [`FakeSshd::stall`] says, so no
//! connection stalls because this machine is slow.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    pin::Pin,
    process::Stdio,
    sync::{
        atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Poll},
    time::Duration,
};

use futures::task::AtomicWaker;
use russh::{
    keys::{key::safe_rng, ssh_key::LineEnding, Algorithm, PrivateKey, PublicKey},
    server::{self, Auth, ChannelOpenHandle, Msg, PublicKeyOffer, Session, VerifiedPublicKey},
    Channel, ChannelId, ChannelMsg, ChannelOpenFailure, ChannelReadHalf, ChannelWriteHalf,
    MethodKind, MethodSet,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    runtime::Runtime,
    sync::{watch, Semaphore},
};

use crate::{
    heartbeat::{Clock, HeartbeatClock},
    hold::{Hold, Wake},
    platform,
    ssh::{AgentKeys, IdentityAgent, Resolved, SshTarget},
};

/// Which `known_hosts` file the client checks the server's key against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostKey {
    /// One that lists the server's key.
    Known,
    /// One that lists no key for the server.
    Unknown,
    /// One that lists another key of the same kind for the server, on its
    /// second line.
    Changed,
}

/// A key file the client may sign in with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientKey {
    /// The key the server accepts.
    Accepted,
    /// A key the server refuses.
    Refused,
    /// The accepted key, encrypted with a passphrase.
    Encrypted,
}

/// The session channels open at once on one connection, past which it
/// refuses another: the default of sshd's `MaxSessions`.
pub const MAX_SESSIONS: usize = 10;

/// The session channels clients have asked for that it didn't refuse,
/// and those of them that are over: the client closed them, or their
/// command ended.
#[derive(Clone, Copy, Debug, Default)]
struct Sessions {
    asked: usize,
    ended: usize,
}

/// A running fake ssh server. Dropping it stops it.
#[derive(Debug)]
pub struct FakeSshd {
    port: u16,
    /// Holds the client's key files and `known_hosts` files.
    dir: tempfile::TempDir,
    /// Keys clients offered to sign in with.
    key_offers: Arc<AtomicUsize>,
    /// Clients that signed in.
    sign_ins: Arc<AtomicUsize>,
    /// The start of what each daemon channel carried to the client.
    daemon_starts: DaemonStarts,
    /// Whether session channels asked for wait unconfirmed.
    hold_sessions: Hold,
    /// The session channels it took, and those of them over.
    sessions: watch::Sender<Sessions>,
    /// Numbers each target's host, so each gets a connection of its own.
    targets: AtomicUsize,
    /// The link of each connection it took.
    links: Arc<std::sync::Mutex<Vec<Arc<LinkState>>>>,
    /// Whether it drops each new connection at once.
    unreachable: Arc<AtomicBool>,
    /// The connections it dropped for that.
    turned_away: Arc<AtomicUsize>,
    /// The key offer it drops the connection at; none at 0.
    cut_at_offer: Arc<AtomicUsize>,
    /// What its clients' heartbeats run on.
    clock: HeartbeatClock,
    _runtime: Runtime,
}

impl FakeSshd {
    /// Starts a server whose commands run in `home`.
    ///
    /// # Panics
    ///
    /// If the OS refuses a thread, a port, or a temporary directory, or a
    /// key can't be made or written: a test can't go on without them.
    pub fn start(home: &Path) -> Self {
        Self::start_allowing(home, server::Config::default().max_auth_attempts)
    }

    /// As [`Self::start`], but hangs up on a client that tries another key
    /// after `refusals` were refused, as sshd does at its `MaxAuthTries`.
    ///
    /// # Panics
    ///
    /// As [`Self::start`].
    pub fn start_allowing(home: &Path, refusals: usize) -> Self {
        let dir = tempfile::tempdir().expect("a temporary directory for the fake sshd");
        let host_key = random_key();
        let accepted = random_key();
        let write = |name: &str, key: &PrivateKey| {
            key.write_openssh_file(dir.path().join(name), LineEnding::LF)
                .expect("the fake sshd writes a key file");
        };
        write(file_name(ClientKey::Accepted), &accepted);
        write(file_name(ClientKey::Refused), &random_key());
        write(
            file_name(ClientKey::Encrypted),
            &accepted
                .encrypt(&mut safe_rng(), "passphrase")
                .expect("an encrypted key"),
        );

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_io()
            .enable_time()
            .build()
            .expect("a runtime for the fake sshd");
        let listener = runtime
            .block_on(TcpListener::bind("127.0.0.1:0"))
            .expect("the fake sshd binds a port");
        let port = listener
            .local_addr()
            .expect("the fake sshd's address")
            .port();
        let known = |key: &PublicKey| {
            format!(
                "[127.0.0.1]:{port} {}\n",
                key.to_openssh().expect("an OpenSSH public key")
            )
        };
        let known_hosts = [
            (HostKey::Known, known(host_key.public_key())),
            (HostKey::Unknown, String::new()),
            (
                HostKey::Changed,
                format!("# rotated\n{}", known(random_key().public_key())),
            ),
        ];
        for (which, text) in known_hosts {
            std::fs::write(dir.path().join(known_hosts_name(which)), text)
                .expect("the fake sshd writes a known_hosts file");
        }

        let config = Arc::new(server::Config {
            keys: vec![host_key],
            methods: MethodSet::from(&[MethodKind::PublicKey][..]),
            max_auth_attempts: refusals,
            auth_rejection_time: Duration::ZERO,
            auth_rejection_time_initial: Some(Duration::ZERO),
            ..server::Config::default()
        });
        let key_offers: Arc<AtomicUsize> = Arc::default();
        let sign_ins: Arc<AtomicUsize> = Arc::default();
        let cut_at_offer: Arc<AtomicUsize> = Arc::default();
        let daemon_starts = DaemonStarts::default();
        let hold_sessions = Hold::default();
        let sessions = watch::Sender::new(Sessions::default());
        let links: Arc<std::sync::Mutex<Vec<Arc<LinkState>>>> = Arc::default();
        let sshd = Sshd {
            home: home.to_path_buf(),
            accepted: accepted.public_key().clone(),
            key_offers: Arc::clone(&key_offers),
            sign_ins: Arc::clone(&sign_ins),
            cut_at_offer: Arc::clone(&cut_at_offer),
            daemon_starts: Arc::clone(&daemon_starts),
            hold_sessions: hold_sessions.clone(),
            sessions: sessions.clone(),
            open_sessions: Arc::new(Semaphore::new(MAX_SESSIONS)),
        };
        let unreachable: Arc<AtomicBool> = Arc::default();
        let turned_away: Arc<AtomicUsize> = Arc::default();
        runtime.spawn(serve(
            listener,
            config,
            sshd,
            Arc::clone(&links),
            Arc::clone(&unreachable),
            Arc::clone(&turned_away),
        ));
        Self {
            port,
            dir,
            key_offers,
            sign_ins,
            daemon_starts,
            hold_sessions,
            sessions,
            targets: AtomicUsize::new(0),
            links,
            unreachable,
            turned_away,
            cut_at_offer,
            clock: HeartbeatClock::default(),
            _runtime: runtime,
        }
    }

    /// Makes every connection open now pass nothing either way, as a link
    /// that went dark, for long enough that their clients count them
    /// stalled, until [`Self::resume`]; connections made after work. For a
    /// test whose connections are all open: one still being opened may end
    /// up on either side.
    pub fn stall(&self) {
        self.set_links(LinkState::DARK);
        self.clock.silence();
    }

    /// Has the clients of every connection open now count it stalled while
    /// it still passes bytes, until [`Self::resume`]: the moment a dark link
    /// is back and its client reads what came before noticing.
    pub fn seem_stalled(&self) {
        self.clock.silence();
    }

    /// Lets every connection [`Self::stall`] darkened pass bytes again.
    pub fn resume(&self) {
        self.clock.resume();
        self.set_links(LinkState::UP);
    }

    /// Drops every connection open now, as a link that broke.
    pub fn cut(&self) {
        self.set_links(LinkState::CUT);
    }

    /// Drops the connection the `offer`th key from now comes over, counted
    /// from 1, in place of answering it, as a link that broke under the
    /// sign-in.
    pub fn cut_at_offer(&self, offer: usize) {
        self.cut_at_offer
            .store(self.key_offers() + offer, Ordering::SeqCst);
    }

    /// Drops each new connection at once, until [`Self::reachable`].
    pub fn unreachable(&self) {
        self.unreachable.store(true, Ordering::Relaxed);
    }

    /// Takes new connections again.
    pub fn reachable(&self) {
        self.unreachable.store(false, Ordering::Relaxed);
    }

    /// How many connections it dropped while [`Self::unreachable`].
    pub fn turned_away(&self) -> usize {
        self.turned_away.load(Ordering::Relaxed)
    }

    fn set_links(&self, state: u8) {
        let links = self
            .links
            .lock()
            .expect("the links' mutex is never held across a panic");
        for link in links.iter() {
            link.set(state);
        }
    }

    /// Reaches this server as a user whose `known_hosts` lists its key,
    /// signing in with the key it accepts.
    pub fn target(&self) -> SshTarget {
        self.target_with(HostKey::Known, &[ClientKey::Accepted])
    }

    /// Reaches this server with the `known_hosts` file `host_key` and the
    /// key files `keys`, in that order. Each target gets a host name, and
    /// so a connection, of its own.
    pub fn target_with(&self, host_key: HostKey, keys: &[ClientKey]) -> SshTarget {
        let number = self.targets.fetch_add(1, Ordering::Relaxed);
        let route = Resolved {
            hostname: "127.0.0.1".to_owned(),
            port: self.port,
            user: "tester".to_owned(),
            identity_files: keys.iter().map(|&key| self.key_file(key)).collect(),
            certificate_files: Vec::new(),
            skipped: Vec::new(),
            agent_keys: AgentKeys::Configured,
            identity_agent: IdentityAgent::Off,
            known_hosts: vec![self.known_hosts(host_key)],
            trust_file: Some(self.known_hosts(host_key)),
            hash_known_hosts: false,
            host_key_alias: None,
            revoked_host_keys: Vec::new(),
        };
        SshTarget::routed(
            format!("fake-sshd-{}-{number}", self.port),
            route,
            Clock::Test(self.clock.clone()),
        )
    }

    /// The port it listens on, at 127.0.0.1: for an ssh config that
    /// reaches it, as a program that runs `ssh -G` reads.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The `known_hosts` file [`Self::target_with`] uses for `host_key`.
    pub fn known_hosts(&self, host_key: HostKey) -> PathBuf {
        self.dir.path().join(known_hosts_name(host_key))
    }

    /// The key file [`Self::target_with`] uses for `key`.
    pub fn key_file(&self, key: ClientKey) -> PathBuf {
        self.dir.path().join(file_name(key))
    }

    /// How many keys clients offered to sign in with.
    pub fn key_offers(&self) -> usize {
        self.key_offers.load(Ordering::SeqCst)
    }

    /// How many times a client signed in: one for each connection.
    pub fn sign_ins(&self) -> usize {
        self.sign_ins.load(Ordering::SeqCst)
    }

    /// The first [`DAEMON_START`] bytes each daemon channel carried to the
    /// client, in the order the channels opened: the daemon's hello
    /// answer, and how what follows it is encoded.
    pub fn daemon_starts(&self) -> Vec<Vec<u8>> {
        self.daemon_starts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Leaves each session channel asked for from now on unconfirmed, as
    /// a slow link does for a moment, until [`Self::confirm_sessions`].
    pub fn hold_sessions(&self) {
        self.hold_sessions.hold();
    }

    /// Confirms the session channels [`Self::hold_sessions`] held, and
    /// each asked for from now on.
    pub fn confirm_sessions(&self) {
        self.hold_sessions.release();
    }

    /// Waits until clients have asked for `count` session channels it
    /// didn't refuse.
    pub async fn sessions_asked(&self, count: usize) {
        self.sessions_are(|sessions| sessions.asked >= count).await;
    }

    /// Waits until every session channel it took is over: none stays
    /// open, holding one of the sessions sshd allows a connection.
    pub async fn sessions_ended(&self) {
        self.sessions_are(|sessions| sessions.ended == sessions.asked)
            .await;
    }

    async fn sessions_are(&self, want: impl Fn(&Sessions) -> bool) {
        let mut sessions = self.sessions.subscribe();
        // The sender lives as long as `self`.
        let _ = sessions.wait_for(want).await;
    }
}

/// Takes each connection to `listener`, through a link of its own that
/// `links` keeps, and serves it as `sshd`; drops it at once while
/// `unreachable`, counting those in `turned_away`.
async fn serve(
    listener: TcpListener,
    config: Arc<server::Config>,
    sshd: Sshd,
    links: Arc<std::sync::Mutex<Vec<Arc<LinkState>>>>,
    unreachable: Arc<AtomicBool>,
    turned_away: Arc<AtomicUsize>,
) {
    while let Ok((stream, _)) = listener.accept().await {
        if unreachable.load(Ordering::Relaxed) {
            turned_away.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        let config = Arc::clone(&config);
        let sshd = Sshd {
            open_sessions: Arc::new(Semaphore::new(MAX_SESSIONS)),
            ..sshd.clone()
        };
        let link = Arc::new(LinkState::default());
        links
            .lock()
            .expect("the links' mutex is never held across a panic")
            .push(Arc::clone(&link));
        let stream = FakeLink { stream, link };
        tokio::spawn(async move {
            if let Ok(session) = server::run_stream(config, stream, sshd).await {
                let _ = session.await;
            }
        });
    }
}

fn file_name(key: ClientKey) -> &'static str {
    match key {
        ClientKey::Accepted => "id_accepted",
        ClientKey::Refused => "id_refused",
        ClientKey::Encrypted => "id_encrypted",
    }
}

fn known_hosts_name(host_key: HostKey) -> &'static str {
    match host_key {
        HostKey::Known => "known_hosts_known",
        HostKey::Unknown => "known_hosts_unknown",
        HostKey::Changed => "known_hosts_changed",
    }
}

fn random_key() -> PrivateKey {
    PrivateKey::random(&mut safe_rng(), Algorithm::Ed25519).expect("an Ed25519 key")
}

/// The server's side of one client's connection.
#[derive(Clone)]
struct Sshd {
    home: PathBuf,
    accepted: PublicKey,
    key_offers: Arc<AtomicUsize>,
    sign_ins: Arc<AtomicUsize>,
    cut_at_offer: Arc<AtomicUsize>,
    daemon_starts: DaemonStarts,
    hold_sessions: Hold,
    sessions: watch::Sender<Sessions>,
    /// A permit for each session channel open on this connection, held
    /// ones too, of [`MAX_SESSIONS`].
    open_sessions: Arc<Semaphore>,
}

impl server::Handler for Sshd {
    type Error = russh::Error;

    fn auth_publickey_offered(
        &mut self,
        _user: &str,
        _offer: PublicKeyOffer<'_>,
    ) -> impl std::future::Future<Output = Result<Auth, Self::Error>> + Send {
        let offer = self.key_offers.fetch_add(1, Ordering::SeqCst) + 1;
        std::future::ready(if offer == self.cut_at_offer.load(Ordering::SeqCst) {
            Err(russh::Error::Disconnect)
        } else {
            Ok(Auth::Accept)
        })
    }

    fn auth_publickey(
        &mut self,
        _user: &str,
        key: VerifiedPublicKey<'_>,
    ) -> impl std::future::Future<Output = Result<Auth, Self::Error>> + Send {
        let accepted = key.public_key.key_data() == self.accepted.key_data();
        if accepted {
            self.sign_ins.fetch_add(1, Ordering::SeqCst);
        }
        std::future::ready(Ok(if accepted {
            Auth::Accept
        } else {
            Auth::reject()
        }))
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        let Ok(open) = Arc::clone(&self.open_sessions).try_acquire_owned() else {
            // As sshd words its refusal.
            reply.reject(ChannelOpenFailure::ConnectFailed).await;
            return Ok(());
        };
        // Held or not as it is asked for, whenever its task runs; before
        // it counts as asked, so a test that saw it asked acts after.
        let wait = self.hold_sessions.arrive();
        self.sessions.send_modify(|sessions| sessions.asked += 1);
        let sshd = self.clone();
        // In a task, so a held channel doesn't hold up the connection's
        // other messages, such as the close of one before it.
        tokio::spawn(async move {
            // Only a release wakes it: nothing here ends the hold, and
            // this task's `sshd` keeps it alive.
            let wake = wait.woken().await;
            debug_assert_eq!(wake, Wake::Released, "sshd ends no hold");
            reply.accept().await;
            let sessions = sshd.sessions.clone();
            run_session(channel, sshd).await;
            sessions.send_modify(|sessions| sessions.ended += 1);
            drop(open);
        });
        Ok(())
    }

    fn exec_request(
        &mut self,
        channel: ChannelId,
        _command: &[u8],
        session: &mut Session,
    ) -> impl std::future::Future<Output = Result<(), Self::Error>> + Send {
        std::future::ready(session.channel_success(channel))
    }

    async fn channel_open_direct_streamlocal(
        &mut self,
        channel: Channel<Msg>,
        socket_path: &str,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        match platform::endpoint::connect(Path::new(socket_path)).await {
            Ok(daemon) => {
                reply.accept().await;
                let start = {
                    let mut starts = self
                        .daemon_starts
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    starts.push(Vec::new());
                    starts.len() - 1
                };
                let starts = Arc::clone(&self.daemon_starts);
                tokio::spawn(relay_daemon(channel.into_stream(), daemon, move |read| {
                    let mut starts = starts
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let kept = &mut starts[start];
                    let room = DAEMON_START.saturating_sub(kept.len());
                    kept.extend_from_slice(&read[..read.len().min(room)]);
                }));
            }
            Err(_) => reply.reject(ChannelOpenFailure::ConnectFailed).await,
        }
        Ok(())
    }
}

/// How many bytes of each daemon channel [`FakeSshd::daemon_starts`]
/// keeps: the hello answer and the start of what follows.
pub const DAEMON_START: usize = 4096;

/// The start of what each daemon channel carried, by channel.
type DaemonStarts = Arc<std::sync::Mutex<Vec<Vec<u8>>>>;

/// Relays `channel` and `daemon` each way until both end, as
/// `copy_bidirectional` does: an end shuts the other side's writing down,
/// and an error ends both. Shows `seen` each read of the daemon's.
async fn relay_daemon(
    channel: impl AsyncRead + AsyncWrite,
    daemon: impl AsyncRead + AsyncWrite,
    mut seen: impl FnMut(&[u8]),
) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let (mut from_client, mut to_client) = tokio::io::split(channel);
    let (mut from_daemon, mut to_daemon) = tokio::io::split(daemon);
    let up = async {
        tokio::io::copy(&mut from_client, &mut to_daemon).await?;
        to_daemon.shutdown().await
    };
    let down = async {
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let read = from_daemon.read(&mut buffer).await?;
            if read == 0 {
                return to_client.shutdown().await;
            }
            seen(&buffer[..read]);
            to_client.write_all(&buffer[..read]).await?;
        }
    };
    let _: std::io::Result<_> = tokio::try_join!(up, down);
}

/// Runs the command of the session channel's `exec` request with `sh -c`
/// in `sshd`'s home, with its stdin from the channel and its stdout and
/// stderr to it. Then sends its exit status and closes the channel.
async fn run_session(channel: Channel<Msg>, sshd: Sshd) {
    let home = sshd.home;
    let (mut read, write) = channel.split();
    let mut path = home.join("bin").into_os_string();
    path.push(":/usr/bin:/bin");
    let mut env: Vec<(OsString, OsString)> = vec![
        ("HOME".into(), home.clone().into_os_string()),
        ("PATH".into(), path),
        ("SHELL".into(), "/bin/sh".into()),
    ];
    let command = loop {
        match read.wait().await {
            Some(ChannelMsg::SetEnv {
                variable_name,
                variable_value,
                ..
            }) => env.push((variable_name.into(), variable_value.into())),
            Some(ChannelMsg::Exec { command, .. }) => {
                break String::from_utf8_lossy(&command).into_owned();
            }
            Some(_) => {}
            None => return,
        }
    };
    let code = piped(&mut read, &write, &command, &home, &env).await;
    let _ = write.exit_status(code).await;
    let _ = write.eof().await;
    let _ = write.close().await;
}

/// Runs `command` with `sh -c` in `home` with `env`, its stdin from the
/// channel and its stdout and stderr to it, and returns its exit status.
async fn piped(
    read: &mut ChannelReadHalf,
    write: &ChannelWriteHalf<Msg>,
    command: &str,
    home: &Path,
    env: &[(OsString, OsString)],
) -> u32 {
    let spawned = tokio::process::Command::new("sh")
        .arg("-c")
        .arg(command)
        .current_dir(home)
        .env_clear()
        .envs(env.iter().cloned())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn();
    let Ok(mut child) = spawned else {
        return 127;
    };
    let (Some(mut stdin), Some(mut stdout), Some(mut stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return 127;
    };
    let (mut out, mut err) = (write.make_writer(), write.make_writer_ext(Some(1)));
    let feed = async {
        let _ = tokio::io::copy(&mut read.make_reader(), &mut stdin).await;
        drop(stdin);
    };
    let _ = tokio::join!(
        feed,
        tokio::io::copy(&mut stdout, &mut out),
        tokio::io::copy(&mut stderr, &mut err)
    );
    child
        .wait()
        .await
        .ok()
        .and_then(|status| status.code())
        .and_then(|code| u32::try_from(code).ok())
        .unwrap_or(255)
}

/// Whether one connection's link passes bytes ([`FakeSshd::stall`]).
#[derive(Debug, Default)]
struct LinkState {
    state: AtomicU8,
    /// The task reading the stream, and the one writing to it, woken as the
    /// link changes: a read waiting on a quiet client sees a cut at once.
    reader: AtomicWaker,
    writer: AtomicWaker,
}

impl LinkState {
    const UP: u8 = 0;
    const DARK: u8 = 1;
    const CUT: u8 = 2;

    fn set(&self, state: u8) {
        // A cut link stays cut.
        if self.state.load(Ordering::Relaxed) == Self::CUT {
            return;
        }
        self.state.store(state, Ordering::Release);
        self.reader.wake();
        self.writer.wake();
    }

    /// `Ready` with what to do now, or `Pending` until the link is up
    /// again. `side` is the [`Self::reader`] or the [`Self::writer`].
    fn poll(&self, side: &AtomicWaker, cx: &Context<'_>) -> Poll<std::io::Result<()>> {
        side.register(cx.waker());
        match self.state.load(Ordering::Acquire) {
            Self::UP => Poll::Ready(Ok(())),
            Self::DARK => Poll::Pending,
            _ => Poll::Ready(Err(std::io::ErrorKind::ConnectionReset.into())),
        }
    }
}

/// A connection's stream, which passes bytes only while its link is up.
struct FakeLink {
    stream: TcpStream,
    link: Arc<LinkState>,
}

impl AsyncRead for FakeLink {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        std::task::ready!(self.link.poll(&self.link.reader, cx))?;
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for FakeLink {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        std::task::ready!(self.link.poll(&self.link.writer, cx))?;
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        std::task::ready!(self.link.poll(&self.link.writer, cx))?;
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
