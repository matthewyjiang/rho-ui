//! The desktop app changes a bridge machine's address and its token, with its
//! settings in a file: whatever stops it, and whatever another app of the
//! same user changes meanwhile, a token goes only to an address it is for.

use std::{path::Path, sync::Arc};

use futures::FutureExt as _;
use rho_ui_core::{fake_bridge::FakeBridge, BridgeAddress};

use super::bridge::{kept_address, paste_into, wait_connected};
use super::machines::inspect_machine;
use super::settings_stick::close_settings;
use super::*;
use crate::{key_watch::KeyWatch, machines::AppKeychain};

/// The token every bridge here takes, as one that moved with its machine.
const TOKEN: &str = "rho_daemon_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
/// Another token, to tell the one saved from the one devbox had.
const OTHER: &str = "rho_daemon_ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
const DEVBOX: &str = "devbox";
/// What rho-ui once kept devbox's token as, at whatever address.
const BEFORE: &str = "bridge-token/devbox";

/// What the apps of one user share.
struct Shared {
    folder: tempfile::TempDir,
    keychain: Keychain,
    remote: FakeDaemon,
}

impl Shared {
    /// devbox as an older rho-ui left it, and `N` bridges that reach it:
    /// it is at the first.
    fn before<const N: usize>() -> (Self, [Arc<FakeBridge>; N]) {
        let shared = Self {
            folder: tempfile::tempdir().expect("a folder"),
            keychain: Keychain::memory(),
            remote: FakeDaemon::start(Script::default()),
        };
        let bridge = || Arc::new(FakeBridge::start(shared.remote.socket(), TOKEN));
        let bridges = [(); N].map(|()| bridge());
        let listed = format!("machine.{DEVBOX}.bridge = {}\n", bridges[0].address());
        std::fs::write(shared.settings(), listed).expect("settings");
        let kept = shared.keychain.set(BEFORE, TOKEN);
        kept.expect("a memory keychain");
        (shared, bridges)
    }

    fn settings(&self) -> std::path::PathBuf {
        self.folder.path().join("settings")
    }

    fn text(&self) -> String {
        std::fs::read_to_string(self.settings()).expect("the settings file")
    }

    /// The token kept for devbox at `bridge`.
    fn token(&self, bridge: &FakeBridge) -> Option<String> {
        let account = MachineId::remote(DEVBOX).token_account(&bridge.address());
        let keychain = self.keychain.in_another_process();
        keychain.token(&account).expect("a memory keychain")
    }
}

