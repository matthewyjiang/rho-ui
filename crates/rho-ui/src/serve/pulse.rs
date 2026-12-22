//! `wire::PULSE`: answers a page that asks whether its server still
//! listens, or why it refused a WebSocket.

use axum::{
    extract::ws::{rejection::WebSocketUpgradeRejection, Message, WebSocketUpgrade},
    http::StatusCode,
    response::{IntoResponse as _, Response},
};

/// Echoes on a WebSocket. A plain request only asks whether the page is let
/// in, and it got past `auth::check`.
pub(crate) async fn open(upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>) -> Response {
    let Ok(upgrade) = upgrade else {
        return StatusCode::NO_CONTENT.into_response();
    };
    upgrade.on_upgrade(async |mut socket| {
        while let Some(Ok(message)) = socket.recv().await {
            if let Message::Text(_) = message {
                if socket.send(message).await.is_err() {
                    return;
                }
            }
        }
    })
}
