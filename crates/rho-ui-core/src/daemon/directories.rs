//! The directories a session's tools reach besides its workspace: adding one
//! and taking one out again.

use std::path::Path;

use rho_protocol::{methods, SessionChange, SessionConfigureParams};

use super::{Daemon, DaemonError, SessionId};

impl Daemon {
    /// Lets session `id`'s tools reach the directory `path`, an absolute
    /// path on the daemon's machine, from its next turn on. The daemon
    /// saves it with the session, saving even a session no prompt has
    /// yet, and sends every attached client the session's options with
    /// it, which [`crate::Session::added_dirs`] then lists. While a turn
    /// runs, the daemon adds it, and answers, once the turn ends.
    ///
    /// # Errors
    ///
    /// Fails if `path` is not a directory there, the session reaches it
    /// already, or the connection is gone.
    pub async fn add_directory(&self, id: &SessionId, path: &Path) -> Result<(), DaemonError> {
        let path = path.to_path_buf();
        self.change_directories(id, SessionChange::AddDirectory { path })
            .await
    }

    /// Takes the added directory `path`, one of
    /// [`crate::Session::added_dirs`], out of session `id`, as
    /// [`Self::add_directory`] adds one. Nothing is deleted.
    ///
    /// # Errors
    ///
    /// Fails if the session has no such directory, or the connection
    /// is gone.
    pub async fn remove_directory(&self, id: &SessionId, path: &Path) -> Result<(), DaemonError> {
        let path = path.to_path_buf();
        self.change_directories(id, SessionChange::RemoveDirectory { path })
            .await
    }

    async fn change_directories(
        &self,
        id: &SessionId,
        change: SessionChange,
    ) -> Result<(), DaemonError> {
        let params = SessionConfigureParams {
            session: id.to_wire(),
            change,
        };
        self.client
            .request::<methods::SessionConfigure>(&params)
            .await?;
        Ok(())
    }
}
