//! A session's commands read again from their files
//! (`rho/session/commands/refresh`, rho 3.19), so a prompt template, skill,
//! workflow or agent definition written while the session is loaded is
//! offered and runs. The daemon tells every attached client of a changed
//! list too, with the session's options, which may come after the answer.

use rho_protocol::{methods, ErrorCode, SessionCommandsRefreshParams};

use super::{Daemon, DaemonError, SessionId};
use crate::Commands;

impl Daemon {
    /// Reads loaded session `id`'s commands again from their files, without
    /// waiting for its turn, and gives the ones it lists now; `None` from a
    /// daemon before rho 3.19 (`MethodNotFound`), whose list changes only
    /// with the session's options.
    ///
    /// # Errors
    ///
    /// Fails if the session is not loaded, a file can't be read, or the
    /// connection is gone.
    pub async fn refresh_commands(&self, id: &SessionId) -> Result<Option<Commands>, DaemonError> {
        let params = SessionCommandsRefreshParams::new(id.to_wire());
        match self
            .client
            .request::<methods::SessionCommandsRefresh>(&params)
            .await
        {
            Ok(answer) => Ok(Some(Commands::from_wire(answer.commands))),
            Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}
