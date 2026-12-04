//! A WebSocket bridge for tests, as `rho daemon serve --http` is one, in
//! the test's own process: on 127.0.0.1, it takes one token, refuses an
//! upgrade without it (401) or whose `Host` it wasn't told to allow (403),
//! with the bodies rho's bridge sends, and relays each upgrade to a
//! daemon's socket, such as a [`FakeDaemon`](crate::fake_daemon::FakeDaemon)'s,
//! one text frame per JSON-RPC message.
//!
//! [`FakeBridge::stall`] makes every WebSocket open now go quiet both
//! ways, as a link that went dark does, pongs included, while new ones
//! work, as after a wifi handoff; [`FakeBridge::resume`] brings them back.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use futures::{SinkExt as _, StreamExt as _};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader},
    net::{TcpListener, TcpStream},
    runtime::Runtime,
    sync::watch,
};
use tokio_tungstenite::tungstenite::{
    handshake::server::{ErrorResponse, Request, Response},
    http::{header, StatusCode},
    Message,
};

use crate::{bridge::BridgeAddress, platform};

/// A WebSocket bridge to one daemon. Dropping it stops it, and ends every
/// WebSocket open.
#[derive(Debug)]
pub struct FakeBridge {
    addr: SocketAddr,
    /// Whether each WebSocket opened is quiet ([`Self::stall`]).
    links: Links,
    _runtime: Runtime,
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
        let rules = Arc::new(Rules {
            token: format!("Bearer {token}"),
            socket: socket.to_owned(),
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
            _runtime: runtime,
        }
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

    /// Makes every WebSocket open now go quiet both ways, answering no
    /// ping. New ones work.
    pub fn stall(&self) {
        for dark in lock(&self.links).iter() {
            dark.send_replace(true);
        }
    }

    /// Lets every WebSocket [`Self::stall`] darkened move again.
    pub fn resume(&self) {
        for dark in lock(&self.links).iter() {
            dark.send_replace(false);
        }
    }
}

/// Whether each WebSocket opened is quiet, in the order opened.
type Links = Arc<Mutex<Vec<watch::Sender<bool>>>>;

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What the bridge takes.
struct Rules {
    /// The whole `Authorization` value it takes.
    token: String,
    /// The daemon's socket.
    socket: PathBuf,
}

/// Checks one upgrade as rho's bridge does, then relays it.
async fn serve(tcp: TcpStream, rules: Arc<Rules>, mut darkness: watch::Receiver<bool>) {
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
        if host.rsplit_once(':').map_or(host, |(name, _)| name) != "127.0.0.1" {
            return Err(refusal(StatusCode::FORBIDDEN, "Host header is not allowed"));
        }
        let presented = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok());
        if presented != Some(rules.token.as_str()) {
            return Err(refusal(StatusCode::UNAUTHORIZED, "invalid bearer token"));
        }
        Ok(response)
    };
    let Ok(socket) = tokio_tungstenite::accept_hdr_async(tcp, check).await else {
        return;
    };
    let Ok(daemon) = platform::endpoint::connect(&rules.socket).await else {
        return;
    };
    let (daemon_read, mut daemon_write) = tokio::io::split(daemon);
    let mut lines = BufReader::new(daemon_read).lines();
    let (mut sink, mut source) = socket.split();
    loop {
        if *darkness.borrow() {
            // Read nothing, so no ping is answered, until it is light.
            if darkness.wait_for(|dark| !dark).await.is_err() {
                return;
            }
        }
        tokio::select! {
            message = source.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    let line = format!("{}\n", text.as_str());
                    if daemon_write.write_all(line.as_bytes()).await.is_err() {
                        return;
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
            line = lines.next_line() => match line {
                Ok(Some(line)) => {
                    if sink.send(Message::text(line)).await.is_err() {
                        return;
                    }
                }
                _ => return,
            },
            changed = darkness.changed() => if changed.is_err() {
                return;
            },
        }
    }
}

/// A refused upgrade, with `body` as rho's bridge words it.
fn refusal(status: StatusCode, body: &str) -> ErrorResponse {
    let mut response = ErrorResponse::new(Some(body.to_owned()));
    *response.status_mut() = status;
    response
}
