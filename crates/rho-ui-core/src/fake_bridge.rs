//! A WebSocket bridge for tests, as `rho daemon serve --http` is one, in
//! the test's own process: on 127.0.0.1, it takes one token, refuses an
//! upgrade without it (401) or whose `Host` it wasn't told to allow (403),
//! with the bodies rho's bridge sends, and relays each upgrade to a
//! daemon's socket, such as a [`FakeDaemon`](crate::fake_daemon::FakeDaemon)'s,
//! one text frame per JSON-RPC message. Once the daemon answers a hello
//! naming a codec, it relays the daemon's zstd stream as it comes, in
//! binary frames, as rho's does from 3.11 ([`FakeBridge::binary_frames`]
//! counts them).
//!
//! [`FakeBridge::stall`] makes every WebSocket open now go quiet both
//! ways, as a link that went dark does, pongs included, while new ones
//! work, as after a wifi handoff; [`FakeBridge::resume`] brings them back.
//! Those whose target runs on [`FakeBridge::heartbeat_clock`] count as
//! stalled then, and at no other time.
//! [`FakeBridge::swallow`] has the daemon never answer one method.
//!
//! It pairs devices by one-time code as rho 3.12's does: `POST /pair`
//! redeems a code [`FakeBridge::pairing_code`] minted, once, for a token of
//! the device's own, which it then takes too; one it never minted or
//! already redeemed is refused (403), and one [`FakeBridge::expire_codes`]
//! expired too (410), each with the body rho's sends.
//!
//! On every hello it relays it names the device whose token opened the
//! WebSocket (`bridge_device`), as rho's bridge does: [`DEVICE`] for the
//! token it started with, and the name a device's token got when it
//! redeemed a code; a bridge before 3.12 names none.
//!
//! [`FakeBridge::start`] runs one by hand, of which the daemon knows
//! nothing; [`FakeBridge::set_up`] sets one up for a
//! [`FakeDaemon`](crate::fake_daemon::FakeDaemon), which then pairs, lists
//! and revokes the devices whose tokens the bridge takes (`rho/device/*`):
//! a revoked token is refused from the next upgrade on.

mod tokens;

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

use futures::{SinkExt as _, StreamExt as _};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    net::{TcpListener, TcpStream},
    runtime::Runtime,
    sync::watch,
};
use tokio_tungstenite::tungstenite::{
    handshake::server::{ErrorResponse, Request, Response},
    http::{header, StatusCode},
    protocol::{frame::coding::CloseCode, CloseFrame},
    Message,
};

pub(crate) use tokens::SharedTokens;
use tokens::{Tokens, Unredeemed};

use crate::{
    bridge::{BridgeAddress, LocalNetwork},
    fake_daemon::FakeDaemon,
    platform, DaemonId, DeviceClientId, HeartbeatClock,
};

/// The private networks that fake bridges are said to be on
/// ([`FakeBridge::stand_on`]).
static NETWORKS: Mutex<Vec<(SocketAddr, LocalNetwork)>> = Mutex::new(Vec::new());

/// The private network the bridge at `addrs` is said to be on.
#[cfg(lan_trust)]
pub(crate) fn network_of(addrs: &[SocketAddr]) -> Option<LocalNetwork> {
    let networks = lock(&NETWORKS);
    let on = networks.iter().find(|(addr, _)| addrs == [*addr]);
    on.map(|(_, network)| network.clone())
}

/// The name of the token [`FakeBridge::start`] takes, as `rho daemon
/// bridge setup` names the one it makes.
pub const DEVICE: &str = "rho-ui";

/// A WebSocket bridge to one daemon. Dropping it stops it, and ends every
/// WebSocket open.
#[derive(Debug)]
pub struct FakeBridge {
    addr: SocketAddr,
    /// Whether each WebSocket opened is quiet ([`Self::stall`]).
    links: Links,
    binary_frames: Arc<AtomicUsize>,
    asked: Arc<Mutex<Vec<String>>>,
    before_3_12: Arc<AtomicBool>,
    swallowed: Arc<Mutex<Vec<String>>>,
    tokens: SharedTokens,
    clock: HeartbeatClock,
    _runtime: Runtime,
}

impl Drop for FakeBridge {
    fn drop(&mut self) {
        // Its port may be another bridge's next.
        lock(&NETWORKS).retain(|(addr, _)| *addr != self.addr);
    }
}

