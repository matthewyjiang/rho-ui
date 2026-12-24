//! The bridge machines' tokens as the desktop app changes them, off the UI
//! thread. Each is kept for the machine at one address, and a change goes in
//! the order [`rho_ui_core::TokenAccount`] says.

pub(crate) use on::{copy, discard, forget, keep, switch};

#[cfg(not(target_family = "wasm"))]
mod on {
    use gpui_kit::{App, Task};
    use rho_ui_core::{BridgeAddress, Keychain, KeychainError, TokenAccount};

    use super::super::{AppKeychain, MachineId, RemoteMachine};
    use crate::settings::{update, Settings};

    /// What the token of machine `id` is kept as now, if it is on the list
    /// and reached over a bridge.
    fn listed(id: &MachineId, cx: &App) -> Option<TokenAccount> {
        let machine = cx.global::<Settings>().machine(id.as_str());
        machine.and_then(RemoteMachine::token_account)
    }

    /// Keeps `token` for machine `id` at `address`, where [`switch`] may then
    /// say it is. Fails with why, for the user.
    pub(crate) fn keep(
        id: &MachineId,
        address: &BridgeAddress,
        token: String,
        cx: &App,
    ) -> Task<Result<(), KeychainError>> {
        let (was, now) = (listed(id, cx), id.token_account(address));
        AppKeychain::run(cx, move |keychain| {
            match &was {
                Some(was) => keychain.settle_token(was)?,
                // One of a machine that had this ID before may be left.
                None => keychain.forget_token(&now)?,
            }
            keychain.keep_token(&now, &token)
        })
    }

    /// As [`keep`], for the token that the listed machine `id` has, if any:
    /// the user says that it is at `address`.
    pub(crate) fn copy(
        id: &MachineId,
        address: &BridgeAddress,
        cx: &App,
    ) -> Task<Result<(), KeychainError>> {
        let Some(was) = listed(id, cx) else {
            return Task::ready(Ok(()));
        };
        let now = id.token_account(address);
        AppKeychain::run(cx, move |keychain| {
            keychain.settle_token(&was)?;
            match keychain.token(&was)? {
                Some(token) => keychain.keep_token(&now, &token),
                None => Ok(()),
            }
        })
    }

    /// Has the settings say that machine `id` is at `address`, for which its
    /// token is kept, and forgets the one for where it was.
    pub(crate) fn switch(id: &MachineId, address: &BridgeAddress, cx: &mut App) {
        let was = cx.global::<Settings>().machine(id.as_str());
        let Some(was) = was.and_then(RemoteMachine::bridge_address).cloned() else {
            // Removed meanwhile.
            return discard(id, address, cx);
        };
        if was == *address {
            return;
        }
        update(cx, |settings| {
            if let Some(machine) = settings.machine_mut(id.as_str()) {
                machine.set_address(address.clone());
            }
        });
        // One that isn't saved still has the old address in the file.
        if cx.global::<Settings>().unsaved.is_none() {
            discard(id, &was, cx);
        }
    }

    /// Forgets the token kept for machine `id` at `address`, unless it is
    /// there.
    pub(crate) fn discard(id: &MachineId, address: &BridgeAddress, cx: &App) {
        let account = id.token_account(address);
        if listed(id, cx).as_ref() != Some(&account) {
            clean_up(id, cx, move |keychain| keychain.discard_token(&account));
        }
    }

    /// Forgets the tokens of `machine`, as it leaves the settings.
    pub(crate) fn forget(machine: &RemoteMachine, cx: &App) {
        if let Some(account) = machine.token_account() {
            clean_up(&machine.id, cx, move |keychain| {
                keychain.forget_token(&account)
            });
        }
    }

    /// Has `forget` forget a token of machine `id` that nothing uses.
    #[expect(
        clippy::print_stderr,
        reason = "rho-ui has no log; stderr reaches the terminal or the journal"
    )]
    fn clean_up(
        id: &MachineId,
        cx: &App,
        forget: impl FnOnce(&Keychain) -> Result<(), KeychainError> + Send + 'static,
    ) {
        let id = id.clone();
        AppKeychain::run(cx, move |keychain| {
            if let Err(error) = forget(keychain) {
                eprintln!("rho-ui: couldn't remove a token of {id} from the keychain: {error}");
            }
        })
        .detach();
    }
}

/// A browser has no keychain.
#[cfg(target_family = "wasm")]
mod on {
    use gpui_kit::{App, Task};
    use rho_ui_core::{BridgeAddress, KeychainError};

    use super::super::{MachineId, RemoteMachine};

    fn none() -> Task<Result<(), KeychainError>> {
        Task::ready(Err(KeychainError::Failed("a browser has none".to_owned())))
    }

    pub(crate) fn keep(
        _: &MachineId,
        _: &BridgeAddress,
        _: String,
        _: &App,
    ) -> Task<Result<(), KeychainError>> {
        none()
    }

    pub(crate) fn copy(
        _: &MachineId,
        _: &BridgeAddress,
        _: &App,
    ) -> Task<Result<(), KeychainError>> {
        none()
    }

    pub(crate) fn switch(_: &MachineId, _: &BridgeAddress, _: &mut App) {}

    pub(crate) fn discard(_: &MachineId, _: &BridgeAddress, _: &App) {}

    pub(crate) fn forget(_: &RemoteMachine, _: &App) {}
}
