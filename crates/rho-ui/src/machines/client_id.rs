//! This install's client id, which every redeem of a one-time code sends
//! (rho 3.19), so a machine that vouches for this client names the same
//! one: made once, kept under [`Key::ClientId`]. A page has none:
//! its server redeems codes, with this computer's.

use gpui_kit::{App, Global};
use rho_ui_core::DeviceClientId;

use crate::store::{Key, StateDb};

/// This install's client id; a global, loaded at start.
#[derive(Debug)]
pub(crate) struct ClientId(DeviceClientId);

impl Global for ClientId {}

impl ClientId {
    /// The id `db` keeps, made and kept there if it has none.
    pub(crate) fn load(db: &StateDb) -> Self {
        if let Some(id) = db
            .get(Key::ClientId)
            .and_then(|id| DeviceClientId::new(id).ok())
        {
            return Self(id);
        }
        let id = new_client_id();
        db.set(Key::ClientId, id.as_str());
        Self(id)
    }

    /// The id `connection`'s database keeps, made and kept there if it has
    /// none, for `rho-ui serve`.
    #[cfg(unix)]
    pub(crate) fn of_install(
        connection: &rusqlite::Connection,
    ) -> rusqlite::Result<DeviceClientId> {
        let made = new_client_id();
        let kept = StateDb::keep_first(connection, Key::ClientId, made.as_str())?;
        Ok(DeviceClientId::new(kept).unwrap_or(made))
    }

    /// This install's client id.
    pub(crate) fn get(cx: &App) -> DeviceClientId {
        cx.global::<Self>().0.clone()
    }
}

/// A new client id: 16 random bytes, in hex.
fn new_client_id() -> DeviceClientId {
    use std::fmt::Write as _;

    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).expect("the OS has a random source");
    let hex = bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    });
    DeviceClientId::new(hex).expect("32 hex digits are a client id")
}
