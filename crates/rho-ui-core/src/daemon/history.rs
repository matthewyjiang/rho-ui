//! A session's older history (`rho/session/history`), for one that opened
//! with only its newest saved entries: the entries before them, a page at
//! a time, newest first.

use rho_protocol::methods::{self, SessionHistoryParams};
use rho_protocol::{ClientError, ErrorCode};

use super::{Daemon, DaemonError, SessionId};
use crate::session::{Earlier, HistoryPage};

/// How many bytes of events a page of older history holds. The same as
/// an attach's window ([`super::REPLAY_WINDOW_BYTES`]), which the rig
/// measured to arrive in about 5 s on plane wifi.
const HISTORY_PAGE_BYTES: u64 = super::REPLAY_WINDOW_BYTES;

/// Why a page of older history got no answer.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HistoryError {
    /// The session's conversation no longer holds the entry the page was
    /// to end at (`ConversationMoved`), as after a rewind: attach again.
    #[error("the conversation moved on since it was read")]
    Moved,
    /// Any other failure: an unknown session, or the connection is gone.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
}

/// Reads the refusals that mean something here from the error code, before
/// [`DaemonError`] folds every refusal into one.
fn refusal(error: ClientError) -> HistoryError {
    match error.error_code() {
        Some(ErrorCode::ConversationMoved) => HistoryError::Moved,
        _ => HistoryError::Daemon(error.into()),
    }
}

impl Daemon {
    /// The newest of `session`'s saved entries through `through` whose
    /// events fit in a page, and at least one: the page just before
    /// what the session shows ([`crate::Session::earlier`]), for
    /// [`crate::Session::prepend_history`].
    ///
    /// # Errors
    ///
    /// [`HistoryError::Moved`] once the conversation no longer holds
    /// `through`, and [`HistoryError::Daemon`] for an unknown session or
    /// if the connection is gone. Only a daemon that pages history leaves
    /// a session an [`Earlier`] to ask for.
    pub async fn history(
        &self,
        session: &SessionId,
        through: &Earlier,
    ) -> Result<HistoryPage, HistoryError> {
        let mut params =
            SessionHistoryParams::new(session.to_wire(), through.0.clone(), HISTORY_PAGE_BYTES);
        if let Some(deferral) = self.deferral() {
            params = params.with_defer_tool_output(deferral);
        }
        let page = self
            .client
            .request::<methods::SessionHistory>(&params)
            .await
            .map_err(refusal)?;
        Ok(HistoryPage::from_wire(through.clone(), page))
    }
}
