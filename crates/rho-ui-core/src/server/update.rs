//! The page's side of the server's own update ([`super::wire::UPDATE`]).

use futures::{channel::mpsc, StreamExt as _};

use super::{
    wire::{self, UpdateAsk, UpdateStatus},
    ws::{self, Frame},
    ServerTarget,
};
use crate::{
    exec::{on_io, spawn_io},
    DaemonError,
};

/// Follows the server's own update, and asks for it. Dropping it closes the
/// connection.
#[derive(Debug)]
pub struct ServerUpdate {
    asks: mpsc::UnboundedSender<UpdateAsk>,
    statuses: mpsc::UnboundedReceiver<UpdateStatus>,
}

impl ServerTarget {
    /// Opens a connection that follows the server's own update.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Offline`] if the server can't be reached,
    /// [`DaemonError::Unreachable`] if it refuses this page.
    pub async fn open_update(&self) -> Result<ServerUpdate, DaemonError> {
        let server = self.link();
        on_io(async move {
            let (send, receive) = ws::open(&server.url(wire::UPDATE, &[]), &server.target)
                .await
                .map_err(|error| server.target.refused(error))?;
            let (asks, asked) = mpsc::unbounded();
            let (told, statuses) = mpsc::unbounded();
            spawn_io(relay(send, receive, asked, told));
            Ok(ServerUpdate { asks, statuses })
        })
        .await?
    }
}

/// Hands on what the server tells and what the page asks, until either goes.
async fn relay(
    mut send: ws::Send,
    mut receive: ws::Receive,
    mut asked: mpsc::UnboundedReceiver<UpdateAsk>,
    told: mpsc::UnboundedSender<UpdateStatus>,
) {
    loop {
        tokio::select! {
            ask = asked.next() => {
                let Some(ask) = ask else {
                    send.close().await;
                    return;
                };
                let json = serde_json::to_string(&ask).expect("an UpdateAsk is plain JSON");
                if send.send_text(&json).await.is_err() {
                    return;
                }
            }
            frame = receive.recv() => {
                let Some(Frame::Text(json)) = frame else {
                    return;
                };
                let Ok(status) = serde_json::from_str(&json) else {
                    return;
                };
                if told.unbounded_send(status).is_err() {
                    return;
                }
            }
        }
    }
}

impl ServerUpdate {
    /// The next status the server sends; `None` once the connection closed,
    /// or the server said something else.
    pub async fn next(&mut self) -> Option<UpdateStatus> {
        self.statuses.next().await
    }

    /// Asks the server for `ask`; over a connection that closed, nothing.
    pub fn ask(&self, ask: UpdateAsk) {
        let _ = self.asks.unbounded_send(ask);
    }
}
