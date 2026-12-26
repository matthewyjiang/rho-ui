//! The bridge machines' tokens as the desktop app changes them, off the UI
//! thread. Each is kept for the machine at one address, and a change goes in
//! the order [`rho_ui_core::TokenAccount`] says.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use futures::{channel::oneshot, future::join_all};
use gpui_kit::{App, AsyncApp, Entity, Global, Task};
use rho_ui_core::{BridgeAddress, BridgeToken, DaemonId, KeyThere, KeychainError};

use super::{
    ask, end_key, end_replaced,
    held::{end_held_at, end_held_for, end_unused, release},
    tell_key_stays, DaemonAction, KnownDaemons, MachineId, MachineWork, Machines, RemoteMachine,
    Unused,
};
use crate::settings::{update, Settings};

use on::{copy, forget_kept, kept_now, switch};
pub(crate) use on::{discard, keep};

/// The machines whose address or token is being changed, and those the
/// keychain didn't let go to an address the user typed. A change belongs to
/// the app, not to the page it was made on, which may close: until it ends,
/// nothing else changes the machine's address or token but its removal, which
/// ends it.
#[derive(Default)]
pub(crate) struct Changes(HashMap<MachineId, Change>);
impl Global for Changes {}

enum Change {
    /// On its way to an address the user typed.
    Moving {
        to: BridgeAddress,
        /// Moves it. Dropped, it doesn't.
        _task: Task<()>,
    },
    MoveRefused {
        to: BridgeAddress,
        why: KeychainError,
    },
    /// Getting another token ([`save`]). A save goes on without this, to end
    /// the token it got, so it knows by this whether the machine is still the
    /// one it began with.
    Saving(Rc<()>),
    /// Leaving the list, once its token is ended there: by this app, or in a
    /// page, by its server.
    Removing,
}

/// A key from what the user pasted, or from a machine it is linked with.
#[derive(Clone)]
pub(crate) struct NewKey {
    pub token: BridgeToken,
    /// Set if a one-time code got it, so nothing else has it. While this is
    /// kept, the key is in use ([`super::held`]).
    pub claim: Option<Arc<()>>,
}

/// Why [`save`] saved nothing.
pub(crate) enum NotSaved<E> {
    /// There was no key.
    NoKey(E),
    /// The keychain didn't keep it.
    Keychain(KeychainError),
    /// The machine was removed meanwhile, so it has no use, nor has the one
    /// that the keychain had until then, which it was kept `over`.
    Removed { over: Option<BridgeToken> },
}

/// Has machine `id`, on the list and not changing already, reached at
/// `address` with the token it has, once the keychain has it for there.
pub(crate) fn move_to(id: &MachineId, address: BridgeAddress, cx: &mut App) {
    let copied = copy(id, &address, cx);
    let from = address_of(id, cx);
    let (machine, to) = (id.clone(), address.clone());
    let task = cx.spawn(async move |cx| {
        let copied = copied.await;
        cx.update(|cx| {
            // Refused, it deletes nothing: what is kept for there isn't its own.
            let refused = match copied {
                // Another app that removed it has ended the token, if it could.
                Ok(()) if address_of(&machine, cx) == from => {
                    arrive(&machine, &address, cx);
                    None
                }
                // Moved or removed by another app meanwhile: the copy has no use.
                Ok(()) => {
                    discard(&machine, &address, cx);
                    None
                }
                Err(why) => Some(Change::MoveRefused { to: address, why }),
            };
            let changes = &mut cx.default_global::<Changes>().0;
            match refused {
                Some(refused) => changes.insert(machine, refused),
                None => changes.remove(&machine),
            };
        });
    });
    let changes = &mut cx.default_global::<Changes>().0;
    changes.insert(id.clone(), Change::Moving { to, _task: task });
}

/// Where the bridge machine `id` is, by this app's list.
fn address_of(id: &MachineId, cx: &App) -> Option<BridgeAddress> {
    let machine = cx.global::<Settings>().machine(id.as_str());
    machine.and_then(RemoteMachine::bridge_address).cloned()
}