/// An app on `settings` and `keychain`, showing devbox, once connected.
fn open(name: &'static str, settings: &Path, keychain: &Keychain) -> Harness {
    let local = FakeDaemon::start(Script::default());
    let mut ui = Harness::open_with(
        name,
        local.target(),
        Some(local),
        Machines {
            settings: Settings::load_from(settings.to_owned()),
            keychain: TestKeychain(keychain.in_another_process()),
            window: Some(size(px(1200.), px(1500.))),
            ..Machines::default()
        },
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    inspect_machine(&mut ui, DEVBOX);
    wait_connected(&mut ui, DEVBOX);
    ui
}

fn type_address(ui: &mut Harness, address: &BridgeAddress) {
    paste_into(ui, "machine-address-devbox", address.as_str());
    ui.act(|window, cx| window.press("enter", cx));
}

/// Pastes a one-time code of `bridge` for devbox and saves it.
fn renew(ui: &mut Harness, bridge: &FakeBridge) {
    let code = bridge.pairing_code(bridge.address().as_str(), DEVBOX);
    ui.click("machine-token-replace-devbox");
    paste_into(ui, "machine-token-devbox", &code);
    ui.click("machine-token-save-devbox");
    wait_connected(ui, DEVBOX);
}

/// A machine kept by an older rho-ui connects as before. It takes its token
/// along to an address the user types, and gets one of its own with a code
/// for another. The tokens before go, and at no moment does an address lack
/// a token of its own.
#[test]
fn a_machine_moves_with_a_token_for_its_address() {
    let (shared, [first, typed, paired]) = Shared::before();
    let (settings, keychain) = (shared.settings(), &shared.keychain);
    let mut ui = open("bridge-keys-move", &settings, keychain);
    assert_eq!(
        keychain.get(BEFORE),
        Ok(Some(TOKEN.to_owned())),
        "as it was"
    );

    let watch = KeyWatch::start(&settings, keychain, &[&first, &typed, &paired], None);
    type_address(&mut ui, &typed.address());
    ui.wait_until("it moves", |_, _, _| {
        shared.text().contains(typed.address().as_str())
    });
    wait_connected(&mut ui, DEVBOX);
    assert_eq!(shared.token(&typed).as_deref(), Some(TOKEN));

    renew(&mut ui, &paired);
    assert!(shared.text().contains(paired.address().as_str()));
    assert!(shared.token(&paired).is_some_and(|token| token != TOKEN));
    watch.assert_each_address_had_its_token();
    ui.wait_until("the tokens before go", |_, _, _| {
        [&first, &typed].iter().all(|it| shared.token(it).is_none())
    });
    assert_eq!(keychain.get(BEFORE), Ok(None));
}

/// A keychain that refuses any change on the way to an address the user
/// types leaves the machine where it is, and the field says why, or has it
/// moved. Its address has its token either way.
#[test]
fn a_refused_change_leaves_the_machine_where_it_is() {
    for refused in 0.. {
        let (shared, [first, typed]) = Shared::before();
        let settings = shared.settings();
        let mut ui = open("bridge-keys-refused", &settings, &shared.keychain);
        let watch = KeyWatch::start(
            &settings,
            &shared.keychain,
            &[&first, &typed],
            Some(refused),
        );
        type_address(&mut ui, &typed.address());
        let there = typed.address().to_string();
        let moved = || shared.text().contains(&there);
        let says = "The keychain is locked.";
        ui.wait_until("it moves or says why not", |window, _, _| {
            let note = window.try_find("machine-address-note-devbox");
            moved() || note.is_some_and(|note| note.label() == Some(says))
        });
        if moved() {
            wait_connected(&mut ui, DEVBOX);
        } else {
            ui.shot("stays");
            assert_eq!(kept_address(&mut ui, DEVBOX), first.address().as_str());
            // With the address the note is about, whatever else changes.
            change_another_setting(&mut ui);
            assert_shown(&mut ui, &typed.address());
        }
        watch.assert_each_address_had_its_token();
        if watch.changes() <= refused {
            assert!(moved() && refused > 2, "{refused}");
            break;
        }
    }
}

/// Whether the user can't save a token for devbox.
fn save_waits(window: &Window) -> bool {
    window.find("machine-token-save-devbox").disabled() == Some(true)
}

fn change_another_setting(ui: &mut Harness) {
    ui.cx.update(|cx| {
        crate::settings::update(cx, |settings| {
            let machine = settings.machine_mut(DEVBOX).expect("it is listed");
            machine.clone_folder = "/code".to_owned();
        });
    });
    ui.settle();
}

/// Asserts that the address field shows `address`.
fn assert_shown(ui: &mut Harness, address: &BridgeAddress) {
    ui.settle();
    ui.act(|window, _| {
        let field = window.find("machine-address-devbox");
        assert_eq!(field.value(), Some(address.as_str()));
    });
}

/// Until the keychain has the token for an address the user typed, that move
/// can be neither taken back nor crossed by a new code for the same address,
/// so nothing deletes the token there. The code is good once the machine has
/// moved, and the address waits for it in turn.
#[test]
fn an_address_and_a_token_change_one_after_the_other() {
    let (shared, [first, typed]) = Shared::before();
    let mut ui = open("bridge-keys-wait", &shared.settings(), &shared.keychain);
    ui.click("machine-token-replace-devbox");
    let held = ui.cx.update(|cx| AppKeychain::hold(cx));
    type_address(&mut ui, &typed.address());
    type_address(&mut ui, &first.address());
    let code = typed.pairing_code(typed.address().as_str(), DEVBOX);
    paste_into(&mut ui, "machine-token-devbox", &code);
    ui.act(|window, cx| window.press("enter", cx));
    assert_shown(&mut ui, &typed.address());
    ui.shot("moving");
    ui.act(|window, _| assert!(save_waits(window)));
    assert!(typed.paired().is_empty(), "the code isn't spent");
    drop(held);
    ui.wait_until("it moves", |window, _, _| {
        shared.text().contains(typed.address().as_str()) && !save_waits(window)
    });
    assert_eq!(shared.token(&typed).as_deref(), Some(TOKEN));

    let held = ui.cx.update(|cx| AppKeychain::hold(cx));
    ui.click("machine-token-save-devbox");
    ui.wait_until("the code is redeemed", |window, _, _| {
        !typed.paired().is_empty() && save_waits(window)
    });
    type_address(&mut ui, &first.address());
    assert_shown(&mut ui, &typed.address());
    drop(held);
    wait_connected(&mut ui, DEVBOX);
    assert!(shared.token(&typed).is_some_and(|token| token != TOKEN));
}

/// A machine goes where the user typed though another setting changes, or
/// Settings closes, before the keychain has its token for there.
#[test]
fn a_move_goes_on_whatever_else_changes() {
    let (shared, [_first, typed]) = Shared::before();
    let mut ui = open("bridge-keys-goes-on", &shared.settings(), &shared.keychain);
    let held = ui.cx.update(|cx| AppKeychain::hold(cx));
    type_address(&mut ui, &typed.address());
    change_another_setting(&mut ui);
    assert_shown(&mut ui, &typed.address());
    close_settings(&mut ui);
    drop(held);
    ui.wait_until("it moves", |_, _, _| {
        shared.text().contains(typed.address().as_str())
    });
    assert_eq!(shared.token(&typed).as_deref(), Some(TOKEN));
}

/// A machine removed on its way to an address the user typed leaves no token,
/// and doesn't come back.
#[test]
fn a_machine_removed_as_it_moves_leaves_no_token() {
    let (shared, [first, typed]) = Shared::before();
    let mut ui = open("bridge-keys-removed", &shared.settings(), &shared.keychain);
    let held = ui.cx.update(|cx| AppKeychain::hold(cx));
    type_address(&mut ui, &typed.address());
    ui.click("remove-machine-devbox");
    shot_dialog(&mut ui, "Remove", "remove");
    ui.click("confirm-ok");
    ui.wait_until("it is gone", |_, _, _| !shared.text().contains(DEVBOX));
    drop(held);
    ui.settle();
    ui.wait_until("no token is left", |_, _, _| {
        shared.keychain.get(BEFORE) == Ok(None)
            && [&first, &typed].iter().all(|it| shared.token(it).is_none())
    });
    assert!(!shared.text().contains(DEVBOX));
}

/// A token alone, saved after the keychain refused the move to the address
/// the user typed, is for that address, which the field still shows. A code
/// for where the machine is keeps it there, and the field says so.
#[test]
fn a_token_saved_after_a_refused_move_is_for_the_address_shown() {
    for alone in [true, false] {
        let (shared, [first, typed]) = Shared::before();
        let settings = shared.settings();
        let mut ui = open("bridge-keys-alone", &settings, &shared.keychain);
        let bridges = [&first, &typed];
        let _watch = KeyWatch::start(&settings, &shared.keychain, &bridges, Some(0));
        type_address(&mut ui, &typed.address());
        ui.wait_until("the move is refused", |window, _, _| {
            window.try_find("machine-address-note-devbox").is_some()
        });
        if alone {
            ui.click("machine-token-replace-devbox");
            paste_into(&mut ui, "machine-token-devbox", TOKEN);
            ui.click("machine-token-save-devbox");
            wait_connected(&mut ui, DEVBOX);
        } else {
            renew(&mut ui, &first);
        }
        let (at, other) = if alone {
            (&typed, &first)
        } else {
            (&first, &typed)
        };
        assert_shown(&mut ui, &at.address());
        assert_eq!(kept_address(&mut ui, DEVBOX), at.address().as_str());
        assert!(shared.token(at).is_some_and(|token| at.takes(&token)));
        assert_eq!(shared.token(other), None);
    }
}

/// A token alone is for the address shown, so while the field holds none it
/// can't be saved, by Enter neither. A code names its own address.
#[test]
fn a_token_alone_waits_for_an_address() {
    let (shared, [first, paired]) = Shared::before();
    let mut ui = open("bridge-keys-slip", &shared.settings(), &shared.keychain);
    ui.click("machine-token-replace-devbox");
    paste_into(&mut ui, "machine-token-devbox", OTHER);
    ui.act(|window, _| assert!(!save_waits(window)));
    paste_into(&mut ui, "machine-address-devbox", "http://127.0.0.1:8766");
    ui.settle();
    ui.shot("waits");
    ui.act(|window, _| assert!(save_waits(window), "before the field is left"));
    change_another_setting(&mut ui);
    ui.act(|window, _| assert!(save_waits(window), "the slip stays"));
    ui.click("machine-token-devbox");
    ui.act(|window, cx| window.press("enter", cx));
    ui.settle();
    assert_eq!(shared.token(&first).as_deref(), Some(TOKEN));

    let code = paired.pairing_code(paired.address().as_str(), DEVBOX);
    paste_into(&mut ui, "machine-token-devbox", &code);
    ui.click("machine-token-save-devbox");
    wait_connected(&mut ui, DEVBOX);
    assert_shown(&mut ui, &paired.address());
    ui.act(|window, _| {
        assert!(window.try_find("machine-address-note-devbox").is_none());
    });
}

/// Save goes by the address in the field though the user hasn't left it, as a
/// click on a button doesn't take the keyboard from it.
#[test]
fn a_token_alone_is_for_an_address_just_typed() {
    let (shared, [first, typed]) = Shared::before();
    let mut ui = open("bridge-keys-typed", &shared.settings(), &shared.keychain);
    ui.click("machine-token-replace-devbox");
    paste_into(&mut ui, "machine-token-devbox", OTHER);
    let address = typed.address();
    paste_into(&mut ui, "machine-address-devbox", address.as_str());
    change_another_setting(&mut ui);
    ui.click("machine-token-save-devbox");
    ui.wait_until("it moves", |_, _, _| {
        shared.text().contains(address.as_str()) && shared.token(&first).is_none()
    });
    assert_eq!(shared.token(&typed).as_deref(), Some(OTHER));
}

/// A keychain call given up as it waits, as when Settings closes, doesn't let
/// a later one overtake the one still running, such as a delete.
#[test]
fn a_dropped_keychain_call_lets_none_overtake() {
    let mut ui = Harness::start("bridge-keys-order", Script::default());
    let running = ui.cx.update(|cx| AppKeychain::hold(cx));
    let given_up = ui.cx.update(|cx| AppKeychain::run(cx, |_| ()));
    drop(given_up);
    let mut later = ui.cx.update(|cx| AppKeychain::run(cx, |_| ()));
    ui.settle();
    assert_eq!((&mut later).now_or_never(), None);
    drop(running);
    ui.settle();
    assert_eq!(later.now_or_never(), Some(()));
}

/// An app has the list as it was when it started. Another moves the machine
/// with a new code, and the first then renews its token at the old address:
/// the settings keep the address and the token of the one that moved it.
#[test]
fn an_app_with_an_old_list_gives_no_address_anothers_token() {
    let (shared, [first, moved]) = Shared::before();
    let (settings, keychain) = (shared.settings(), &shared.keychain);
    let mut one = open("bridge-keys-one", &settings, keychain);
    let mut two = open("bridge-keys-two", &settings, keychain);
    let watch = KeyWatch::start(&settings, keychain, &[&first, &moved], None);
    renew(&mut two, &moved);
    let kept = shared.token(&moved);

    renew(&mut one, &first);
    assert_eq!(kept_address(&mut one, DEVBOX), first.address().as_str());
    assert!(shared.text().contains(moved.address().as_str()));
    assert_eq!(shared.token(&moved), kept);
    watch.assert_each_address_had_its_token();
}