impl FakeBridge {
    /// A bridge to the daemon listening at `socket`, that takes `token` and
    /// allows the host `127.0.0.1` alone, as one bound there does.
    ///
    /// # Panics
    ///
    /// If it can't listen on 127.0.0.1.
    pub fn start(socket: &Path, token: &str) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime for the fake bridge");
        let listener = runtime
            .block_on(TcpListener::bind("127.0.0.1:0"))
            .expect("the fake bridge listens on 127.0.0.1");
        let addr = listener.local_addr().expect("a listener has an address");
        let links = Links::default();
        let opened = Arc::clone(&links);
        let binary_frames = Arc::new(AtomicUsize::new(0));
        let asked = Arc::default();
        let before_3_12 = Arc::default();
        let swallowed = Arc::default();
        let tokens = Arc::new(Mutex::new(Tokens::new(token, DEVICE)));
        let rules = Arc::new(Rules {
            socket: socket.to_owned(),
            binary_frames: Arc::clone(&binary_frames),
            asked: Arc::clone(&asked),
            before_3_12: Arc::clone(&before_3_12),
            swallowed: Arc::clone(&swallowed),
            tokens: Arc::clone(&tokens),
        });
        runtime.spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let (dark, darkness) = watch::channel(false);
                lock(&opened).push(dark);
                tokio::spawn(serve(tcp, Arc::clone(&rules), darkness));
            }
        });
        Self {
            addr,
            links,
            binary_frames,
            asked,
            before_3_12,
            swallowed,
            tokens,
            clock: HeartbeatClock::default(),
            _runtime: runtime,
        }
    }

    /// A bridge to `daemon`, that takes `token`, set up as `rho daemon
    /// bridge setup` sets one up: the daemon knows where it is, and its
    /// `rho/device/*` pair, list and revoke the devices whose tokens it
    /// takes, `token` among them as [`DEVICE`].
    ///
    /// # Panics
    ///
    /// If it can't listen on 127.0.0.1.
    pub fn set_up(daemon: &FakeDaemon, token: &str) -> Self {
        let bridge = Self::start(daemon.socket(), token);
        daemon.set_up_bridge(bridge.address().to_string(), Arc::clone(&bridge.tokens));
        bridge
    }

    /// As [`Self::set_up`], but the daemon has no bridge until
    /// `rho/mesh/listen` turns this one on.
    ///
    /// # Panics
    ///
    /// If it can't listen on 127.0.0.1.
    pub fn set_up_by_listen(daemon: &FakeDaemon, token: &str) -> Self {
        let bridge = Self::start(daemon.socket(), token);
        daemon.keep_bridge(bridge.address().to_string(), Arc::clone(&bridge.tokens));
        bridge
    }

    /// Has it act as a bridge before rho 3.12 does: it serves no `/pair`
    /// (404), and the daemon behind it answers hellos without its machine,
    /// which the hello's `host_info` asks for, as the bridge drops that from
    /// each hello it relays, and names no device on them.
    pub fn as_before_3_12(&self) {
        self.before_3_12.store(true, Ordering::Relaxed);
    }

    /// Has the daemon behind it never answer `method`, as one that hangs
    /// on it: the bridge passes on no request naming it.
    pub fn swallow(&self, method: &str) {
        lock(&self.swallowed).push(method.to_owned());
    }

    /// How many messages naming `method` clients sent through it, over
    /// every WebSocket.
    pub fn asked(&self, method: &str) -> usize {
        lock(&self.asked)
            .iter()
            .filter(|asked| *asked == method)
            .count()
    }

    /// How many binary frames of a daemon's zstd stream it has sent, over
    /// every WebSocket.
    pub fn binary_frames(&self) -> usize {
        self.binary_frames.load(Ordering::Relaxed)
    }

    /// Its address, by IP: `ws://127.0.0.1:{port}/ws`.
    ///
    /// # Panics
    ///
    /// Never: the address is well formed.
    pub fn address(&self) -> BridgeAddress {
        BridgeAddress::parse(&format!("ws://{}/ws", self.addr)).expect("a bridge address")
    }

    /// Its address by the name `localhost`, which it wasn't told to allow,
    /// so it refuses it, as a bridge refuses a `MagicDNS` name without
    /// `--allow-host`.
    ///
    /// # Panics
    ///
    /// Never: the address is well formed.
    pub fn address_by_name(&self) -> BridgeAddress {
        BridgeAddress::parse(&format!("ws://localhost:{}/ws", self.addr.port()))
            .expect("a bridge address")
    }

    /// How many connections reached it, whatever for.
    pub fn connections(&self) -> usize {
        lock(&self.links).len()
    }

    /// Has this process take it for one on `network`, a private one that
    /// `ws://` crosses only once the user trusts it, though it is on
    /// 127.0.0.1.
    pub fn stand_on(&self, network: LocalNetwork) {
        let mut networks = lock(&NETWORKS);
        networks.retain(|(addr, _)| *addr != self.addr);
        networks.push((self.addr, network));
    }

    /// The pairing string of the bridge at `address`, which takes `token`,
    /// on the machine `name`, as `rho daemon bridge setup` prints it.
    ///
    /// # Panics
    ///
    /// If `address` or `token` isn't a bridge's.
    pub fn pairing(address: &str, token: &str, name: &str) -> String {
        rho_protocol::TokenPairing::new(
            address.parse().expect("a bridge's address"),
            token.parse().expect("a bridge's token"),
            name,
        )
        .to_string()
    }

    /// A version-2 pairing string of the bridge at `address`, on the
    /// machine `name`, with a one-time code it mints now.
    ///
    /// # Panics
    ///
    /// If `address` isn't a bridge's.
    pub fn pairing_code(&self, address: &str, name: &str) -> String {
        lock(&self.tokens).mint(address, name).pairing
    }

    /// As [`Self::pairing_code`], a code that pairs only `client`, which
    /// the linked machine `by` vouches for, as rho 3.19's vouch mints.
    ///
    /// # Panics
    ///
    /// If `address` isn't a bridge's.
    pub fn vouched_code(
        &self,
        address: &str,
        name: &str,
        by: DaemonId,
        client: DeviceClientId,
    ) -> String {
        lock(&self.tokens)
            .mint_vouched(address, name, (by, client))
            .pairing
    }

    /// Whether it takes `token`.
    pub fn takes(&self, token: &str) -> bool {
        lock(&self.tokens)
            .device_of(&format!("Bearer {token}"))
            .is_some()
    }

    /// Lets every code minted so far and not yet redeemed expire.
    pub fn expire_codes(&self) {
        lock(&self.tokens).expire_codes();
    }

    /// Has the next `codes` it mints, a vouched device's included, be
    /// expired already, as if each waited past its time.
    pub fn expire_next_codes(&self, codes: u32) {
        lock(&self.tokens).expire_next(codes);
    }

    /// Each device that redeemed a code, in order: the name and platform it
    /// gave.
    pub fn paired(&self) -> Vec<(String, Option<String>)> {
        lock(&self.tokens).redeemed()
    }

    /// The device of every token it takes, by name.
    pub fn devices(&self) -> Vec<String> {
        let tokens = lock(&self.tokens);
        let devices = tokens.devices();
        devices.iter().map(|token| token.name.clone()).collect()
    }

    /// What the heartbeats of its clients run on, given it
    /// (`BridgeTarget::with_heartbeat_clock`): it moves only as
    /// [`Self::stall`] says.
    pub fn heartbeat_clock(&self) -> HeartbeatClock {
        self.clock.clone()
    }

    /// Makes every WebSocket open now go quiet both ways, answering no
    /// ping, for long enough that those on [`Self::heartbeat_clock`] count
    /// as stalled. New ones work. For a test whose WebSockets are all open:
    /// one still being opened may end up on either side.
    pub fn stall(&self) {
        for dark in lock(&self.links).iter() {
            dark.send_replace(true);
        }
        self.clock.silence();
    }

    /// Lets every WebSocket [`Self::stall`] darkened move again.
    pub fn resume(&self) {
        self.clock.resume();
        for dark in lock(&self.links).iter() {
            dark.send_replace(false);
        }
    }
}

