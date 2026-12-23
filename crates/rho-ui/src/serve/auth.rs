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
//! anyway, but this keeps it so even if the token leaked to one. A proxy
//! that passes on a `Host` of its own, not the browser's, makes its page's
//! `Origin` differ from it: `--allow-origin` names that page's origin
//! ([`AllowedOrigin`]), which then needs the token all the same.

use std::{fmt::Write as _, sync::Arc};

use axum::{
    extract::{Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use rho_ui_core::server::wire;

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

/// What lets a WebSocket through: the token, from a page this server
/// served or from one at an origin `--allow-origin` names.
#[derive(Debug, Default)]
pub(crate) struct Gate {
    pub(crate) token: Token,
    pub(crate) origins: Vec<AllowedOrigin>,
}

impl Gate {
    /// Whether `headers`' `Origin` may open a WebSocket.
    fn admits(&self, headers: &HeaderMap) -> bool {
        same_origin(headers)
            || headers
                .get(header::ORIGIN)
                .and_then(|origin| origin.to_str().ok())
                .and_then(AllowedOrigin::parse_origin)
                .is_some_and(|origin| self.origins.contains(&origin))
    }
}

/// An origin whose pages may open a WebSocket whatever `Host` the request
/// carries, as `--allow-origin` names it: https, or http on a loopback
/// address, as from a proxy that `ssh -L` reaches. It is kept as a browser
/// sends it, lowercase and without the scheme's own port, and must match
/// exactly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AllowedOrigin(String);

impl AllowedOrigin {
    /// Parses `entry`, such as `https://rho.example`.
    ///
    /// # Errors
    ///
    /// Why `entry` isn't one, for the command line.
    pub(crate) fn parse(entry: &str) -> Result<Self, String> {
        let url = url::Url::parse(entry).ok().filter(is_origin);
        let loopback = |url: &url::Url| match url.host() {
            Some(url::Host::Domain(name)) => name == "localhost",
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        };
        url.filter(|url| url.scheme() == "https" || loopback(url))
            .map(|url| Self(url.origin().ascii_serialization()))
            .ok_or_else(|| {
                format!(
                    "--allow-origin {entry}: not an https origin, such as https://rho.example, \
                     or http on localhost"
                )
            })
    }

    /// The origin a request's `Origin` header names, if it is http or https.
    fn parse_origin(origin: &str) -> Option<Self> {
        url::Url::parse(origin)
            .ok()
            .filter(is_origin)
            .map(|url| Self(url.origin().ascii_serialization()))
    }
}

/// Whether `url` is an origin alone: http or https, a host, and no user,
/// path, query or fragment.
fn is_origin(url: &url::Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
}

/// Lets a WebSocket through if it offers the token and comes from a page
/// of this server's, or of an allowed origin. Any other request is for the
/// page's files, or for the fixed page a sign-in comes back to
/// (`oauth_return.rs`), but one to `wire::PULSE`: a page asks there whether
/// its token is still the server's, as a browser doesn't say why a
/// WebSocket failed.
///
/// # Panics
///
/// Never: an offer that matched the token is a header value already.
pub(crate) async fn check(State(gate): State<Arc<Gate>>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    let refused = (
        StatusCode::UNAUTHORIZED,
        "rho-ui serve: open the URL it printed when it started, with its token",
    );
    if !is_websocket(headers) {
        let asks = request.uri().path() == wire::PULSE;
        if asks && !bearer(headers).is_some_and(|offered| gate.token.matches(&offered)) {
            return refused.into_response();
        }
        return next.run(request).await;
    }
    let Some(offered) = offered_protocols(headers).find(|offered| gate.token.matches(offered))
    else {
        return refused.into_response();
    };
    if !gate.admits(headers) {
        return (
            StatusCode::FORBIDDEN,
            "rho-ui serve: a WebSocket from another site",
        )
            .into_response();
    }
    let accepted = HeaderValue::from_str(offered).expect("the token's protocol is a header value");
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

/// The token a plain request offers, as its subprotocol.
fn bearer(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    Some(wire::token_protocol(value.strip_prefix("Bearer ")?))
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

    use super::{same_origin, AllowedOrigin, Gate};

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

    /// `--allow-origin` takes an https origin, or http on loopback, and lets
    /// through only a page of exactly that origin, whatever `Host` a proxy
    /// passes on.
    #[test]
    fn an_allowed_origin_is_https_and_matches_exactly() {
        let entries = [
            ("https://rho.example", Some("https://rho.example")),
            ("HTTPS://Rho.Example:443/", Some("https://rho.example")),
            ("https://rho.example:8443", Some("https://rho.example:8443")),
            ("http://localhost:8080", Some("http://localhost:8080")),
            ("http://127.0.0.1:8080", Some("http://127.0.0.1:8080")),
            ("http://[::1]:8080", Some("http://[::1]:8080")),
            ("http://rho.example", None),
            ("http://10.0.0.1:8080", None),
            ("https://rho.example/app", None),
            ("https://rho.example/?q", None),
            ("https://me@rho.example", None),
            ("ws://localhost", None),
            ("rho.example", None),
            ("", None),
        ];
        for (entry, kept) in entries {
            let parsed = AllowedOrigin::parse(entry).ok();
            assert_eq!(
                parsed.map(|origin| origin.0),
                kept.map(str::to_owned),
                "{entry:?}"
            );
        }

        let gate = Gate {
            origins: vec![AllowedOrigin::parse("https://rho.example").expect("an origin")],
            ..Gate::default()
        };
        let cases = [
            (Some("https://rho.example"), true),
            (Some("https://rho.example:443"), true),
            (Some("https://RHO.example"), true),
            (Some("http://rho.example"), false),
            (Some("https://rho.example:8443"), false),
            (Some("https://sub.rho.example"), false),
            (Some("https://rho.example.evil.example"), false),
            (Some("null"), false),
            (None, false),
        ];
        for (origin, admitted) in cases {
            let mut headers = HeaderMap::new();
            // The proxy's own name, as one that rewrites `Host` passes on.
            headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:8765"));
            if let Some(origin) = origin {
                headers.insert(header::ORIGIN, HeaderValue::from_static(origin));
            }
            assert_eq!(gate.admits(&headers), admitted, "{origin:?}");
            assert!(!Gate::default().admits(&headers), "{origin:?} unlisted");
        }
    }
}
