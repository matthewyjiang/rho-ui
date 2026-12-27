//! `wire::PANEL`: asks one of the user's panels for a page, as the app here
//! would.

use std::path::PathBuf;

use axum::{
    extract::ws::{Message, WebSocketUpgrade},
    response::Response,
};
use rho_ui_core::{panel::PanelCall, server::wire::PanelAsk};

use super::update::Count;
use crate::panels::program;

/// Answers the page from the panels in `panels`. Closing the WebSocket first
/// ends the program, but an act goes on, as one of `acts`, which a restart
/// waits for.
pub(super) fn open(panels: Option<PathBuf>, upgrade: WebSocketUpgrade, acts: Count) -> Response {
    upgrade.on_upgrade(async move |mut socket| {
        let Some(Ok(Message::Text(asked))) = socket.recv().await else {
            return;
        };
        let (Some(panels), Ok(asked)) = (panels, serde_json::from_str(&asked)) else {
            return;
        };
        let PanelAsk { panel, call } = asked;
        let acting = matches!(call, PanelCall::Act { .. }).then(|| acts.one());
        let goes_on = acting.is_some();
        let mut run = tokio::spawn(async move {
            let answer = program::run(panels, panel, call).await;
            drop(acting);
            answer
        });
        tokio::select! {
            Ok(answer) = &mut run => {
                let json = serde_json::to_string(&answer).expect("plain JSON");
                let _ = socket.send(Message::Text(json.into())).await;
            }
            // The page sends nothing more: whatever comes, it went.
            _ = socket.recv() => if !goes_on {
                run.abort();
            },
        }
    })
}