/// Whether each WebSocket opened is quiet, in the order opened.
type Links = Arc<Mutex<Vec<watch::Sender<bool>>>>;

/// Locks `mutex`, whatever a test that panicked holding it left.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What the bridge takes.
struct Rules {
    /// The daemon's socket.
    socket: PathBuf,
    /// [`FakeBridge::binary_frames`].
    binary_frames: Arc<AtomicUsize>,
    /// [`FakeBridge::asked`]: each client message's method, as sent.
    asked: Arc<Mutex<Vec<String>>>,
    /// [`FakeBridge::as_before_3_12`].
    before_3_12: Arc<AtomicBool>,
    /// [`FakeBridge::swallow`]: the methods it passes on no request of.
    swallowed: Arc<Mutex<Vec<String>>>,
    /// The codes it minted, and the tokens it takes.
    tokens: SharedTokens,
}

impl Rules {
    /// Whether it passes on no request naming `method`
    /// ([`FakeBridge::swallow`]).
    fn swallows(&self, method: Option<&str>) -> bool {
        method.is_some_and(|method| {
            lock(&self.swallowed)
                .iter()
                .any(|swallowed| swallowed == method)
        })
    }
}

/// Whether `host`, a `Host` header's value, names the host the bridge
/// allows: `127.0.0.1`, with any port.
fn allowed_host(host: &str) -> bool {
    host.rsplit_once(':').map_or(host, |(name, _)| name) == "127.0.0.1"
}

