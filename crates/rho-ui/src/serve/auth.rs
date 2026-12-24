//! Who may use the server: a page that holds its token.
//!
//! The server prints a URL with the token in its fragment, `/#token=...`,
//! which a browser never sends anywhere: the page reads it, keeps it for
//! the tab, and offers it with each WebSocket it opens, as a subprotocol
//! ([`wire::token_protocol`]), since a browser's WebSocket takes no header
//! of its own. A cookie would do too, but a browser sends a cookie to
//! every port on its host, so the token would reach any other server
//! there. The page's files hold no secret and need no token.
//!
//! A WebSocket must also come from a page this server served, as its
//! `Origin` says: with the token alone, a page another server on this
//! machine serves, which can't read this page's storage, couldn't connect
//! anyway, but this keeps it so even if the token leaked to one.
//!
//! Last, the page must be of the server's own version, which it names as a
//! second subprotocol ([`wire::version_protocol`]). The token outlives an
//! update of the server (`restart.rs`), so a page from before one still has
//! it, and would write its own version's state.

use std::{fmt::Write as _, sync::Arc};

use axum::{
    extract::{Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use rho_ui_core::server::wire;

use crate::store::SCHEMA_VERSION;

/// The secret a page must hold: 32 random bytes, in hex.
#[derive(Debug)]
pub(crate) struct Token(String);

impl Token {
    /// A new token, from the operating system's random source.
    ///
    /// # Panics
    ///
    /// If the operating system has no random source to read.
    pub(crate) fn new() -> Self {
        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes).expect("the OS has a random source");
        let hex = bytes.iter().fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        });
        Self(hex)
    }

    /// The token whose hex is `hex`, if it is one's.
    pub(crate) fn from_hex(hex: String) -> Option<Self> {
        let whole = hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit());
        whole.then_some(Self(hex))
    }

    /// The token, for the URL the server prints.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// The subprotocol a WebSocket offers the token as, which the server
    /// names back when it accepts.
    pub(crate) fn protocol(&self) -> String {
        wire::token_protocol(&self.0)
    }

    /// Whether `offered` is the token's subprotocol, in time that doesn't
    /// depend on where they differ.
    fn matches(&self, offered: &str) -> bool {
        let ours = self.protocol();
        let (ours, theirs) = (ours.as_bytes(), offered.as_bytes());
        ours.len() == theirs.len()
            && ours
                .iter()
                .zip(theirs)
                .fold(0, |differ, (a, b)| differ | (a ^ b))
                == 0
    }
}

impl Default for Token {
    fn default() -> Self {
        Self::new()
    }
}

/// What a page must show to be let in.
#[derive(Debug)]
pub(crate) struct Entry {
    pub(crate) token: Arc<Token>,
    /// The server's rho-ui version, which the page's must equal.
    pub(crate) version: String,
}

/// Lets a request for an endpoint through if it holds the token, comes from a
/// page of this server's, and is of its version: a WebSocket, or a plain
/// request to `wire::PULSE`, where a page asks why its WebSocket failed, as
/// a browser doesn't say. Any other request is for the page's files, or for
/// the fixed page a sign-in comes back to (`oauth_return.rs`).
///
/// The token comes first, and all without it get one answer, so that says
/// nothing of the server's version, its database or the `Host` it was asked
/// at.
///
/// # Panics
///
/// Never: an offer that matched the token is a header value already.
pub(crate) async fn check(
    State(entry): State<Arc<Entry>>,
    request: Request,
    next: Next,
) -> Response {
    let Entry { token, version } = &*entry;
    let headers = request.headers();
    let offers: Vec<String> = if is_websocket(headers) {
        offered_protocols(headers).map(str::to_owned).collect()
    } else if request.uri().path() == wire::PULSE {
        asked_protocols(headers).collect()
    } else {
        return next.run(request).await;
    };
    let Some(held) = offers.iter().find(|offered| token.matches(offered)) else {
        return (
            StatusCode::UNAUTHORIZED,
            "rho-ui serve: open the URL it printed when it started, with its token",
        )
            .into_response();
    };
    if !same_origin(headers) {
        return (
            StatusCode::FORBIDDEN,
            [(wire::HOST_HEADER, "changed")],
            "rho-ui serve: from another site, or through a proxy that changed the Host header",
        )
            .into_response();
    }
    if !offers.contains(&wire::version_protocol(version)) {
        return (
            StatusCode::CONFLICT,
            [(wire::SCHEMA_HEADER, SCHEMA_VERSION.to_string())],
            "rho-ui serve: this page is of another version; reload it",
        )
            .into_response();
    }
    let accepted = HeaderValue::from_str(held).expect("the token's protocol is a header value");
    let mut response = next.run(request).await;
    // Named back, as a client that offered subprotocols refuses an answer
    // without one; every endpoint's answer gets it here.
    if response.status() == StatusCode::SWITCHING_PROTOCOLS {
        response
            .headers_mut()
            .insert(header::SEC_WEBSOCKET_PROTOCOL, accepted);
    }
    response
}