/// Has `machine`, on the list and not changing already, reached at `address`
/// with `key` once there is one and the keychain has it, and `machines`
/// connect to it again. Then ends the keys without a use, the one it had, and
/// the new one if the machine was removed meanwhile, and says so if one stays
/// on the machine, called `label`.
///
/// This goes on if the task is dropped. A code's key that the keychain then
/// refuses is ended, as nobody is there to try it again.
pub(crate) fn save<E: 'static>(
    machine: &RemoteMachine,
    address: BridgeAddress,
    label: String,
    key: Task<Result<NewKey, E>>,
    machines: Entity<Machines>,
    cx: &mut App,
) -> Task<Result<(), NotSaved<E>>> {
    let (send, receive) = oneshot::channel();
    let work = MachineWork::begin(cx);
    let begun = Rc::new(());
    let saving = Change::Saving(Rc::clone(&begun));
    let id = machine.id();
    cx.default_global::<Changes>().0.insert(id.clone(), saving);
    // Where the keys are ended, whether the machine is still listed or not.
    let was = machine.reach.clone();
    let mut there = machine.clone();
    there.set_address(address.clone());
    cx.spawn(async move |cx| {
        let saved = keep_new(&id, &address, key, &begun, cx).await;
        if !matches!(saved, Err((NotSaved::NoKey(_) | NotSaved::Keychain(_), _))) {
            cx.update(|cx| ask(&machines, DaemonAction::Connect(id), cx));
        }
        let (which, ended) = match saved {
            Ok(Replaced { old, new, known }) => {
                let _ = send.send(Ok(()));
                let ended = match old {
                    Some(old) => {
                        cx.update(|cx| end_replaced(&there.reach, old, new, known, cx))
                            .await
                    }
                    None => KeyThere::Gone,
                };
                (Unused::Replaced, ended)
            }
            Err((why, key)) => {
                let over = match &why {
                    NotSaved::Removed { over } => over.clone(),
                    NotSaved::NoKey(_) | NotSaved::Keychain(_) => None,
                };
                let removed = matches!(why, NotSaved::Removed { .. });
                let unheard = send.send(Err(why)).is_err();
                let mut ended = match key.filter(|_| removed || unheard) {
                    Some(key) => end_unused(key, &there.reach, cx).await,
                    None => KeyThere::Gone,
                };
                if let Some(over) = over {
                    if cx.update(|cx| end_key(&was, over, cx)).await == KeyThere::Stays {
                        ended = KeyThere::Stays;
                    }
                }
                (Unused::Other, ended)
            }
        };
        if ended == KeyThere::Stays {
            cx.update(|cx| tell_key_stays(which, &label, cx));
        }
        drop(work);
    })
    .detach();
    cx.spawn(async move |_| receive.await.expect("a save ends before the app closes"))
}

/// The token kept until now, if it has no use any more, and the one kept
/// over it.
struct Replaced {
    old: Option<BridgeToken>,
    new: BridgeToken,
    /// The daemon the machine is known by.
    known: Option<DaemonId>,
}

/// The part of a [`save`] that the machine's [`Change`] stands for: keeps
/// the key, and has the settings say that the machine is at `address`. Fails
/// with the key that nothing keeps.
async fn keep_new<E: 'static>(
    id: &MachineId,
    address: &BridgeAddress,
    key: Task<Result<NewKey, E>>,
    begun: &Rc<()>,
    cx: &mut AsyncApp,
) -> Result<Replaced, (NotSaved<E>, Option<NewKey>)> {
    let new = match key.await {
        Ok(new) => new,
        Err(why) => {
            cx.update(|cx| finish(id, begun, cx));
            return Err((NotSaved::NoKey(why), None));
        }
    };
    let keeping = cx.update(|cx| {
        is_saving(id, begun, cx).then(|| keep(id, address, new.token.secret().to_owned(), cx))
    });
    let Some(keeping) = keeping else {
        return Err((NotSaved::Removed { over: None }, Some(new)));
    };
    let kept = keeping.await;
    cx.update(|cx| {
        let mine = finish(id, begun, cx);
        let old = match kept {
            Ok(old) => old.and_then(|old| old.parse().ok()),
            Err(why) if mine => return Err((NotSaved::Keychain(why), Some(new))),
            Err(_) => None,
        };
        let old = old.filter(|old| *old != new.token);
        if !mine {
            discard(id, address, cx);
            return Err((NotSaved::Removed { over: old }, Some(new)));
        }
        let was = cx.global::<Settings>().machine(id.as_str());
        let moves = was.and_then(RemoteMachine::bridge_address) != Some(address);
        if !arrive(id, address, cx) {
            return Err((NotSaved::Removed { over: old }, Some(new)));
        }
        release(&new.token, cx);
        // A move that isn't saved has the file say where it was, for which
        // the old one is still kept.
        let in_use = moves && cx.global::<Settings>().unsaved.is_some();
        Ok(Replaced {
            old: old.filter(|_| !in_use),
            new: new.token,
            known: KnownDaemons::of(id, cx),
        })
    })
}