/// Answers one connection: a pairing, or an upgrade, which it checks as
/// rho's bridge does, then relays.
async fn serve(tcp: TcpStream, rules: Arc<Rules>, mut darkness: watch::Receiver<bool>) {
    if is_post(&tcp).await {
        pair(tcp, &rules).await;
        return;
    }
    // The device whose token the upgrade presented.
    let mut device = String::new();
    #[expect(
        clippy::result_large_err,
        reason = "tungstenite's handshake callback returns its ErrorResponse"
    )]
    let check = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        let host = request
            .headers()
            .get(header::HOST)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !allowed_host(host) {
            return Err(refusal(StatusCode::FORBIDDEN, "Host header is not allowed"));
        }
        let presented = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        let tokens = lock(&rules.tokens);
        let Some(name) = tokens.device_of(presented) else {
            return Err(refusal(StatusCode::UNAUTHORIZED, "invalid bearer token"));
        };
        name.clone_into(&mut device);
        Ok(response)
    };
    let Ok(socket) = tokio_tungstenite::accept_hdr_async(tcp, check).await else {
        return;
    };
    let Ok(daemon) = platform::endpoint::connect(&rules.socket).await else {
        return;
    };
    let (daemon_read, mut daemon_write) = tokio::io::split(daemon);
    let mut daemon_read = BufReader::new(daemon_read);
    // What the daemon sent of a line not yet whole; none once compressed.
    let mut line = Some(Vec::new());
    let mut chunk = vec![0; 64 * 1024];
    let (mut sink, mut source) = socket.split();
    loop {
        if *darkness.borrow() {
            // Read nothing, so no ping is answered, until it is light.
            if darkness.wait_for(|dark| !dark).await.is_err() {
                return;
            }
        }
        tokio::select! {
            // First, so nothing that comes after `stall` gets through.
            biased;
            changed = darkness.changed() => if changed.is_err() {
                return;
            },
            message = source.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    let mut message = serde_json::from_str::<serde_json::Value>(text.as_str())
                        .unwrap_or_default();
                    let method = message.get("method").and_then(|method| method.as_str());
                    lock(&rules.asked).extend(method.map(str::to_owned));
                    if rules.swallows(method) {
                        continue;
                    }
                    let mut text = text.as_str().to_owned();
                    if method == Some("rho/hello") {
                        if let Some(params) = message.get_mut("params").and_then(|params| params.as_object_mut()) {
                            if rules.before_3_12.load(Ordering::Relaxed) {
                                params.remove("host_info");
                            } else {
                                params.insert("bridge_device".to_owned(), device.clone().into());
                            }
                        }
                        text = message.to_string();
                    }
                    let line = format!("{text}\n");
                    if daemon_write.write_all(line.as_bytes()).await.is_err() {
                        return;
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
            message = from_daemon(&mut daemon_read, &mut line, &mut chunk) => {
                let Some(message) = message else {
                    // As rho 3.11's bridge closes a client's socket once its
                    // daemon restarts or stops: 1000, not 1001.
                    let close = CloseFrame {
                        code: CloseCode::Normal,
                        reason: "".into(),
                    };
                    let _ = sink.send(Message::Close(Some(close))).await;
                    return;
                };
                if matches!(message, Message::Binary(_)) {
                    rules.binary_frames.fetch_add(1, Ordering::Relaxed);
                }
                if sink.send(message).await.is_err() {
                    return;
                }
            },
        }
    }
}

