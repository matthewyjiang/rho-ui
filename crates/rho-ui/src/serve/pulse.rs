//! `wire::PULSE`: answers a page that asks whether its server still
//! listens.

use axum::{
    extract::ws::{Message, Utf8Bytes, WebSocketUpgrade},
    response::Response,
};
use rho_ui_core::server::wire;

pub(crate) async fn open(upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(async |mut socket| {
        while let Some(Ok(message)) = socket.recv().await {
            if let Message::Text(asked) = message {
                if socket.send(Message::Text(answer(asked))).await.is_err() {
                    return;
                }
            }
        }
    })
}

/// The answer to `asked`: the same, unless it is empty, which a relay may
/// close the WebSocket after (`wire::PULSE_ASK`).
fn answer(asked: Utf8Bytes) -> Utf8Bytes {
    if asked.as_str().is_empty() {
        wire::PULSE_ASK.into()
    } else {
        asked
    }
}

#[cfg(test)]
mod tests {
    use super::answer;

    /// A page from before `PULSE_ASK` asks with an empty message, whose
    /// answer must still carry a byte for a relay to pass it on.
    #[test]
    fn every_ask_is_answered_with_something() {
        for (asked, answered) in [("", "?"), ("?", "?"), ("ask", "ask")] {
            assert_eq!(answer(asked.into()).as_str(), answered, "{asked:?}");
        }
    }
}
