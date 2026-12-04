//! Tool output the daemon leaves out of a remote session's events
//! (`ToolOutputDeferral`), and fetching it when it shows
//! (`rho/session/tool_output`).

use rho_protocol::methods::{self, SessionToolOutputParams};
use rho_protocol::{ClientError, ErrorCode, ToolOutputDeferral};

use super::{Daemon, DaemonError, SessionId};
use crate::session::{FetchedOutput, OutputRef};

/// The smallest tool output item a remote session's events leave out, as
/// its JSON. Each item left out costs a round trip when its step opens,
/// about 0.8 s on plane wifi, where 16 KiB takes 65 ms to send. On the
/// rig's p50, p90 and p99 sessions, items of 16 KiB and over are 8 to 10%
/// of the items rho can defer (3 of 38, 7 of 78, 45 of 462), and carry 52
/// to 85% of their bytes (128 KB of 248 KB, 1.5 of 1.77 MB, 5.5 of 7.2
/// MB). With the 64 KiB window first paint stays 4.8 to 5.8 s either way.
const DEFER_MIN_BYTES: u64 = 16 * 1024;

/// Why a deferred item wasn't fetched.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OutputError {
    /// The daemon no longer holds the item (`ToolOutputGone`), as after a
    /// rewind dropped its call: asking again can't help.
    #[error("the daemon no longer holds this output")]
    Gone,
    /// Any other failure, such as the connection going: asking again may.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
}

/// Reads the refusal that means something here from the error code, before
/// [`DaemonError`] folds every refusal into one.
fn refusal(error: ClientError) -> OutputError {
    match error.error_code() {
        Some(ErrorCode::ToolOutputGone) => OutputError::Gone,
        _ => OutputError::Daemon(error.into()),
    }
}

impl Daemon {
    /// What tool output the sessions this client follows leave out: big
    /// items, over a link that isn't this machine's own, where they cost
    /// seconds; none locally, where they cost nothing to send.
    pub(super) fn deferral(&self) -> Option<ToolOutputDeferral> {
        self.link
            .is_some()
            .then(|| ToolOutputDeferral::new(DEFER_MIN_BYTES))
    }

    /// Fetches deferred item `item` of `session`, alone, as rho asks of a
    /// slow link: each answer takes up to a message.
    ///
    /// # Errors
    ///
    /// [`OutputError::Gone`] once the daemon no longer holds the item, and
    /// [`OutputError::Daemon`] for any other failure.
    pub async fn tool_output(
        &self,
        session: &SessionId,
        item: &OutputRef,
    ) -> Result<FetchedOutput, OutputError> {
        let params = SessionToolOutputParams::new(session.to_wire(), vec![item.0.clone()]);
        let answer = self
            .client
            .request::<methods::SessionToolOutput>(&params)
            .await
            .map_err(refusal)?;
        // rho answers at least the first item asked, or refuses.
        let fetched = answer
            .items
            .into_iter()
            .find(|fetched| fetched.item == item.0)
            .ok_or_else(|| DaemonError::Refused("the daemon's answer left out the item".into()))?;
        Ok(FetchedOutput(fetched.content))
    }
}
