//! The devices paired with a machine's bridge, as rho-ui-core reads them
//! (`Daemon::devices`, `pair_device`, `revoke_device`): each holds a token
//! of its own, any may revoke any other, its own included, and a connected
//! one pairs another by a one-time code, which the new device redeems on
//! the bridge ([`crate::pair`]).

use std::{
    fmt,
    time::{SystemTime, UNIX_EPOCH},
};

use rho_ui_core::{DeviceError, DevicePairResponse, PAIRING_CODE_TTL_SECS};

use crate::{client::Client, event::ClientError, push::PushEnvironment};

/// A device paired with a machine's bridge.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PairedDevice {
    /// Its token's name, which [`Client::revoke_device`] takes.
    pub name: String,
    /// What it said it runs when it redeemed its code, such as `ios`; none
    /// for a token made otherwise.
    pub platform: Option<String>,
    /// Unix seconds when its token got its current secret: when it paired,
    /// or its token was last rotated. None for a token an earlier rho made.
    pub paired_at: Option<i64>,
    /// Unix seconds when it last reached the bridge, refreshed about once a
    /// minute while it stays connected. None until it first does.
    pub last_seen: Option<i64>,
    /// Whether it is connected through the bridge now.
    pub connected: bool,
    /// Whether it is the device the app runs on: the one whose token this
    /// connection came through.
    pub this_device: bool,
    /// The push environment it registered in, when it is registered; one a
    /// newer rho names that this core doesn't know reads as none.
    pub push: Option<PushEnvironment>,
}

impl PairedDevice {
    fn of(paired: rho_ui_core::PairedDevice) -> Self {
        let device = paired.device;
        Self {
            name: device.name,
            platform: device.platform,
            paired_at: device.paired_at.map(unix_seconds),
            last_seen: device.last_seen.map(unix_seconds),
            connected: device.connected,
            this_device: paired.this_device,
            push: match device.push {
                Some(rho_ui_core::PushEnvironment::Sandbox) => Some(PushEnvironment::Sandbox),
                Some(rho_ui_core::PushEnvironment::Production) => Some(PushEnvironment::Production),
                // rho-protocol's enum is non-exhaustive: a newer one reads as none.
                _ => None,
            },
        }
    }
}

/// A one-time pairing for a new device: a version-2 pairing string, which
/// [`crate::pair`] reads on that device, good once until `expires_at`.
/// Show it, as text and as a QR code, only to the person pairing the
/// device: it is a secret until redeemed. `Debug` leaves the string out,
/// and Swift describes one by it; only reflection, as `dump`, shows it.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
#[uniffi::export(Debug)]
pub struct PairingCode {
    /// `rho_pair_2_…`: the bridge's address, the code and the machine's
    /// name.
    pub pairing: String,
    /// Unix seconds after which the code is no longer good, on this
    /// device's clock, counted from when the daemon was asked as rho-ui's
    /// desktop does: the daemon's own `expires_at` is on its clock, which
    /// may be off.
    pub expires_at: i64,
}

impl fmt::Debug for PairingCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairingCode")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// A machine's paired devices ([`Client::devices`]), and whether revoking
/// one there shuts it out.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PairedDevices {
    /// Each device, by name.
    pub devices: Vec<PairedDevice>,
    /// Whether a revoke deletes the device's token from the credential
    /// store the bridge reads, so the bridge refuses it from then on. Not
    /// on a rho before 3.14, which pairs, lists and revokes in its own
    /// store: where the bridge's service reads another, as with
    /// `RHO_CREDENTIAL_STORE`, a revoked device may still get in, and the
    /// list may not be the bridge's.
    pub revokes_on_the_bridge: bool,
}

impl PairingCode {
    fn minted(response: DevicePairResponse, asked: SystemTime) -> Self {
        let expires = asked + std::time::Duration::from_secs(PAIRING_CODE_TTL_SECS);
        let expires_at = expires
            .duration_since(UNIX_EPOCH)
            .map_or(i64::MAX, |since| {
                i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
            });
        Self {
            expires_at,
            pairing: response.pairing,
        }
    }
}

/// A Unix time as the app reads it, as `SessionRow.updated` is.
fn unix_seconds(time: u64) -> i64 {
    i64::try_from(time).unwrap_or(i64::MAX)
}

impl From<DeviceError> for ClientError {
    fn from(error: DeviceError) -> Self {
        match error {
            DeviceError::Daemon(error) => error.into(),
            // A rho before paired devices, in rho-ui-core's words.
            DeviceError::Unserved => Self::Daemon {
                message: error.to_string(),
            },
            // The daemon's message, which says what to run.
            DeviceError::NoBridge(message) => Self::Daemon { message },
        }
    }
}

#[uniffi::export]
impl Client {
    /// The devices paired with `machine`'s bridge, by name, with the one
    /// the app runs on marked, and whether a revoke there shuts a device
    /// out.
    ///
    /// # Errors
    ///
    /// If the machine isn't connected, or the daemon refuses: one from
    /// before paired devices, or with no bridge set up, says so.
    // rho-ui-core: the fake daemon can't act as a rho 3.12 or 3.13, which
    // serves devices from its own store, so no test reads
    // `revokes_on_the_bridge` false.
    pub async fn devices(&self, machine: &str) -> Result<PairedDevices, ClientError> {
        let daemon = self.daemon(machine)?;
        let devices = daemon.devices().await?;
        Ok(PairedDevices {
            devices: devices.into_iter().map(PairedDevice::of).collect(),
            revokes_on_the_bridge: daemon.info().revokes_on_the_bridge(),
        })
    }

    /// Mints a one-time pairing for a new device on `machine`, which names
    /// itself when it redeems the code. Nothing is paired until it does.
    ///
    /// # Errors
    ///
    /// As [`Self::devices`].
    pub async fn pair_device(&self, machine: &str) -> Result<PairingCode, ClientError> {
        let daemon = self.daemon(machine)?;
        let asked = SystemTime::now();
        Ok(PairingCode::minted(daemon.pair_device().await?, asked))
    }

    /// Unpairs device `name` of `machine`, as [`Self::devices`] names it,
    /// deleting its token: on a machine whose
    /// [`PairedDevices::revokes_on_the_bridge`], the bridge refuses it and
    /// closes its connections within seconds, the app's own when it is
    /// this device. One not paired is no error, so a revoke may be sent
    /// again.
    ///
    /// # Errors
    ///
    /// As [`Self::devices`].
    pub async fn revoke_device(&self, machine: &str, name: &str) -> Result<(), ClientError> {
        let (daemon, _write) = self.daemon_for_write(machine)?;
        daemon.revoke_device(name).await?;
        Ok(())
    }
}
