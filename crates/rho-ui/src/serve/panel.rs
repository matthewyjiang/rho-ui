//! `wire::PANEL` and `wire::PANELS`: asks one of the user's panels for a page,
//! and changes which there are, as the app here would.

use std::path::PathBuf;

use axum::{
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    response::Response,
};
use rho_ui_core::{panel::PanelCall, server::wire::PanelAsk};
use serde::Serialize;

use super::{socket, update::Count};
use crate::panels::{folder::Here, program, repo};

/// Answers the page from the panels in `panels`. Closing the WebSocket first
/// ends the program, but an act goes on, as one of `acts`, which a restart
/// waits for.
pub(super) fn open(panels: Option<PathBuf>, upgrade: WebSocketUpgrade, acts: Count) -> Response {
    upgrade.on_upgrade(async move |mut socket| {
        let Some(Ok(Message::Text(asked))) = socket.recv().await else {
            return;
        };
        let (Some(here), Ok(asked)) = (here(panels), serde_json::from_str(&asked)) else {
            return;
        };
        let PanelAsk { panel, call } = asked;
        let acting = matches!(call, PanelCall::Act { .. }).then(|| acts.one());
        let goes_on = acting.is_some();
        let mut run = tokio::spawn(async move {
            let answer = program::run(here, panel, call).await;
            drop(acting);
            answer
        });
        tokio::select! {
            Ok(answer) = &mut run => {
                say(&mut socket, &answer).await;
                socket::close(socket).await;
            }
            // The page sends nothing more: whatever comes, it went.
            _ = socket.recv() => if !goes_on {
                run.abort();
            },
        }
    })
}

/// Makes the change the page asks for to the panels in `panels`. It goes on
/// when the page closes, as one of `acts`.
pub(super) fn change(panels: Option<PathBuf>, upgrade: WebSocketUpgrade, acts: Count) -> Response {
    upgrade.on_upgrade(async move |mut socket| {
        let Some(Ok(Message::Text(asked))) = socket.recv().await else {
            return;
        };
        let (Some(here), Ok(asked)) = (here(panels), serde_json::from_str(&asked)) else {
            return;
        };
        let acting = acts.one();
        say(&mut socket, &repo::change(here, asked).await).await;
        // A restart needn't wait for the page to close it.
        drop(acting);
        socket::close(socket).await;
    })
}

/// The panels in `panels`, whose programs are found where the server's are:
/// it was started from a shell, or told a PATH.
fn here(panels: Option<PathBuf>) -> Option<Here> {
    panels.map(|panels| Here { panels, path: None })
}

async fn say(socket: &mut WebSocket, answer: &impl Serialize) {
    let json = serde_json::to_string(answer).expect("plain JSON");
    let _ = socket.send(Message::Text(json.into())).await;
}
