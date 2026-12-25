//! The keys that one-time codes got, each from the moment the bridge gave it
//! until something keeps it, whatever becomes of the form the code was pasted
//! in. The bridge spent the code, so trying the same one again takes its key,
//! and another code ends those that nobody uses by then.

use std::sync::Arc;

use gpui_kit::{App, AsyncApp, Global};
#[cfg(not(target_family = "wasm"))]
use gpui_kit::{AppContext as _, Task};
use rho_ui_core::{BridgeToken, KeyThere, PairingCode};
#[cfg(not(target_family = "wasm"))]
use rho_ui_core::{LocalNetwork, PairError};

use super::{end_key, tell_key_stays, token::NewKey, MachineId, MachineWork, Reach, Unused};

#[derive(Default)]
struct HeldKeys(Vec<Held>);
impl Global for HeldKeys {}

#[cfg_attr(
    target_family = "wasm",
    expect(dead_code, reason = "a page's server redeems its codes")
)]
struct Held {
    reach: Reach,
    code: PairingCode,
    token: BridgeToken,
    /// The listed machine it is for, if it isn't for one to add.
    machine: Option<MachineId>,
    /// Has a clone in each [`NewKey`] with this token: one being saved.
    claim: Arc<()>,
}

/// The key of `code` at the bridge reached by `address`, crossing `trusted`
/// networks, for the listed `machine` or one to add: the one held, or one
/// that it is redeemed for now. A redeem goes on if the task is dropped, as
/// it spends the code.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn key_for(
    address: &rho_ui_core::BridgeAddress,
    code: &PairingCode,
    trusted: Vec<LocalNetwork>,
    machine: Option<&MachineId>,
    cx: &mut App,
) -> Task<Result<NewKey, PairError>> {
    let held = &cx.default_global::<HeldKeys>().0;
    let at = |held: &&Held| held.reach.address() == address.as_str() && held.code == *code;
    if let Some(held) = held.iter().find(at) {
        if Arc::strong_count(&held.claim) > 1 {
            // Pasted in two forms at once: the other has its key.
            return Task::ready(Err(PairError::Unknown));
        }
        return Task::ready(Ok(NewKey {
            token: held.token.clone(),
            claim: Some(Arc::clone(&held.claim)),
        }));
    }
    let client = super::ClientId::get(cx);
    let route = rho_ui_core::BridgeRoute::new(address.clone()).trusting(trusted.clone());
    let redeem = rho_ui_core::redeem(route, code.clone(), super::hostname(), client);
    let redeem = cx.background_spawn(redeem);
    let reach = Reach::Bridge {
        address: address.clone(),
        trusted,
    };
    let (code, machine) = (code.clone(), machine.cloned());
    let work = MachineWork::begin(cx);
    let (send, receive) = futures::channel::oneshot::channel();
    cx.spawn(async move |cx| {
        let redeemed = redeem.await.map(|token| {
            let claim = Arc::new(());
            let held = Held {
                reach,
                code,
                token: token.clone(),
                machine,
                claim: Arc::clone(&claim),
            };
            cx.update(|cx| {
                end_held(cx, |_| true);
                cx.default_global::<HeldKeys>().0.push(held);
            });
            NewKey {
                token,
                claim: Some(claim),
            }
        });
        let _ = send.send(redeemed);
        drop(work);
    })
    .detach();
    cx.spawn(async move |_| receive.await.expect("a redeem ends before the app closes"))
}

/// Ends the keys held for the machine at `address`, which is on the list
/// without them.
pub(crate) fn end_held_at(address: &str, cx: &mut App) {
    end_held(cx, |held| held.reach.address() == address);
}

/// Ends the keys held for `machine`, which leaves the list.
pub(crate) fn end_held_for(machine: &MachineId, cx: &mut App) {
    end_held(cx, |held| held.machine.as_ref() == Some(machine));
}

/// Notes that the keychain has `token`, or that it is about to be ended.
pub(crate) fn release(token: &BridgeToken, cx: &mut App) {
    let held = &mut cx.default_global::<HeldKeys>().0;
    held.retain(|held| held.token != *token);
}

/// Ends `key`, which has no use, on the machine reached by `reach`, unless
/// another app may use it, and says what became of it.
pub(crate) async fn end_unused(key: NewKey, reach: &Reach, cx: &mut AsyncApp) -> KeyThere {
    if key.claim.is_none() {
        return KeyThere::Gone;
    }
    let ending = cx.update(|cx| {
        release(&key.token, cx);
        end_key(reach, key.token, cx)
    });
    ending.await
}

/// Ends each key held that `is` one to end, but none being saved.
fn end_held(cx: &mut App, is: impl Fn(&Held) -> bool) {
    let held = &mut cx.default_global::<HeldKeys>().0;
    let unused = held.extract_if(.., |held| Arc::strong_count(&held.claim) == 1 && is(held));
    for held in unused.collect::<Vec<_>>() {
        let work = MachineWork::begin(cx);
        let ending = end_key(&held.reach, held.token, cx);
        cx.spawn(async move |cx| {
            if ending.await == KeyThere::Stays {
                let label = held.reach.host();
                cx.update(|cx| tell_key_stays(Unused::Other, &label, cx));
            }
            drop(work);
        })
        .detach();
    }
}
