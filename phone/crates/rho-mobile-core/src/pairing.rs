//! Pairing the phone with a machine by the string another client shows,
//! as rho-ui-core reads it ([`BridgePaste`]): a version-1 string carries
//! the bridge's token, as `rho daemon bridge pair <name>` prints it; a
//! version-2 one carries a one-time code, which the bridge's `POST /pair`
//! trades for a token of this device's own ([`rho_ui_core::redeem`]).
//! Either way the app gets the machine's address, name and token
//! ([`PairedMachine`]), keeps the token in its Keychain, and hands it to
//! [`crate::Client::connect`].

use std::fmt;

use rho_ui_core::{BridgePaste, BridgeRefusal, BridgeRoute, PairError, PasteProblem};

/// What a pairing string paired: the machine, and its token. `Debug`
/// leaves the token out, and Swift describes one by it; only reflection,
/// as `dump`, shows the token.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
#[uniffi::export(Debug)]
pub struct PairedMachine {
    /// The machine's name, as it calls itself, or its address's host when
    /// it gave none.
    pub name: String,
    /// The bridge's address, such as `wss://devbox.tailnet.ts.net/ws`.
    pub address: String,
    /// The token this device connects with, `rho_daemon_` and 64 hex
    /// digits.
    pub token: String,
    /// This token was issued for this installation by a one-time redemption.
    pub redeemed: bool,
}

impl fmt::Debug for PairedMachine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairedMachine")
            .field("name", &self.name)
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

/// Why a pairing string paired nothing. None carries the string, its code
/// or a token.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum PairFailure {
    /// Neither a pairing string nor a token.
    #[error("not a pairing string")]
    NotPairing,
    /// A newer rho wrote it, in a shape this app can't read.
    #[error("the pairing string needs a newer app")]
    Newer,
    /// Only part of it was copied, or it was changed.
    #[error("the pairing string is damaged")]
    Damaged,
    /// A bridge's token alone, without the address a pairing string
    /// carries beside it.
    #[error("a token alone, without its bridge's address")]
    TokenAlone,
    /// The one-time code expired before it reached the bridge.
    #[error("the pairing code expired")]
    Expired,
    /// The bridge doesn't know the one-time code: it was used already, or
    /// the bridge never issued it.
    #[error("the pairing code was used already, or isn't this bridge's")]
    Used,
    /// The bridge has no `POST /pair`: it runs a rho before 3.12.
    #[error("the bridge needs rho 3.12 to pair by code")]
    TooOld,
    /// What would refuse a connection there too: the address's host name,
    /// a network `ws://` may not cross, or a certificate the OS refuses.
    /// The code wasn't spent.
    #[error("{refusal}")]
    Refused {
        /// Why.
        refusal: BridgeRefusal,
    },
    /// The bridge couldn't be reached, or failed.
    #[error("{message}")]
    Failed {
        /// Why, in rho-ui-core's words.
        message: String,
    },
}

impl From<PasteProblem> for PairFailure {
    fn from(problem: PasteProblem) -> Self {
        match problem {
            PasteProblem::NotPairing => Self::NotPairing,
            PasteProblem::Newer => Self::Newer,
            PasteProblem::Damaged => Self::Damaged,
        }
    }
}

impl From<PairError> for PairFailure {
    fn from(error: PairError) -> Self {
        match error {
            PairError::Expired => Self::Expired,
            PairError::Unknown => Self::Used,
            PairError::TooOld => Self::TooOld,
            PairError::Refused(refusal) => Self::Refused { refusal },
            PairError::Failed(error) => Self::Failed {
                message: error.to_string(),
            },
        }
    }
}

/// The same address [`pair`] would keep, without redeeming a code.
///
/// # Errors
///
/// A malformed pairing string or a token without a bridge address.
#[uniffi::export]
pub fn pairing_address(paste: &str) -> Result<String, PairFailure> {
    match BridgePaste::read(paste.trim())? {
        BridgePaste::Pairing { address, .. } | BridgePaste::Code { address, .. } => {
            Ok(address.to_string())
        }
        BridgePaste::Token(_) => Err(PairFailure::TokenAlone),
    }
}

/// Only code redemption requires access to the installation identity.
#[uniffi::export]
#[must_use]
pub fn pairing_needs_client_id(paste: &str) -> bool {
    matches!(
        BridgePaste::read(paste.trim()),
        Ok(BridgePaste::Code { .. })
    )
}

/// Pairs with the machine `paste` names, a pairing string as pasted or
/// scanned, whitespace around it and all: a version-1 string's token as
/// it is, or a version-2 string's one-time code redeemed on the bridge for
/// a token of this device's own, which the bridge names `device_name`,
/// such as the phone's name. Nothing is kept: the app keeps what it
/// returns.
///
/// # Errors
///
/// Why it paired nothing, as [`PairFailure`] says.
#[uniffi::export]
pub async fn pair(
    paste: String,
    device_name: String,
    client_id: String,
) -> Result<PairedMachine, PairFailure> {
    let (address, name, token, redeemed) = match BridgePaste::read(paste.trim())? {
        BridgePaste::Pairing {
            address,
            token,
            name,
        } => (address, name, token, false),
        BridgePaste::Code {
            address,
            code,
            name,
        } => {
            let route = BridgeRoute::new(address.clone());
            let client =
                rho_ui_core::DeviceClientId::new(client_id).map_err(|_| PairFailure::Failed {
                    message: "Invalid device identifier".to_owned(),
                })?;
            let token = rho_ui_core::redeem(route, code, device_name, client).await?;
            (address, name, token, true)
        }
        BridgePaste::Token(_) => return Err(PairFailure::TokenAlone),
    };
    Ok(PairedMachine {
        // As the desktop names a machine that gave no name of its own.
        name: if name.is_empty() {
            address.host()
        } else {
            name
        },
        address: address.to_string(),
        token: token.secret().to_owned(),
        redeemed,
    })
}
