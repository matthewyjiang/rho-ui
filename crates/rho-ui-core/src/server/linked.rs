//! The machines `rho-ui serve` reaches over their WebSocket bridges for a
//! page ([`wire::LINKED`]). The server keeps their keys and their addresses;
//! the page names a machine by its ID, and reads and writes the bytes of the
//! connection the server opened. Like a bridge, it runs no scripts there.

use std::pin::pin;

use futures::future::{select, Either};
use rho_protocol::{Client, ClientHello, HelloResponse, Notifications};

use super::{
    wire::{self, LinkedAnswer, LinkedAsk, LinkedDone, LinkedProblem},
    ws::{self, Frame},
    ServerLink, ServerTarget, WsStream,
};
use crate::{
    daemon::{handshake, Machine, Reach, Wire, MACHINE_DEADLINE},
    exec::on_io,
    heartbeat::Monitored,
    BridgeAddress, DaemonError, LocalNetwork, MachineId,
};

/// Why a [`LinkedAsk`] wasn't done.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LinkedError {
    /// The server said why.
    #[error(transparent)]
    Problem(#[from] LinkedProblem),
    /// The server couldn't be asked.
    #[error(transparent)]
    Server(#[from] DaemonError),
}

impl From<LinkedError> for DaemonError {
    fn from(error: LinkedError) -> Self {
        match error {
            LinkedError::Server(error) => error,
            LinkedError::Problem(LinkedProblem::Refused(refusal)) => Self::Bridge(refusal),
            LinkedError::Problem(problem @ LinkedProblem::Offline) => {
                Self::Offline(problem.to_string())
            }
            LinkedError::Problem(problem) => Self::Unreachable(problem.to_string()),
        }
    }
}

impl ServerTarget {
    /// The machine `id` on the server's list, reached over its bridge, as
    /// `reached`. The server goes by its own list.
    #[must_use]
    pub fn linked(
        &self,
        id: MachineId,
        reached: (BridgeAddress, Vec<LocalNetwork>),
    ) -> LinkedTarget {
        LinkedTarget {
            server: self.clone(),
            id,
            reached,
        }
    }

    /// Has the server do `ask`, and returns what came of it. It waits as long
    /// as the server answers its heartbeat, as that may wait on its keychain
    /// and on the other machine.
    ///
    /// # Errors
    ///
    /// As [`LinkedError`] says.
    pub async fn ask_linked(&self, ask: LinkedAsk) -> Result<LinkedDone, LinkedError> {
        let server = self.clone();
        on_io(async move {
            let link = server.link().watched();
            let (done, _) = Box::pin(open(&link, &ask)).await?;
            Ok(done)
        })
        .await?
    }
}

fn gone() -> DaemonError {
    DaemonError::Offline("the connection to rho-ui serve closed".to_owned())
}

/// Opens a WebSocket to [`wire::LINKED`] over `link`, and has the server do
/// `ask` there.
async fn open(
    link: &ServerLink,
    ask: &LinkedAsk,
) -> Result<(LinkedDone, (ws::Send, ws::Receive)), LinkedError> {
    let asked = async {
        let url = link.url(wire::LINKED, &[]);
        let (mut send, mut receive) = ws::open(&url, &link.target)
            .await
            .map_err(|error| link.target.refused(error))?;
        let json = serde_json::to_string(ask).expect("a LinkedAsk is plain JSON");
        send.send_text(&json).await.map_err(|_| gone())?;
        let Some(Frame::Text(json)) = receive.recv().await else {
            return Err(gone().into());
        };
        let answer: LinkedAnswer = serde_json::from_str(&json).map_err(|error| {
            DaemonError::Unreachable(format!("rho-ui serve said something else: {error}"))
        })?;
        Ok((answer?, (send, receive)))
    };
    match select(pin!(asked), pin!(link.lost())).await {
        Either::Left((answer, _)) => answer,
        Either::Right(_) => Err(gone().into()),
    }
}

/// A machine a `rho-ui serve` reaches over its bridge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedTarget {
    server: ServerTarget,
    id: MachineId,
    /// Where the page last heard it is, with the networks trusted on the
    /// way: a machine that moves is another target, to connect to anew. The
    /// server is never told.
    reached: (BridgeAddress, Vec<LocalNetwork>),
}

impl LinkedTarget {
    /// The machine, in words for an error.
    pub(crate) fn where_(&self) -> String {
        format!("on {} through rho-ui serve", self.id)
    }

    /// Opens a connection to the machine's daemon, and the link whose
    /// heartbeat watches it. Runs on the I/O runtime.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Bridge`] for what a person fixes; else as the server's
    /// other connections fail.
    pub(crate) async fn open(&self) -> Result<(Monitored<WsStream>, ServerLink), DaemonError> {
        let link = self.server.link().watched();
        let ask = LinkedAsk::Open {
            id: self.id.clone(),
        };
        let (_, (send, receive)) = Box::pin(open(&link, &ask)).await?;
        let pulse = link.pulse.clone().expect("a watched link has a heartbeat");
        Ok((Monitored::new(WsStream::new(send, receive), pulse), link))
    }

    /// Connects to the machine's daemon and completes the handshake as
    /// `hello`. Runs on the I/O runtime.
    pub(crate) async fn connect(
        &self,
        hello: ClientHello,
    ) -> Result<(Client, Notifications, HelloResponse, Machine), DaemonError> {
        let (stream, link) = self.open().await?;
        let reached = async {
            let (client, notifications, hello) =
                handshake(stream, hello, &self.where_(), Reach::Bridge).await?;
            let wire = Wire::Server(link.clone());
            let machine = Machine::unscripted(&client, &hello, wire, MACHINE_DEADLINE).await?;
            Ok((client, notifications, hello, machine))
        };
        match reached.await {
            // Only the link to the server tells whether the network failed.
            Err(DaemonError::Unreachable(why) | DaemonError::Offline(why)) => {
                Err(if link.is_lost() || link.is_away().await {
                    DaemonError::Offline(why)
                } else {
                    DaemonError::Unreachable(why)
                })
            }
            reached => reached,
        }
    }
}
