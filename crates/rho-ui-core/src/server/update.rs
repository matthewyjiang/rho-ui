//! The page's side of the server's own update ([`super::wire::UPDATE`]).

use futures::{channel::mpsc, StreamExt as _};

use super::{
    heartbeat,
    wire::{self, UpdateAsk, UpdateStatus},
    ws::{self, Frame, Unopened},
    ServerTarget,
};
use crate::exec::{on_io, spawn_io};

/// Follows the server's own update, and asks for it. Dropping it closes the
/// connection.
#[derive(Debug)]
pub struct ServerUpdate {
    asks: mpsc::UnboundedSender<UpdateAsk>,
    statuses: mpsc::UnboundedReceiver<UpdateStatus>,
}

/// Why [`ServerTarget::open_update`] has none to follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoUpdate {
    /// The server can't be reached: trying again may.
    Away,
    /// The server is of another version than this page, which works again
    /// once it is loaded anew.
    Updated {
        /// The state databases that version reads, if it says
        /// ([`wire::SCHEMA_HEADER`]).
        schema: Option<i32>,
    },
    /// The server refuses this page for good.
    Refused,
}

impl ServerTarget {
    /// Opens a connection that follows the server's own update.
    ///
    /// # Errors
    ///
    /// As [`NoUpdate`] says.
    pub async fn open_update(&self) -> Result<ServerUpdate, NoUpdate> {
        let server = self.link();
        let opened = on_io(async move {
            let (send, receive) = ws::open(&server.url(wire::UPDATE, &[]), &server.target)
                .await
                .map_err(|error| match error {
                    Unopened::Away(_) => NoUpdate::Away,
                    Unopened::Updated(schema) => NoUpdate::Updated { schema },
                    Unopened::Refused(_) | Unopened::Page(_) => NoUpdate::Refused,
                })?;
            let pulse = heartbeat::start(&server.target);
            let (asks, asked) = mpsc::unbounded();
            let (told, statuses) = mpsc::unbounded();
            spawn_io(async move {
                tokio::select! {
                    () = relay(send, receive, asked, told) => {}
                    // The network went dark, which closes nothing here.
                    () = pulse.lost() => {}
                }
            });
            Ok(ServerUpdate { asks, statuses })
        })
        .await;
        opened.unwrap_or(Err(NoUpdate::Away))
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

    /// Where [`Self::ask`] sends, for who can't hold this.
    pub fn asks(&self) -> mpsc::UnboundedSender<UpdateAsk> {
        self.asks.clone()
    }

    /// Asks the server for `ask`; over a connection that closed, nothing.
    pub fn ask(&self, ask: UpdateAsk) {
        let _ = self.asks.unbounded_send(ask);
    }
}
