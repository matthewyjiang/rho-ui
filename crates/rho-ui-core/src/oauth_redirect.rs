//! The loopback listener an MCP server's OAuth sign-in sends the browser
//! back to, on the machine rho-ui runs on, where its browser opens the
//! page: so a daemon on another machine signs a server in as one here
//! does. It takes the redirect and gives its whole URL, which rho-ui hands
//! the daemon over its connection (`rho/mcp/login/complete`); the daemon
//! checks its `state` and exchanges its code, so the code never leaves
//! this machine but for the daemon.
//!
//! It listens on `127.0.0.1` only, answers only a `GET` of
//! [`CALLBACK_PATH`], and stops once dropped. It runs on a thread of its
//! own rather than the daemon socket's runtime, which is for the socket.
//! Any local program can reach the port, so what it hands on is only ever
//! checked by the daemon, and a program that floods it or sends slowly
//! can't hold it long or grow its queue.

use std::{
    io::{self, Read as _, Write as _},
    net::{Ipv4Addr, TcpListener, TcpStream},
    thread,
    time::{Duration, Instant},
};

use futures::{channel::mpsc, StreamExt as _};

/// The path the browser comes back to, the one rho's daemon takes too.
pub(crate) const CALLBACK_PATH: &str = "/oauth/callback";

/// How often the listener looks for a connection, and so how long its
/// thread can outlive the listener: a person doesn't notice 50 ms, and
/// twenty idle wakes a second cost nothing.
const POLL: Duration = Duration::from_millis(50);

/// How long one connection has, all told, to send its request line and
/// headers, which a browser sends at once: past it, the connection is
/// dropped, so a local program that sends slowly holds up the browser's
/// redirect behind it by this much at most.
const REQUEST_TIME: Duration = Duration::from_secs(5);

/// The most of a request it reads, its line and headers. A tripwire, not
/// a size: common servers refuse far less (nginx's default header buffers
/// are 8 KiB, Node's limit is 16 KiB), and a redirect's code and `state`
/// are well under one.
const REQUEST_LIMIT: usize = 64 * 1024;

/// How many redirects wait for rho-ui to hand them on, besides the one
/// slot its one sender adds: a person's browser sends one, perhaps again
/// on a reload; more are dropped, so a flood of them grows nothing.
const QUEUE: usize = 4;

/// What the browser shows once its redirect is queued for the daemon,
/// which may yet refuse it, as one with another `state`: so it claims no
/// more than that rho-ui has it.
const BACK_PAGE: &str = "<!doctype html><meta charset=utf-8><title>Rho UI</title>\
<p>Rho UI has the sign-in. You can close this tab.</p>";

/// A listener for one sign-in's redirect, stopped when dropped: its
/// thread sees the queue's reader gone.
#[derive(Debug)]
pub struct RedirectListener {
    redirect_uri: String,
    redirects: mpsc::Receiver<String>,
}

impl RedirectListener {
    /// Listens on a free port of `127.0.0.1`.
    ///
    /// # Errors
    ///
    /// Fails if no port can be bound, or its thread can't start.
    pub fn bind() -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let origin = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
        let redirect_uri = format!("{origin}{CALLBACK_PATH}");
        let (sender, redirects) = mpsc::channel(QUEUE);
        thread::Builder::new()
            .name("oauth-redirect".to_owned())
            .spawn(move || serve(&listener, &origin, sender))?;
        Ok(Self {
            redirect_uri,
            redirects,
        })
    }

    /// Where the browser comes back to, which the sign-in names as its
    /// `redirect_uri`.
    pub fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }

    /// The next redirect's whole URL, query included.
    pub async fn next(&mut self) -> Option<String> {
        self.redirects.next().await
    }
}

/// Answers connections until nothing reads what it gives, handing on each
/// redirect, as `origin` and the request's target, while there is room.
fn serve(listener: &TcpListener, origin: &str, mut redirects: mpsc::Sender<String>) {
    while !redirects.is_closed() {
        match listener.accept() {
            Ok((stream, _)) => {
                let Some(head) = read_head(&stream) else {
                    continue;
                };
                let line = head.lines().next().unwrap_or_default();
                let answer = match callback_target(line) {
                    // Full, the queue holds the browser's redirect or a
                    // flood's, which the daemon refuses; this one is
                    // dropped, and its sender told to try again.
                    Some(target) => match redirects.try_send(format!("{origin}{target}")) {
                        Ok(()) => ("200 OK", BACK_PAGE),
                        Err(_) => ("503 Service Unavailable", "Busy. Reload this page."),
                    },
                    None => ("404 Not Found", "Not found."),
                };
                respond(&stream, answer);
            }
            // `WouldBlock` while none waits; anything else, as a
            // connection reset before it was taken, is that one's.
            Err(_) => thread::sleep(POLL),
        }
    }
}

/// Answers a request with `status` and `body`, as far as it takes them in
/// [`REQUEST_TIME`].
fn respond(stream: &TcpStream, (status, body): (&str, &str)) {
    if stream.set_write_timeout(Some(REQUEST_TIME)).is_err() {
        return;
    }
    let mut out = stream;
    let _ = write!(
        out,
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\n\
         content-length: {}\r\ncache-control: no-store\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// A request's line and headers, read whole, so closing doesn't reset what
/// the browser sends; `None` once it takes longer than [`REQUEST_TIME`] or
/// grows past [`REQUEST_LIMIT`].
fn read_head(stream: &TcpStream) -> Option<String> {
    // An accepted socket inherits non-blocking on some platforms.
    stream.set_nonblocking(false).ok()?;
    let deadline = Instant::now() + REQUEST_TIME;
    let mut head = Vec::new();
    let mut chunk = [0; 4096];
    let mut input = stream;
    while !head.windows(4).any(|end| end == b"\r\n\r\n") {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || head.len() > REQUEST_LIMIT {
            return None;
        }
        stream.set_read_timeout(Some(left)).ok()?;
        match input.read(&mut chunk).ok()? {
            0 => break,
            read => head.extend_from_slice(&chunk[..read]),
        }
    }
    String::from_utf8(head).ok()
}

/// The target of request line `line` when it is a `GET` of
/// [`CALLBACK_PATH`], with or without a query.
fn callback_target(line: &str) -> Option<&str> {
    let mut parts = line.split_ascii_whitespace();
    if parts.next()? != "GET" {
        return None;
    }
    let target = parts.next()?;
    let path = target.split_once('?').map_or(target, |(path, _)| path);
    (path == CALLBACK_PATH).then_some(target)
}

#[cfg(test)]
#[path = "oauth_redirect_tests.rs"]
mod tests;