/// Whether machine `id` still gets the token that the save `begun` is for.
fn is_saving(id: &MachineId, begun: &Rc<()>, cx: &App) -> bool {
    let changes = cx.try_global::<Changes>();
    let change = changes.and_then(|changes| changes.0.get(id));
    matches!(change, Some(Change::Saving(now)) if Rc::ptr_eq(now, begun))
}

/// Ends machine `id`'s change if it is the save `begun`, and says whether it
/// was.
fn finish(id: &MachineId, begun: &Rc<()>, cx: &mut App) -> bool {
    let mine = is_saving(id, begun, cx);
    if mine {
        cx.default_global::<Changes>().0.remove(id);
    }
    mine
}

/// Has the settings say that machine `id` is at `address`, for which its
/// token is kept, and says whether it is. If another app took the machine off
/// the settings file meanwhile, or put one over ssh in its place, this forgets
/// the token, as nothing else ever would.
fn arrive(id: &MachineId, address: &BridgeAddress, cx: &mut App) -> bool {
    switch(id, address, cx);
    let filed = cx.global::<Settings>().filed(id);
    let filed = filed.is_some_and(|machine| machine.bridge_address().is_some());
    if !filed {
        on::forget_at(id, address, cx);
    }
    filed
}

/// Whether the address or the token of machine `id` is being changed.
pub(crate) fn is_changing(id: &MachineId, cx: &App) -> bool {
    let changes = cx.try_global::<Changes>();
    let change = changes.and_then(|changes| changes.0.get(id));
    matches!(
        change,
        Some(Change::Moving { .. } | Change::Saving(_) | Change::Removing)
    )
}

/// The address the user typed for machine `id`, until it is there.
pub(crate) fn typed<'a>(id: &MachineId, cx: &'a App) -> Option<&'a BridgeAddress> {
    match cx.try_global::<Changes>()?.0.get(id)? {
        Change::Moving { to, .. } | Change::MoveRefused { to, .. } => Some(to),
        Change::Saving(_) | Change::Removing => None,
    }
}

/// Why the keychain didn't let machine `id` go where the user typed.
pub(crate) fn move_refused<'a>(id: &MachineId, cx: &'a App) -> Option<&'a KeychainError> {
    match cx.try_global::<Changes>()?.0.get(id)? {
        Change::MoveRefused { why, .. } => Some(why),
        Change::Moving { .. } | Change::Saving(_) | Change::Removing => None,
    }
}

/// Whether machine `id` is being removed.
pub(crate) fn is_removing(id: &MachineId, cx: &App) -> bool {
    let changes = cx.try_global::<Changes>();
    changes.is_some_and(|changes| matches!(changes.0.get(id), Some(Change::Removing)))
}

/// Notes that machine `id` is being removed, which ends its other change, and
/// says whether that is news.
pub(crate) fn begin_removal(id: &MachineId, cx: &mut App) -> bool {
    let changes = &mut cx.default_global::<Changes>().0;
    match changes.insert(id.clone(), Change::Removing) {
        Some(Change::Removing) => return false,
        Some(Change::Moving { to, .. }) => discard(id, &to, cx),
        Some(Change::MoveRefused { .. } | Change::Saving(_)) | None => {}
    }
    true
}

/// Notes that the removal of machine `id` is over, whatever came of it.
pub(crate) fn end_removal(id: &MachineId, cx: &mut App) {
    cx.default_global::<Changes>().0.remove(id);
}

/// The user leaves machine `id`, which isn't changing, where it is.
pub(crate) fn stay(id: &MachineId, cx: &mut App) {
    cx.default_global::<Changes>().0.remove(id);
}

