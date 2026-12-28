//! Push notifications to the device the app runs on, as rho-ui-core
//! registers it (`Daemon::register_push`, `unregister_push`): on a machine
//! whose daemon sends push ([`Client::sends_push`]), the app registers its
//! push service token and the X25519 public key the notifications' content
//! is sealed to, and unregisters to stop them. The app decides when, and
//! keeps the token and the key; the core only makes the calls.

use rho_ui_core::{DevicePushRegisterParams, DevicePushRegisterResponse, PushError};

use crate::{client::Client, event::ClientError};

/// Which of the push service's environments a token is for: APNs' sandbox
/// for development builds, production for the builds testers and the App
/// Store get.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum PushEnvironment {
    /// APNs' sandbox.
    Sandbox,
    /// APNs' production.
    Production,
}

impl From<PushEnvironment> for rho_ui_core::PushEnvironment {
    fn from(environment: PushEnvironment) -> Self {
        match environment {
            PushEnvironment::Sandbox => Self::Sandbox,
            PushEnvironment::Production => Self::Production,
        }
    }
}

/// A device's registration for push ([`Client::register_push`]).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PushRegistration {
    /// The device the registration is on: the app's, by its token's name.
    pub device: String,
    /// Another device whose registration held the same push token, which
    /// moved to this one: a push token reaches one device.
    pub moved_from: Option<String>,
}

impl PushRegistration {
    fn of(response: DevicePushRegisterResponse) -> Self {
        Self {
            device: response.device,
            moved_from: response.moved_from,
        }
    }
}

impl From<PushError> for ClientError {
    fn from(error: PushError) -> Self {
        match error {
            PushError::Daemon(error) => error.into(),
            // A rho before push, or a connection on no paired device's own
            // token, in rho-ui-core's words.
            PushError::Unserved | PushError::NotABridgeDevice => Self::Daemon {
                message: error.to_string(),
            },
            // The daemon's message, which says what to run, or which of the
            // token, the environment and the key it refuses.
            PushError::NoBridge(message) | PushError::Invalid(message) => Self::Daemon { message },
        }
    }
}

#[uniffi::export]
impl Client {
    /// Whether machine `machine`'s daemon sends push notifications: push
    /// is set up on it, as its hello said when the app connected, so offer
    /// push only then. Disconnected, or unknown, reads as not sending them.
    /// It doesn't promise a registration: a connection on no paired
    /// device's own token is still refused ([`Self::register_push`]).
    pub fn sends_push(&self, machine: &str) -> bool {
        self.daemon(machine)
            .is_ok_and(|daemon| daemon.info().sends_push())
    }

    /// Registers the device the app runs on for pairing `pairing` of
    /// `machine`'s push notifications: to push service token `token`
    /// (APNs: the device token's hex), in `environment`, sealed to `key`,
    /// the device's X25519 public key, 32 bytes in unpadded base64url.
    /// Registering again replaces the device's registration; another
    /// device that held the same token loses it
    /// ([`PushRegistration::moved_from`]). A suspend waits for it to be
    /// answered. A pairing removed or replaced meanwhile reads as unknown
    /// rather than registering its replacement.
    ///
    /// # Errors
    ///
    /// If the machine isn't connected, or the daemon refuses: one from
    /// before push, a connection on no paired device's own token, or one
    /// with no bridge set up, says so, as does a token, environment or key
    /// it doesn't take. The core puts neither the token nor the key in an
    /// error; a refusal carries the daemon's own message.
    pub async fn register_push(
        &self,
        machine: &str,
        pairing: u64,
        token: &str,
        environment: PushEnvironment,
        key: &str,
    ) -> Result<PushRegistration, ClientError> {
        let (link, daemon, _write) = self.daemon_for_pairing_write(machine, pairing)?;
        let registration = DevicePushRegisterParams::new(token, environment.into(), key);
        let mut ownership = link.push_write_order().await;
        if self.machine_pairing(machine) != Some(pairing) {
            return Err(ClientError::UnknownMachine {
                machine: machine.to_owned(),
            });
        }
        if ownership.redeemed {
            ownership.cleanup_due = true;
        }
        let registered = daemon.register_push(&registration).await?;
        ownership.cleanup_due = true;
        Ok(PushRegistration::of(registered))
    }

    /// Stops pairing `pairing` of `machine`'s push notifications to the
    /// device the app runs on. Without a registration attempt by this
    /// installation (confirmed for a shared token), no request is sent.
    /// Returns whether it was registered: `false`
    /// is no error, so an unregister may be sent again. A suspend waits
    /// for it to be answered. A pairing removed or replaced meanwhile
    /// reads as unknown rather than unregistering its replacement.
    ///
    /// # Errors
    ///
    /// As [`Self::register_push`], bar a refused token, environment or key.
    pub async fn unregister_push(&self, machine: &str, pairing: u64) -> Result<bool, ClientError> {
        let (link, daemon, _write) = self.daemon_for_pairing_write(machine, pairing)?;
        let mut ownership = link.push_write_order().await;
        if self.machine_pairing(machine) != Some(pairing) {
            return Err(ClientError::UnknownMachine {
                machine: machine.to_owned(),
            });
        }
        if !ownership.cleanup_due {
            return Ok(false);
        }
        let removed = daemon.unregister_push().await?;
        ownership.cleanup_due = false;
        Ok(removed)
    }
}
