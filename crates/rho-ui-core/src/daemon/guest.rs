//! Owner operations on the connected daemon, never a linked machine.

use rho_protocol::{
    methods, GuestCreateParams, GuestInstallParams, GuestRevokeParams, GuestStatusParams,
};
pub use rho_protocol::{GuestAccess, GuestCreateResponse, GuestGrant, GuestStatusResponse};

use super::{Daemon, DaemonError, SessionId};

impl Daemon {
    /// Read pack readiness and the current grant, without the link secret.
    ///
    /// # Errors
    /// Fails on refusal or disconnect.
    pub async fn guest_status(&self) -> Result<GuestStatusResponse, DaemonError> {
        Ok(self
            .client
            .request::<methods::GuestStatus>(&GuestStatusParams::default())
            .await?)
    }

    /// Has the daemon download the pack of rho-ui `version`, or of the newest
    /// release, unless one at least that new is there. One under way is
    /// joined, and goes on without this connection.
    ///
    /// # Errors
    /// Fails if the install does, saying why in the message's first line, or
    /// on refusal or disconnect.
    pub(crate) async fn install_guest_pack(
        &self,
        version: Option<String>,
    ) -> Result<(), DaemonError> {
        let mut params = GuestInstallParams::new();
        params.version = version;
        self.client
            .request::<methods::GuestInstall>(&params)
            .await?;
        Ok(())
    }

    /// Create a link once. Do not retry an uncertain outcome; check status instead.
    ///
    /// # Errors
    /// Fails if already sharing, unavailable or disconnected.
    pub async fn guest_create(
        &self,
        session: &SessionId,
        origin: String,
        access: GuestAccess,
    ) -> Result<GuestCreateResponse, DaemonError> {
        let params = GuestCreateParams::new(session.to_wire(), origin, access);
        Ok(self.client.request::<methods::GuestCreate>(&params).await?)
    }

    /// End only this grant. A different one may already be active.
    ///
    /// # Errors
    /// Fails on refusal or disconnect.
    pub async fn guest_revoke(&self, id: String) -> Result<(), DaemonError> {
        self.client
            .request::<methods::GuestRevoke>(&GuestRevokeParams::new(id))
            .await?;
        Ok(())
    }
}
