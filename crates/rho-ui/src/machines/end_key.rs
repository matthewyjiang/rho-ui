//! Ending this app's own key on a machine reached over its bridge, once
//! the app has no more use for it ([`rho_ui_core::end_key`]). A page has no
//! key: its server ends them.

#[cfg(not(target_family = "wasm"))]
use gpui_kit::AppContext as _;
use gpui_kit::{App, SharedString, Task};
use rho_ui_core::{BridgeRefusal, BridgeToken, DaemonId, KeyThere};

use super::{MachineStatus, Reach};

/// Ends `key` on the machine reached by `reach` if it is this app's own.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn end_key(reach: &Reach, key: BridgeToken, cx: &App) -> Task<KeyThere> {
    match route(reach) {
        Some(route) => {
            let client = super::ClientId::get(cx);
            cx.background_spawn(rho_ui_core::end_key(route, key, client, None))
        }
        None => Task::ready(KeyThere::Gone),
    }
}

/// Ends `old`, which `new` replaced on the machine reached by `reach`, if it
/// is this app's own and the daemon `known` as the machine's has taken `new`.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn end_replaced(
    reach: &Reach,
    old: BridgeToken,
    new: BridgeToken,
    known: Option<DaemonId>,
    cx: &App,
) -> Task<KeyThere> {
    match route(reach).zip(known) {
        Some((route, known)) => {
            let client = super::ClientId::get(cx);
            cx.background_spawn(rho_ui_core::end_replaced_key(
                route, old, new, client, known,
            ))
        }
        None => Task::ready(KeyThere::Stays),
    }
}

#[cfg(not(target_family = "wasm"))]
fn route(reach: &Reach) -> Option<rho_ui_core::BridgeRoute> {
    match reach {
        Reach::Bridge { address, trusted } => {
            let route = rho_ui_core::BridgeRoute::new(address.clone());
            Some(route.trusting(trusted.clone()))
        }
        Reach::Ssh { .. } => None,
    }
}

#[cfg(target_family = "wasm")]
pub(crate) fn end_key(_: &Reach, _: BridgeToken, _: &App) -> Task<KeyThere> {
    Task::ready(KeyThere::Stays)
}

#[cfg(target_family = "wasm")]
pub(crate) fn end_replaced(
    _: &Reach,
    _: BridgeToken,
    _: BridgeToken,
    _: Option<DaemonId>,
    _: &App,
) -> Task<KeyThere> {
    Task::ready(KeyThere::Stays)
}

/// What becomes of the key as a machine of this `status` is removed, as far
/// as the app can tell before it tries: it stays where the machine can't be
/// reached, or its Rho doesn't say whose key it is (before 3.19).
pub(crate) fn key_after_removal(status: Option<&MachineStatus>) -> KeyThere {
    const SAYS_WHOSE: semver::Version = semver::Version::new(3, 19, 0);
    match status {
        None
        | Some(
            MachineStatus::Connecting
            // Refused or missing: there is none to end.
            | MachineStatus::Refused(BridgeRefusal::Token | BridgeRefusal::NoToken),
        ) => KeyThere::Gone,
        Some(MachineStatus::Ready { version, .. }) => {
            match semver::Version::parse(version) {
                Ok(version) if version < SAYS_WHOSE => KeyThere::Stays,
                _ => KeyThere::Gone,
            }
        }
        Some(_) => KeyThere::Stays,
    }
}

/// Says that a code's machine is on the list, and if the key it got `there`
/// stays, that too.
pub(crate) fn listed_already(there: KeyThere) -> SharedString {
    why_unused("That machine is on the list.", there)
}

/// `why` a code was of no use, and if the key it got `there` stays, that
/// too.
pub(crate) fn why_unused(why: &'static str, there: KeyThere) -> SharedString {
    match there {
        KeyThere::Gone => why.into(),
        KeyThere::Stays => {
            format!("{why} The new token stays valid there until you revoke it.").into()
        }
    }
}

/// A key on a machine that this app has no more use for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unused {
    /// The one that a new one replaced.
    Replaced,
    /// That of a machine removed or never added.
    Other,
}

/// Says that `key` stays valid on the machine called `label`, whatever view
/// is there by now.
pub(crate) fn tell_key_stays(key: Unused, label: &str, cx: &mut App) {
    let which = match key {
        Unused::Replaced => "old token",
        Unused::Other => "token",
    };
    let title = format!("{label} still accepts its {which}");
    let how = format!("Revoke it on {label} to end it.");
    crate::failure::note_app(title, Some(how.into()), cx);
}

/// Says that a key stays valid on the machine called `label`.
pub(crate) fn key_stays(label: &str) -> SharedString {
    format!("Its token stays valid on {label} until you revoke it there.").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a key that may still open the machine, and that the app can't
    /// end, is said to stay: one refused there has ended already.
    #[test]
    fn a_key_stays_where_the_machine_cant_be_reached() {
        let refused = MachineStatus::Refused;
        for (status, there) in [
            (MachineStatus::Offline("no answer".into()), KeyThere::Stays),
            (MachineStatus::Stopped, KeyThere::Stays),
            (
                refused(BridgeRefusal::Host { name: "box".into() }),
                KeyThere::Stays,
            ),
            (refused(BridgeRefusal::Token), KeyThere::Gone),
            (refused(BridgeRefusal::NoToken), KeyThere::Gone),
            (MachineStatus::Connecting, KeyThere::Gone),
        ] {
            assert_eq!(key_after_removal(Some(&status)), there, "{status:?}");
        }
    }
}