/// The daemon's next message, as the bridge sends it on: one line as a
/// text frame, until `line` is `None` because a hello answer named a codec,
/// then what the daemon sends next, as it comes, as a binary frame. rho's
/// switches on the answer to the hello it relayed, by id; the fake daemon
/// says `compression` in no other result, so any will do here.
/// Cancel-safe in `select!`: a partial line stays in `line`. `None` once
/// the daemon's socket ends or fails.
async fn from_daemon(
    daemon: &mut (impl AsyncBufRead + Unpin),
    line: &mut Option<Vec<u8>>,
    chunk: &mut [u8],
) -> Option<Message> {
    let Some(text) = line else {
        let read = daemon.read(chunk).await.ok().filter(|&read| read > 0)?;
        return Some(Message::binary(chunk[..read].to_vec()));
    };
    if daemon.read_until(b'\n', text).await.ok()? == 0 {
        return None;
    }
    let whole = String::from_utf8(std::mem::take(text)).ok()?;
    let whole = whole.trim_end_matches('\n').to_owned();
    let codec = serde_json::from_str::<serde_json::Value>(&whole)
        .is_ok_and(|message| message.pointer("/result/compression").is_some());
    if codec {
        *line = None;
    }
    Some(Message::text(whole))
}

/// A refused upgrade, with `body` as rho's bridge words it.
fn refusal(status: StatusCode, body: &str) -> ErrorResponse {
    let mut response = ErrorResponse::new(Some(body.to_owned()));
    *response.status_mut() = status;
    response
}

/// Whether the connection's request is a `POST`, as a pairing's is, not
/// the `GET` of an upgrade: read without taking it, as the upgrade reads
/// it again.
async fn is_post(tcp: &TcpStream) -> bool {
    let mut start = [0; 5];
    loop {
        match tcp.peek(&mut start).await {
            Ok(read) if read == start.len() => return &start == b"POST ",
            // Closed, or a method shorter than a `POST`'s whole.
            Ok(0) | Err(_) => return false,
            Ok(read) if !b"POST ".starts_with(&start[..read]) => return false,
            // The rest is yet to come.
            Ok(_) => tokio::task::yield_now().await,
        }
    }
}

/// Answers a `POST` as rho 3.12's bridge does: at `/pair`, redeems the
/// code for a new token of the device's own, once.
async fn pair(tcp: TcpStream, rules: &Rules) {
    let mut tcp = BufReader::new(tcp);
    let (mut path, mut host, mut length) = (String::new(), String::new(), 0);
    let mut line = String::new();
    while tcp.read_line(&mut line).await.is_ok_and(|read| read > 0) {
        let header = line.trim_end();
        if header.is_empty() {
            break;
        }
        if path.is_empty() {
            path = header.split(' ').nth(1).unwrap_or_default().to_owned();
        } else if let Some((name, value)) = header.split_once(':') {
            match name.to_ascii_lowercase().as_str() {
                "host" => value.trim().clone_into(&mut host),
                "content-length" => length = value.trim().parse().unwrap_or_default(),
                _ => {}
            }
        }
        line.clear();
    }
    let mut body = vec![0; length];
    if tcp.read_exact(&mut body).await.is_err() {
        return;
    }
    let (status, answer) = if path != "/pair" || rules.before_3_12.load(Ordering::Relaxed) {
        (StatusCode::NOT_FOUND, "not found".to_owned())
    } else if !allowed_host(&host) {
        (
            StatusCode::FORBIDDEN,
            "Host header is not allowed".to_owned(),
        )
    } else {
        match serde_json::from_slice::<rho_protocol::PairRequest>(&body) {
            Ok(request) => redeem(&mut lock(&rules.tokens), &request),
            Err(_) => (
                StatusCode::BAD_REQUEST,
                "the pairing is not {code, device_name, platform}".to_owned(),
            ),
        }
    };
    let response = format!(
        "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
        answer.len()
    );
    let _ = tcp.get_mut().write_all(response.as_bytes()).await;
    let _ = tcp.get_mut().shutdown().await;
}

/// Redeems `request`'s code, spending it whatever the answer, with the
/// status and body rho's bridge answers.
fn redeem(tokens: &mut Tokens, request: &rho_protocol::PairRequest) -> (StatusCode, String) {
    match tokens.redeem(request) {
        Err(Unredeemed::Unknown) => (
            StatusCode::FORBIDDEN,
            "the pairing code is not one this machine issued, or it was already used".to_owned(),
        ),
        Err(Unredeemed::Expired) => (
            StatusCode::GONE,
            "the pairing code expired; pair the device again".to_owned(),
        ),
        Ok(paired) => (
            StatusCode::OK,
            serde_json::to_string(&paired).expect("two strings encode"),
        ),
    }
}
