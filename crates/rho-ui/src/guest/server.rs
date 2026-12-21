//! A share owns a server, including the executor running its connections.
//! Dropping just axum's accept loop would leave existing HTTP tasks alive.

use std::{
    net::TcpListener,
    sync::Arc,
    thread,
    time::{Duration, Instant, SystemTime},
};

use axum::{
    extract::{rejection::JsonRejection, DefaultBodyLimit, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use serde::Deserialize;
use tokio::sync::{mpsc, oneshot, watch};

use super::{Access, Rejected, Request, LIFETIME, MAX_PROMPT};
use crate::serve::{guest_files, Token, Web};

#[cfg(test)]
mod tests;

#[cfg(not(test))]
const ADDRESS: &str = "127.0.0.1:8788";
#[cfg(test)]
const ADDRESS: &str = "127.0.0.1:0";

#[derive(Clone, Copy)]
struct Deadline {
    wall: SystemTime,
    monotonic: Instant,
}

impl Deadline {
    fn after(lifetime: Duration) -> Self {
        Self {
            wall: SystemTime::now() + lifetime,
            monotonic: Instant::now() + lifetime,
        }
    }

    fn passed(self) -> bool {
        Instant::now() >= self.monotonic || SystemTime::now() >= self.wall
    }

    async fn wait(self) {
        // Monotonic time can pause during suspend. Check wall time even
        // without traffic, at the same cadence as a guest poll.
        while !self.passed() {
            tokio::time::sleep(
                self.monotonic
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_secs(1)),
            )
            .await;
        }
    }
}

pub(crate) struct Listener {
    url: String,
    expires: Deadline,
    revoke: watch::Sender<bool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Listener {
    pub(crate) fn start(
        origin: &str,
        access: Access,
        requests: mpsc::Sender<Request>,
    ) -> Result<Self, String> {
        let origin = origin.trim();
        let origin = origin.strip_suffix('/').unwrap_or(origin);
        if origin != format!("http://{ADDRESS}")
            && !url::Url::parse(origin).is_ok_and(|url| {
                url.scheme() == "https" && url.origin().ascii_serialization() == origin
            })
        {
            return Err(format!("Enter an HTTPS origin or http://{ADDRESS}"));
        }
        let web = Web::built_in();
        #[cfg(test)]
        let web = web.unwrap_or_else(|_| {
            Web::Dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/web").into())
        });
        #[cfg(not(test))]
        let web = web?;
        let socket = TcpListener::bind(ADDRESS)
            .map_err(|error| format!("Can't listen on {ADDRESS}: {error}"))?;
        #[cfg(test)]
        let origin = &format!("http://{}", socket.local_addr().unwrap());
        Self::listen(
            socket,
            web,
            origin,
            access,
            requests,
            Deadline::after(LIFETIME),
        )
        .map_err(|error| format!("Can't start guest server: {error}"))
    }

    fn listen(
        socket: TcpListener,
        web: Web,
        origin: &str,
        access: Access,
        requests: mpsc::Sender<Request>,
        expires: Deadline,
    ) -> std::io::Result<Self> {
        socket.set_nonblocking(true)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let socket = {
            let _entered = runtime.enter();
            tokio::net::TcpListener::from_std(socket)?
        };
        let token = Token::new();
        let url = format!("{origin}/guest#{}", token.as_str());
        let (revoke, mut revoked) = watch::channel(false);
        let share = Share {
            origin: origin.to_owned(),
            token,
            access,
            requests,
            expires,
            revoked: revoked.clone(),
        };
        // JSON can encode one input byte as six bytes (\u0000). Reserve
        // room for the fields and the 64 hex digits of the token as well.
        let app = Router::new()
            .route(
                "/guest/feed",
                post(feed).layer(DefaultBodyLimit::max(6 * MAX_PROMPT + 128)),
            )
            .with_state(Arc::new(share))
            .fallback_service(guest_files(web));
        let thread = thread::Builder::new().spawn(move || {
            runtime.block_on(async {
                tokio::select! {
                    biased;
                    _ = revoked.changed() => (),
                    () = expires.wait() => (),
                    _ = axum::serve(socket, app) => (),
                }
            });
            // Don't wait for blocking file reads during revocation.
            runtime.shutdown_background();
        })?;
        Ok(Self {
            url,
            expires,
            revoke,
            thread: Some(thread),
        })
    }

    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    pub(crate) fn expires(&self) -> chrono::DateTime<chrono::Local> {
        self.expires.wall.into()
    }

    pub(crate) fn active(&self) -> bool {
        !self.expires.passed() && !self.revoke.is_closed()
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.revoke.send(true);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Share {
    origin: String,
    token: Token,
    access: Access,
    requests: mpsc::Sender<Request>,
    expires: Deadline,
    revoked: watch::Receiver<bool>,
}

impl Share {
    fn closed(&self) -> bool {
        *self.revoked.borrow() || self.expires.passed()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Feed {
    #[serde(default)]
    token: String,
    prompt: Option<String>,
}

async fn feed(
    State(share): State<Arc<Share>>,
    headers: HeaderMap,
    body: Result<Json<Feed>, JsonRejection>,
) -> Result<Response, StatusCode> {
    let Json(Feed { token, prompt }) = body.map_err(|error| error.status())?;
    let origins = headers.get_all(header::ORIGIN);
    let expected = share.token.as_str().as_bytes();
    if !origins.iter().eq([share.origin.as_str()])
        || token.len() != expected.len()
        || expected
            .iter()
            .zip(token.bytes())
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            != 0
        || share.closed()
    {
        return Err(StatusCode::FORBIDDEN);
    }
    if let Some(text) = &prompt {
        if share.access != Access::Prompt {
            return Err(StatusCode::FORBIDDEN);
        }
        if text.len() > MAX_PROMPT {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
    }
    let (reply, answer) = oneshot::channel();
    share
        .requests
        .try_send(Request { prompt, reply })
        .map_err(|error| match error {
            mpsc::error::TrySendError::Full(_) => StatusCode::CONFLICT,
            mpsc::error::TrySendError::Closed(_) => StatusCode::FORBIDDEN,
        })?;
    let snapshot = match answer.await {
        Ok(Ok(snapshot)) => snapshot,
        Ok(Err(Rejected::Unknown)) => return Err(StatusCode::BAD_GATEWAY),
        Ok(Err(Rejected::Busy)) => return Err(StatusCode::CONFLICT),
        Ok(Err(Rejected::Closed)) | Err(_) => return Err(StatusCode::FORBIDDEN),
    };
    let response = ([(header::CACHE_CONTROL, "no-store")], Json(snapshot)).into_response();
    if share.closed() {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(response)
}
