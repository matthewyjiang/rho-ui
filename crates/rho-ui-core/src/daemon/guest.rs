//! Owner operations on the connected daemon, never a linked machine.

use rho_protocol::{
    methods, DaemonFeature, GuestCreateParams, GuestRevokeParams, GuestStatusParams,
};
pub use rho_protocol::{GuestAccess, GuestCreateResponse, GuestGrant, GuestStatusResponse};

use super::{Daemon, DaemonError, SessionId};

impl Daemon {
    fn require_guest_host(&self) -> Result<(), DaemonError> {
        if self.info.features.contains(&DaemonFeature::GuestHost) {
            Ok(())
        } else {
            Err(DaemonError::Refused(
                "Update Rho on this machine and reconnect to share sessions.".into(),
            ))
        }
    }

    /// Read pack readiness and the current grant, without the link secret.
    ///
    /// # Errors
    /// Fails on an older daemon, refusal or disconnect.
    pub async fn guest_status(&self) -> Result<GuestStatusResponse, DaemonError> {
        self.require_guest_host()?;
        Ok(self
            .client
            .request::<methods::GuestStatus>(&GuestStatusParams::default())
            .await?)
    }

    /// Create a link once. Do not retry an uncertain outcome; check status instead.
    ///
    /// # Errors
    /// Fails if unsupported, already sharing, unavailable or disconnected.
    pub async fn guest_create(
        &self,
        session: &SessionId,
        origin: String,
        access: GuestAccess,
    ) -> Result<GuestCreateResponse, DaemonError> {
        self.require_guest_host()?;
        let params = GuestCreateParams {
            session: session.to_wire(),
            origin,
            access,
        };
        Ok(self.client.request::<methods::GuestCreate>(&params).await?)
    }

    /// End only this grant. A different one may already be active.
    ///
    /// # Errors
    /// Fails on an older daemon, refusal or disconnect.
    pub async fn guest_revoke(&self, id: String) -> Result<(), DaemonError> {
        self.require_guest_host()?;
        self.client
            .request::<methods::GuestRevoke>(&GuestRevokeParams { id })
            .await?;
        Ok(())
    }
}
