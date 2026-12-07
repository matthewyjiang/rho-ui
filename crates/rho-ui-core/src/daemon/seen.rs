//! Seen: whether a person has seen a session since its last turn ended,
//! which the daemon keeps (rho 3.14), so every client of one daemon says
//! the same sessions are Done. Each session's state comes with the jobs
//! ([`crate::Jobs::seen`]), and [`Daemon::see_session`] says a person saw
//! one.

use rho_protocol::{methods, SessionSeenParams};

use super::{Daemon, DaemonError, SessionId};

impl Daemon {
    /// Says a person saw session `id`: it is on screen in a window they
    /// look at. The daemon records it only while the session is Done, and
    /// its followers hear of the change with the session's job.
    ///
    /// # Errors
    ///
    /// Fails if the daemon is from before rho 3.14, doesn't know the
    /// session, or the connection is gone.
    pub async fn see_session(&self, id: &SessionId) -> Result<(), DaemonError> {
        let params = SessionSeenParams::new(id.to_wire());
        self.client
            .request::<methods::SessionSeenMethod>(&params)
            .await?;
        Ok(())
    }
}