/// Removes `machine`, once [`begin_removal`] has noted it: ends its token
/// there, unless the user was `told` that it stays, then forgets both here
/// whatever came of that. Returns what became of the token there.
pub(crate) fn remove(machine: &RemoteMachine, told: KeyThere, cx: &mut App) -> Task<KeyThere> {
    if told == KeyThere::Stays || machine.bridge_address().is_none() {
        take_off(machine, cx).detach();
        return Task::ready(told);
    }
    let work = MachineWork::begin(cx);
    let kept: Vec<_> = places(machine, cx)
        .into_iter()
        .map(|place| (kept_now(&place, cx), place.reach))
        .collect();
    let machine = machine.clone();
    cx.spawn(async move |cx| {
        let (mut there, mut ended) = (KeyThere::Gone, Vec::new());
        for (kept, reach) in kept {
            let token = match kept.await {
                Ok(Some(token)) if !ended.contains(&token) => token,
                Ok(_) => continue,
                Err(_) => {
                    there = KeyThere::Stays;
                    continue;
                }
            };
            // Nothing takes one that is none.
            if let Ok(key) = token.parse() {
                if cx.update(|cx| end_key(&reach, key, cx)).await == KeyThere::Stays {
                    there = KeyThere::Stays;
                    continue;
                }
            }
            ended.push(token);
        }
        let had = cx.update(|cx| take_off(&machine, cx)).await;
        // One that came meanwhile, which nothing ended.
        if had.iter().any(|token| !ended.contains(token)) {
            there = KeyThere::Stays;
        }
        drop(work);
        there
    })
}

/// Who took a machine off the list.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GoneBy {
    /// The user, in this app.
    User,
    /// Another app, or a settings file that is broken for a while.
    Other,
}

/// The machines that left the list, as they were, until the app takes note
/// ([`take_gone`]).
#[derive(Default)]
struct Gone(Vec<(RemoteMachine, GoneBy)>);
impl Global for Gone {}

/// The machines that left the list since the last look, as they were.
pub(crate) fn take_gone(cx: &mut App) -> Vec<(RemoteMachine, GoneBy)> {
    std::mem::take(&mut cx.default_global::<Gone>().0)
}

/// The settings file no longer lists `machine`, nor does this app: another
/// removed it, or the file is broken for a while. Notes that for the app,
/// unless this one is removing it too, and ends the keys held for it.
pub(crate) fn removed_elsewhere(machine: &RemoteMachine, cx: &mut App) {
    let id = &machine.id;
    if is_removing(id, cx) {
        let gone = &mut cx.default_global::<Gone>().0;
        gone.push((machine.clone(), GoneBy::User));
        return;
    }
    // What is under way ends its own; a move the keychain refused doesn't.
    if !is_changing(id, cx) {
        stay(id, cx);
    }
    end_held_for(id, cx);
    let gone = &mut cx.default_global::<Gone>().0;
    gone.push((machine.clone(), GoneBy::Other));
}

/// `machine` as the settings file has it, where another app may have moved
/// it, and as this app does.
fn places(machine: &RemoteMachine, cx: &App) -> Vec<RemoteMachine> {
    let filed = cx.global::<Settings>().filed(&machine.id);
    let moved = filed.filter(|filed| filed.bridge_address() != machine.bridge_address());
    moved.into_iter().chain([machine.clone()]).collect()
}

