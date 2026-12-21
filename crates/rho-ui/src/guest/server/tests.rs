use std::{
    io::{Read as _, Write as _},
    net::{SocketAddr, TcpStream},
    time::Duration,
};

use super::*;
use crate::guest::Snapshot;
use serde_json::json;

const ORIGIN: &str = "https://share.example";
const TIMEOUT: Duration = Duration::from_secs(5);

struct Guest {
    listener: Listener,
    address: SocketAddr,
    requests: mpsc::Receiver<Request>,
    _dir: tempfile::TempDir,
}

impl Guest {
    fn new(access: Access, lifetime: Duration) -> Self {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = socket.local_addr().unwrap();
        let dir = tempfile::tempdir().unwrap();
        for file in ["index.html", "rho-ui.js", "secret.js"] {
            std::fs::write(dir.path().join(file), file).unwrap();
        }
        let (send, requests) = mpsc::channel(1);
        let listener = Listener::listen(
            socket,
            Web::dir(dir.path().to_owned()).unwrap(),
            ORIGIN,
            access,
            send,
            Deadline::after(lifetime),
        )
        .unwrap();
        Self {
            listener,
            address,
            requests,
            _dir: dir,
        }
    }

    fn token(&self) -> &str {
        self.listener
            .url()
            .strip_prefix("https://share.example/guest#")
            .unwrap()
    }

    fn send(&self, method: &str, path: &str, origin: &str, body: &str) -> TcpStream {
        let mut stream = TcpStream::connect(self.address).unwrap();
        stream.set_read_timeout(Some(TIMEOUT)).unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\
            {origin}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        stream
    }

    fn post(&self, body: &serde_json::Value) -> TcpStream {
        self.send(
            "POST",
            "/guest/feed",
            &format!("Origin: {ORIGIN}\r\n"),
            &body.to_string(),
        )
    }

    async fn next(&mut self) -> Request {
        tokio::time::timeout(TIMEOUT, self.requests.recv())
            .await
            .unwrap()
            .unwrap()
    }
}

fn response(mut stream: TcpStream, status: u16) -> String {
    let mut received = String::new();
    stream.read_to_string(&mut received).unwrap();
    assert!(
        received.starts_with(&format!("HTTP/1.1 {status} ")),
        "unexpected reply: {received}"
    );
    received.split_once("\r\n\r\n").unwrap().1.to_owned()
}

/// No owner bootstrap, daemon transport or arbitrary files on the forwarded port.
#[test]
fn only_guest_assets_are_public() {
    let guest = Guest::new(Access::View, LIFETIME);
    let get = |path| guest.send("GET", path, "", "");
    assert_eq!(response(get("/guest"), 200), "index.html");
    assert_eq!(response(get("/rho-ui.js"), 200), "rho-ui.js");
    for path in [
        "/",
        "/index.html",
        "/secret.js",
        "/script",
        "/socket",
        "/state",
    ] {
        response(get(path), 404);
    }
}

/// A poll needs both credentials. Even with them, a viewer cannot enqueue text.
#[tokio::test]
async fn only_authorized_polls_reach_the_owner() {
    let mut guest = Guest::new(Access::View, LIFETIME);
    let poll = json!({"token": guest.token()});
    for origin in [
        "",
        "Origin: https://other.example\r\n",
        "Origin: https://share.example\r\nOrigin: null\r\n",
    ] {
        response(
            guest.send("POST", "/guest/feed", origin, &poll.to_string()),
            403,
        );
    }
    response(guest.post(&json!({})), 403);
    response(
        guest.post(&json!({"token": "x".repeat(guest.token().len())})),
        403,
    );
    response(
        guest.post(&json!({"token": guest.token(), "prompt": "hello"})),
        403,
    );
    let socket = guest.post(&poll);
    let request = guest.next().await;
    assert!(request.prompt.is_none());
    let snapshot = Snapshot {
        messages: vec![],
        writable: false,
        truncated: false,
    };
    assert!(request.reply.send(Ok(snapshot.clone())).is_ok());
    assert_eq!(
        serde_json::from_str::<Snapshot>(&response(socket, 200)).unwrap(),
        snapshot
    );
}

/// Revoke with an accepted prompt still awaiting the owner's decision.
#[tokio::test]
async fn revoke_closes_pending_requests_and_releases_port() {
    let mut guest = Guest::new(Access::Prompt, LIFETIME);
    response(
        guest.post(&json!({"token": guest.token(), "prompt": "x".repeat(MAX_PROMPT + 1)})),
        413,
    );
    let prompt = json!({"token": guest.token(), "prompt": "hello"});
    let first = guest.post(&prompt);
    let request = guest.next().await;
    assert_eq!(request.prompt.as_deref(), Some("hello"));
    assert!(request.reply.send(Err(Rejected::Busy)).is_ok());
    response(first, 409);
    let pending = guest.post(&prompt);
    let request = guest.next().await;
    drop(guest.listener);
    assert!(request.reply.is_closed());
    assert!(response_is_empty(pending));
    assert!(TcpListener::bind(guest.address).is_ok());
}

fn response_is_empty(mut stream: TcpStream) -> bool {
    matches!(stream.read(&mut [0]), Ok(0))
}

/// Expiry also tears down a live request, without an owner or guest poll.
#[tokio::test]
async fn expiry_cancels_an_unanswered_poll() {
    let mut guest = Guest::new(Access::View, Duration::from_secs(1));
    let pending = guest.post(&json!({"token": guest.token()}));
    let mut request = guest.next().await;
    tokio::time::timeout(TIMEOUT, request.reply.closed())
        .await
        .unwrap();
    assert!(!guest.listener.active());
    assert!(response_is_empty(pending));
}
