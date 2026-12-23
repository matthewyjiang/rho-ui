//! The page an MCP sign-in's browser comes back to, when it runs where the
//! page of rho-ui that asked can be reached (`mcp_return.rs`). The browser
//! brings no token, so anyone may open it, and it is the same for everyone:
//! the server neither reads the address, which holds the sign-in's code,
//! nor keeps, passes on or logs it. The page's script hands its address to
//! rho-ui's own page inside the browser, over a channel that only pages of
//! this server's hear, and offers it to copy if none took it.

use axum::{
    http::header,
    response::{IntoResponse, Response},
};

/// The page's script, a file of its own so that the page may forbid every
/// other.
pub(crate) const SCRIPT_PATH: &str = "/oauth/return.js";

/// It loads and runs nothing but its script, shows in no other site's
/// frame, is kept in no cache, and tells no one its address.
const HEADERS: [(header::HeaderName, &str); 5] = [
    (
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; base-uri 'none'; \
         form-action 'none'; frame-ancestors 'none'",
    ),
    (header::X_FRAME_OPTIONS, "DENY"),
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::REFERRER_POLICY, "no-referrer"),
    (header::CACHE_CONTROL, "no-store"),
];

pub(crate) async fn page() -> Response {
    let kind = [(header::CONTENT_TYPE, "text/html; charset=utf-8")];
    (HEADERS, kind, include_str!("oauth_return.html")).into_response()
}

pub(crate) async fn script() -> Response {
    let kind = [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")];
    (HEADERS, kind, include_str!("oauth_return.js")).into_response()
}