/// The token and the version a plain request names, as the subprotocols a
/// WebSocket would offer.
fn asked_protocols(headers: &HeaderMap) -> impl Iterator<Item = String> + '_ {
    let named = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let token = named(header::AUTHORIZATION.as_str())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(wire::token_protocol);
    let version = named(wire::VERSION_HEADER).map(wire::version_protocol);
    token.into_iter().chain(version)
}

/// The subprotocols a WebSocket offers.
fn offered_protocols(headers: &HeaderMap) -> impl Iterator<Item = &str> {
    headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|protocols| protocols.split(','))
        .map(str::trim)
}

fn is_websocket(headers: &HeaderMap) -> bool {
    headers
        .get(header::UPGRADE)
        .is_some_and(|upgrade| upgrade.as_bytes().eq_ignore_ascii_case(b"websocket"))
}

/// Whether the request's `Origin` is the server it was sent to, as a page
/// this server served sends; one with no `Origin` is no browser's. Behind a
/// proxy that serves it over https, the page's origin is `https://` at the
/// `Host` the proxy passes on, whose port, if it names https's own, a
/// browser leaves out.
fn same_origin(headers: &HeaderMap) -> bool {
    let header = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let (Some(origin), Some(host)) = (header(header::ORIGIN), header(header::HOST)) else {
        return false;
    };
    match origin.split_once("://") {
        Some(("http", site)) => site == host,
        Some(("https", site)) => site == host.strip_suffix(":443").unwrap_or(host),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use axum::http::{header, HeaderMap, HeaderValue};

    use super::same_origin;

    /// Only the page this server served may open a WebSocket, straight from
    /// it or through an https proxy that passes its `Host` on, as Tailscale
    /// Serve and Caddy do.
    #[test]
    fn only_this_servers_own_page_is_of_its_origin() {
        let cases = [
            ("http://127.0.0.1:8765", "127.0.0.1:8765", true),
            ("http://[::1]:8765", "[::1]:8765", true),
            ("https://box.tail1234.ts.net", "box.tail1234.ts.net", true),
            ("https://box.example", "box.example:443", true),
            // The same `Host` straight from the page, on http's own port.
            ("http://box.example", "box.example", true),
            ("https://box.example:8443", "box.example:8443", true),
            ("https://[fd7a::1]", "[fd7a::1]:443", true),
            // Another site, port or scheme.
            ("https://evil.example", "box.example", false),
            ("https://box.example.evil.example", "box.example", false),
            ("https://box.example", "box.example:8443", false),
            ("https://box.example:8443", "box.example", false),
            ("https://127.0.0.1", "127.0.0.1:8765", false),
            ("http://box.example", "box.example:443", false),
            ("http://127.0.0.1:1", "127.0.0.1:8765", false),
            ("ftp://box.example", "box.example", false),
            ("box.example", "box.example", false),
            ("null", "box.example", false),
            ("", "", false),
            // A proxy that names itself in place of the browser's `Host`.
            ("https://box.example", "127.0.0.1:8765", false),
        ];
        for (origin, host, ours) in cases {
            let mut headers = HeaderMap::new();
            headers.insert(header::ORIGIN, HeaderValue::from_static(origin));
            headers.insert(header::HOST, HeaderValue::from_static(host));
            // Says nothing: a page's own request can carry it.
            headers.insert("x-forwarded-host", HeaderValue::from_static("evil.example"));
            headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
            assert_eq!(same_origin(&headers), ours, "{origin:?} to {host:?}");
            headers.remove(header::ORIGIN);
            assert!(!same_origin(&headers), "no origin to {host:?}");
        }
    }
}