/// Takes `machine` off the settings, and returns the tokens it had, which
/// the keychain forgets. Its change ends: a machine added with its ID from
/// now on has none of either.
fn take_off(machine: &RemoteMachine, cx: &mut App) -> Task<Vec<String>> {
    let id = &machine.id;
    let places = places(machine, cx);
    let gone = &mut cx.default_global::<Gone>().0;
    gone.push((machine.clone(), GoneBy::User));
    update(cx, |settings| {
        settings.machines.retain(|machine| machine.id != *id);
    });
    end_removal(id, cx);
    end_held_for(id, cx);
    let mut had = Vec::new();
    for place in &places {
        end_held_at(place.reach.address(), cx);
        had.push(forget_kept(place, cx));
    }
    cx.spawn(async move |_| join_all(had).await.into_iter().flatten().collect())
}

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
    /// say it is, and returns the one it had. Fails with why, for the user.
    pub(crate) fn keep(
        id: &MachineId,
        address: &BridgeAddress,
        token: String,
        cx: &App,
    ) -> Task<Result<Option<String>, KeychainError>> {
        let (was, now) = (listed(id, cx), id.token_account(address));
        AppKeychain::run(cx, move |keychain| {
            let old = if let Some(was) = &was {
                keychain.settle_token(was)?;
                // One that can't be read is replaced all the same.
                read(keychain, was).ok().flatten()
            } else {
                // One of a machine that had this ID before may be left.
                keychain.forget_token(&now)?;
                None
            };
            keychain.keep_token(&now, &token)?;
            Ok(old)
        })
    }

    /// The token kept as `account` now, not one read before, which another
    /// app may have replaced. The keychain may ask the user to unlock it.
    fn read(keychain: &Keychain, account: &TokenAccount) -> Result<Option<String>, KeychainError> {
        let read = keychain.read_token(account);
        read.or_else(|_| keychain.token(account))
    }

    /// The token kept for `machine` now, if any.
    pub(crate) fn kept_now(
        machine: &RemoteMachine,
        cx: &App,
    ) -> Task<Result<Option<String>, KeychainError>> {
        match machine.token_account() {
            Some(account) => AppKeychain::run(cx, move |keychain| read(keychain, &account)),
            None => Task::ready(Ok(None)),
        }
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
        if listed(id, cx).as_ref() != Some(&id.token_account(address)) {
            forget_at(id, address, cx);
        }
    }

    /// Forgets the token kept for machine `id` at `address`.
    pub(crate) fn forget_at(id: &MachineId, address: &BridgeAddress, cx: &App) {
        let account = id.token_account(address);
        clean_up(id, cx, move |keychain| keychain.discard_token(&account)).detach();
    }

    /// Forgets the tokens of `machine`, as it leaves the settings, and
    /// returns the one it had.
    pub(crate) fn forget_kept(machine: &RemoteMachine, cx: &App) -> Task<Option<String>> {
        let Some(account) = machine.token_account() else {
            return Task::ready(None);
        };
        clean_up(&machine.id, cx, move |keychain| {
            let had = read(keychain, &account).ok().flatten();
            keychain.forget_token(&account)?;
            Ok(had)
        })
    }

    /// Has `forget` forget a token of machine `id` that nothing uses, and
    /// returns what it does.
    #[expect(
        clippy::print_stderr,
        reason = "rho-ui has no log; stderr reaches the terminal or the journal"
    )]
    fn clean_up<T: Default + Send + 'static>(
        id: &MachineId,
        cx: &App,
        forget: impl FnOnce(&Keychain) -> Result<T, KeychainError> + Send + 'static,
    ) -> Task<T> {
        let id = id.clone();
        AppKeychain::run(cx, move |keychain| {
            forget(keychain).unwrap_or_else(|error| {
                eprintln!("rho-ui: couldn't remove a token of {id} from the keychain: {error}");
                T::default()
            })
        })
    }
}

/// A browser has no keychain.
#[cfg(target_family = "wasm")]
mod on {
    use gpui_kit::{App, Task};
    use rho_ui_core::{BridgeAddress, KeychainError};

    use super::super::{MachineId, RemoteMachine};

    fn none<T: 'static>() -> Task<Result<T, KeychainError>> {
        Task::ready(Err(KeychainError::Failed("a browser has none".to_owned())))
    }

    pub(crate) fn keep(
        _: &MachineId,
        _: &BridgeAddress,
        _: String,
        _: &App,
    ) -> Task<Result<Option<String>, KeychainError>> {
        none()
    }

    pub(crate) fn copy(
        _: &MachineId,
        _: &BridgeAddress,
        _: &App,
    ) -> Task<Result<(), KeychainError>> {
        none()
    }

    pub(crate) fn kept_now(
        _: &RemoteMachine,
        _: &App,
    ) -> Task<Result<Option<String>, KeychainError>> {
        none()
    }

    pub(crate) fn switch(_: &MachineId, _: &BridgeAddress, _: &mut App) {}

    pub(crate) fn discard(_: &MachineId, _: &BridgeAddress, _: &App) {}

    pub(crate) fn forget_at(_: &MachineId, _: &BridgeAddress, _: &App) {}

    pub(crate) fn forget_kept(_: &RemoteMachine, _: &App) -> Task<Option<String>> {
        Task::ready(None)
    }
}
