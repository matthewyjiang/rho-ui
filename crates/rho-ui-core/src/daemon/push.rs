//! Push notifications to the device the connection is signed in as
//! (`rho/device/push/*`): a phone that reaches its machine through the
//! bridge, on a paired device's own token, registers its push service token
//! and the X25519 public key the notifications' content is sealed to, and
//! unregisters to stop them. Offer push only where
//! [`DaemonInfo::sends_push`].

use rho_protocol::{
    methods, ClientError, DaemonFeature, DevicePushRegisterParams, DevicePushRegisterResponse,
    DevicePushUnregisterParams, ErrorCode,
};

use super::{Daemon, DaemonError, DaemonInfo};

/// Why the daemon registered or unregistered no device for push.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PushError {
    /// The daemon is from before push (`MethodNotFound`): it sends none
    /// until its rho is updated.
    #[error("this machine's rho is too old to send push notifications")]
    Unserved,
    /// The connection is no paired device's own (`NotABridgeDevice`): it
    /// didn't come through the bridge on a device's token, as over ssh or
    /// on the daemon's machine, or the device was revoked. Nothing was done.
    #[error(
        "only a device connected through the bridge with its own token gets push notifications"
    )]
    NotABridgeDevice,
    /// The daemon can't tell which credential store the bridge reads its
    /// tokens from, which registrations are kept in (`BridgeNotSetUp`).
    /// Holds the daemon's message, which says what to run.
    #[error("{0}")]
    NoBridge(String),
    /// The registration's token, push environment or key isn't one
    /// (`InvalidParams`), as [`DevicePushRegisterParams`] says each must
    /// be. Holds the daemon's message, which names which.
    #[error("{0}")]
    Invalid(String),
    /// Any other failure, such as the connection is gone.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
}

impl From<ClientError> for PushError {
    fn from(error: ClientError) -> Self {
        match &error {
            ClientError::Rpc { error: refusal, .. } => match refusal.error_code() {
                Some(ErrorCode::MethodNotFound) => Self::Unserved,
                Some(ErrorCode::NotABridgeDevice) => Self::NotABridgeDevice,
                Some(ErrorCode::BridgeNotSetUp) => Self::NoBridge(refusal.message.clone()),
                Some(ErrorCode::InvalidParams) => Self::Invalid(refusal.message.clone()),
                _ => Self::Daemon(error.into()),
            },
            _ => Self::Daemon(error.into()),
        }
    }
}

impl DaemonInfo {
    /// Whether push is set up on the daemon's machine (`push`), so it
    /// sends notifications to the devices registered with
    /// [`Daemon::register_push`]. It is read from the hello: a connection
    /// open as push is set up or removed doesn't learn of it until it
    /// connects again.
    pub fn sends_push(&self) -> bool {
        self.features.contains(&DaemonFeature::Push)
    }
}

impl Daemon {
    /// Registers the device the connection is signed in as for push
    /// notifications: to `registration`'s push service token, in its
    /// environment, sealed to its key. Registering again replaces the
    /// device's registration. A push token reaches one device, so another
    /// device that held the same token loses it: the answer's
    /// `moved_from`.
    ///
    /// # Errors
    ///
    /// [`PushError::Unserved`] from a daemon from before push,
    /// [`PushError::NotABridgeDevice`] on a connection that isn't a paired
    /// device's own, [`PushError::NoBridge`] where no bridge is set up,
    /// [`PushError::Invalid`] for a token, environment or key the daemon
    /// refuses, else as [`PushError::Daemon`] says.
    pub async fn register_push(
        &self,
        registration: &DevicePushRegisterParams,
    ) -> Result<DevicePushRegisterResponse, PushError> {
        Ok(self
            .client
            .request::<methods::DevicePushRegister>(registration)
            .await?)
    }

    /// Stops push notifications to the device the connection is signed in
    /// as. Returns whether it was registered: `false` is no error, so an
    /// unregister may be sent again.
    ///
    /// # Errors
    ///
    /// As [`Self::register_push`], bar [`PushError::Invalid`].
    pub async fn unregister_push(&self) -> Result<bool, PushError> {
        let unregistered = self
            .client
            .request::<methods::DevicePushUnregister>(&DevicePushUnregisterParams::default())
            .await?;
        Ok(unregistered.unregistered)
    }
}
