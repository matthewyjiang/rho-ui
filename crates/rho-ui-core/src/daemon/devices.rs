//! The devices paired with a machine's WebSocket bridge (`rho/device/*`):
//! listed, paired by a one-time code that the new device redeems on the
//! bridge ([`crate::redeem`]), and revoked. Each device holds a token of
//! its own, and every token controls the daemon fully, so any device may
//! revoke any other, its own included.

use rho_protocol::{
    methods, ClientError, DaemonFeature, Device, DeviceListParams, DevicePairParams,
    DevicePairResponse, DeviceRevokeParams, ErrorCode,
};

use serde::{Deserialize, Serialize};

use super::{Daemon, DaemonError, DaemonInfo};

/// Why the daemon listed, paired or revoked no device.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DeviceError {
    /// The daemon is from before paired devices (`MethodNotFound`): it
    /// serves none until its rho is updated.
    #[error("its Rho is too old to manage paired devices")]
    Unserved,
    /// The daemon can't tell where a new device would reach its bridge, or
    /// which credential store the bridge reads its tokens from
    /// (`BridgeNotSetUp`): no bridge was set up with `rho daemon bridge
    /// setup`, or one was set up by hand. Nothing was done. Holds the
    /// daemon's message, which says what to run.
    #[error("{0}")]
    NoBridge(String),
    /// Any other failure, such as the connection is gone.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
}

impl From<ClientError> for DeviceError {
    fn from(error: ClientError) -> Self {
        match &error {
            ClientError::Rpc { error: refusal, .. } => match refusal.error_code() {
                Some(ErrorCode::MethodNotFound) => Self::Unserved,
                Some(ErrorCode::BridgeNotSetUp) => Self::NoBridge(refusal.message.clone()),
                _ => Self::Daemon(error.into()),
            },
            _ => Self::Daemon(error.into()),
        }
    }
}

/// A device paired with the machine's bridge, as [`Daemon::devices`] lists
/// it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairedDevice {
    /// The device: its name, which [`Daemon::revoke_device`] takes, and
    /// what the daemon knows of it.
    pub device: Device,
    /// Whether this connection came through the bridge on this device's
    /// token: "this device". No device is, over ssh or on the daemon's own
    /// machine.
    pub this_device: bool,
}

/// Whether a key this app has no more use for still opens the machine it
/// is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyThere {
    /// It was ended there, or there was none.
    Gone,
    /// It does, until someone revokes it there.
    Stays,
}

impl DaemonInfo {
    /// Whether [`Daemon::revoke_device`] deletes the token from the store
    /// the bridge reads (`devices_in_bridge_store`), so a revoked device no
    /// longer gets in. An earlier daemon deletes it from its own store,
    /// which may be another, as where the bridge's service sets
    /// `RHO_CREDENTIAL_STORE`: the bridge may still take the token.
    pub fn revokes_on_the_bridge(&self) -> bool {
        self.features.contains(&DaemonFeature::DevicesInBridgeStore)
    }
}

impl Daemon {
    /// Every device paired with the machine's bridge, by name, with this
    /// device marked.
    ///
    /// # Errors
    ///
    /// [`DeviceError::Unserved`] from a daemon from before paired devices,
    /// [`DeviceError::NoBridge`] where no bridge is set up, else as
    /// [`DeviceError::Daemon`] says.
    pub async fn devices(&self) -> Result<Vec<PairedDevice>, DeviceError> {
        let listed = self
            .client
            .request::<methods::DeviceList>(&DeviceListParams::default())
            .await?;
        let this_device = listed.this_device;
        Ok(listed
            .devices
            .into_iter()
            .map(|device| PairedDevice {
                this_device: this_device.as_deref() == Some(device.name.as_str()),
                device,
            })
            .collect())
    }

    /// Mints a one-time pairing for a new device, which names itself when
    /// it redeems the code. Nothing is paired until it does. Show its
    /// `pairing`, a version-2 pairing string, as text and as a QR code to
    /// the person pairing the device, and no one else: it is a secret until
    /// redeemed, which the new device does with [`crate::BridgePaste::read`]
    /// and [`crate::redeem`], once, before its `expires_at`. Its `Debug`
    /// leaves the pairing string out.
    ///
    /// # Errors
    ///
    /// [`DeviceError::Unserved`] from a daemon from before paired devices,
    /// [`DeviceError::NoBridge`] where no bridge is set up, else as
    /// [`DeviceError::Daemon`] says.
    pub async fn pair_device(&self) -> Result<DevicePairResponse, DeviceError> {
        Ok(self
            .client
            .request::<methods::DevicePair>(&DevicePairParams::unnamed())
            .await?)
    }

    /// Unpairs the device `name`, as [`Self::devices`] names it, deleting
    /// its token. Its open connections close after the answer, this
    /// device's own included. Returns whether a device of that name was
    /// paired: `false` is no error, so a revoke may be sent again. Trust
    /// it only where [`DaemonInfo::revokes_on_the_bridge`].
    ///
    /// # Errors
    ///
    /// [`DeviceError::Unserved`] from a daemon from before paired devices,
    /// [`DeviceError::NoBridge`] where no bridge is set up, else as
    /// [`DeviceError::Daemon`] says.
    pub async fn revoke_device(&self, name: &str) -> Result<bool, DeviceError> {
        let revoked = self
            .client
            .request::<methods::DeviceRevoke>(&DeviceRevokeParams::new(name))
            .await?;
        Ok(revoked.revoked)
    }
}
