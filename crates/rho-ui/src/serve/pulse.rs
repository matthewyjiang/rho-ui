//! `wire::PULSE`: answers a page that asks whether its server still
//! listens.

use axum::{
    extract::ws::{Message, WebSocketUpgrade},
    response::Response,
};

pub(crate) async fn open(upgrade: WebSocketUpgrade) -> Response {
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
