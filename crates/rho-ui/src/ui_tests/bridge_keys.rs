//! The desktop app changes a bridge machine's address and its token, with its
//! settings in a file: whatever stops it, and whatever another app of the
//! same user changes meanwhile, a token goes only to an address it is for.

use std::{path::Path, sync::Arc};

use futures::FutureExt as _;
use rho_ui_core::{
    fake_bridge::{self, FakeBridge},
    fake_daemon::MeshMethods,
    BridgeAddress, KeychainError,
};

use super::bridge::{kept_address, paste_into, wait_connected};
use super::machines::inspect_machine;
use super::settings_stick::close_settings;
use super::*;
use crate::{
    key_watch::KeyWatch,
    machines::{AppKeychain, ClientId, MachineWork},
};

/// The token every bridge here takes, as one that moved with its machine.
pub(super) const TOKEN: &str =
    "rho_daemon_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
/// Another token, to tell the one saved from the one devbox had.
const OTHER: &str = "rho_daemon_ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
pub(super) const DEVBOX: &str = "devbox";
/// What rho-ui once kept devbox's token as, at whatever address.
const BEFORE: &str = "bridge-token/devbox";

/// What the apps of one user share.
pub(super) struct Shared {
    folder: tempfile::TempDir,
    pub(super) keychain: Keychain,
    pub(super) remote: FakeDaemon,
}

impl Shared {
    /// devbox as an older rho-ui left it, and `N` bridges that reach it:
    /// it is at the first.
    fn before<const N: usize>() -> (Self, [Arc<FakeBridge>; N]) {
        let remote = FakeDaemon::start(Script::default());
        let bridge = || Arc::new(FakeBridge::start(remote.socket(), TOKEN));
        let bridges = [(); N].map(|()| bridge());
        (Self::reaching(remote, &bridges), bridges)
    }

    /// As [`Self::before`], with one bridge, whose Rho can revoke a token.
    pub(super) fn revoking() -> (Self, Arc<FakeBridge>) {
        let remote = FakeDaemon::start(Script {
            mesh: MeshMethods::Served,
            ..Script::default()
        });
        let bridge = Arc::new(FakeBridge::set_up(&remote, TOKEN));
        (
            Self::reaching(remote, std::slice::from_ref(&bridge)),
            bridge,
        )
    }

    fn reaching(remote: FakeDaemon, bridges: &[Arc<FakeBridge>]) -> Self {
        let shared = Self {
            folder: tempfile::tempdir().expect("a folder"),
            keychain: Keychain::memory(),
            remote,
        };
        let listed = format!("machine.{DEVBOX}.bridge = {}\n", bridges[0].address());
        std::fs::write(shared.settings(), listed).expect("settings");
        let kept = shared.keychain.set(BEFORE, TOKEN);
        kept.expect("a memory keychain");
        shared
    }

    pub(super) fn settings(&self) -> std::path::PathBuf {
        self.folder.path().join("settings")
    }

    pub(super) fn text(&self) -> String {
        std::fs::read_to_string(self.settings()).expect("the settings file")
    }

    /// The token kept for devbox at `bridge`.
    pub(super) fn token(&self, bridge: &FakeBridge) -> Option<String> {
        let account = MachineId::remote(DEVBOX).token_account(&bridge.address());
        let keychain = self.keychain.in_another_process();
        keychain.token(&account).expect("a memory keychain")
    }
}

/// An app on `settings` and `keychain`, showing devbox, once connected.
pub(super) fn open(name: &'static str, settings: &Path, keychain: &Keychain) -> Harness {
    open_with(name, settings, keychain, Projects::default())
}

/// As [`open`], with `projects`.
pub(super) fn open_with(
    name: &'static str,
    settings: &Path,
    keychain: &Keychain,
    projects: Projects,
) -> Harness {
    let local = FakeDaemon::start(Script::default());
    // Else the page turns from the list to the graph as devbox connects, if
    // its Rho links machines, and devbox's settings move out of sight.
    let state = StateDb::in_memory();
    state.set(Key::MachinesView, "list");
    let mut ui = Harness::open_on(
        name,
        local.target(),
        Some(local),
        Machines {
            projects,
            settings: Settings::load_from(settings.to_owned()),
            keychain: TestKeychain(keychain.in_another_process()),
            window: Some(size(px(1200.), px(1500.))),
            ..Machines::default()
        },
        state,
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
pub(super) fn renew(ui: &mut Harness, bridge: &FakeBridge) {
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

/// A token being saved as Settings closes is saved, and the one before it
/// ended. If the machine is removed first, by another app or here, both are
/// ended, and the keychain keeps none.
#[test]
fn a_save_leaves_no_token_without_a_use() {
    #[derive(Clone, Copy, PartialEq)]
    enum Removed {
        No,
        ByAnother,
        Here,
    }
    for removed in [Removed::No, Removed::ByAnother, Removed::Here] {
        let (shared, bridge) = Shared::revoking();
        let mut ui = open("bridge-keys-ends", &shared.settings(), &shared.keychain);
        renew(&mut ui, &bridge);
        let had = shared.token(&bridge).expect("the first code's");

        let held = ui.cx.update(|cx| AppKeychain::hold(cx));
        ui.click("machine-token-replace-devbox");
        save_code(&mut ui, &bridge);
        ui.wait_until("the code is redeemed", |_, _, _| bridge.paired().len() == 2);
        match removed {
            Removed::No => close_settings(&mut ui),
            Removed::ByAnother => {
                close_settings(&mut ui);
                std::fs::write(shared.settings(), crate::settings::EMPTY).expect("settings");
            }
            Removed::Here => {
                // Its keychain has the new token by the time it is read.
                ui.settle();
                ui.click("remove-machine-devbox");
                ui.click("confirm-ok");
            }
        }
        drop(held);
        let kept = usize::from(removed == Removed::No);
        ui.wait_until("the tokens without a use ended", |_, _, _| {
            let token = shared.token(&bridge);
            bridge.devices().len() == 1 + kept
                && token.iter().count() == kept
                && token.is_none_or(|token| token != had && bridge.takes(&token))
        });
        assert!(bridge.devices().contains(&fake_bridge::DEVICE.to_owned()));
        assert!(!bridge.takes(&had));
        ui.wait_until("the change ends", |_, cx, _| !MachineWork::is_under_way(cx));
        ui.settle();
        let says = "127.0.0.1 still accepts its token";
        ui.act(|window, _| assert!(!labels(window).iter().any(|label| label == says)));
    }
}

/// Saves a one-time code of `bridge` in devbox's open token box.
fn save_code(ui: &mut Harness, bridge: &FakeBridge) {
    let code = bridge.pairing_code(bridge.address().as_str(), DEVBOX);
    paste_into(ui, "machine-token-devbox", &code);
    ui.click("machine-token-save-devbox");
}

/// While the keychain takes its time with a new token, a code for another
/// machine is used, and one for the same address is pasted into Add machine.
/// Neither ends the token being saved.
#[test]
fn a_token_being_saved_is_not_ended_by_another_code() {
    use super::{bridge::choose_reach, machines::open_add_machine};

    let (shared, bridge) = Shared::revoking();
    let mut ui = open("bridge-keys-both", &shared.settings(), &shared.keychain);
    let held = ui.cx.update(|cx| AppKeychain::hold(cx));
    ui.click("machine-token-replace-devbox");
    save_code(&mut ui, &bridge);
    ui.wait_until("the code is redeemed", |_, _, _| bridge.paired().len() == 1);

    let other = FakeDaemon::start(Script {
        mesh: MeshMethods::Served,
        ..Script::default()
    });
    let other = FakeBridge::set_up(&other, OTHER);
    open_add_machine(&mut ui);
    choose_reach(&mut ui, "Pairing code");
    let same = bridge.pairing_code(bridge.address().as_str(), DEVBOX);
    paste_into(&mut ui, "new-machine-paste", &same);
    ui.click("add-machine");
    ui.wait_until("it is on the list", |window, _, _| {
        is_visible(window, "new-machine-note")
    });
    let code = other.pairing_code(other.address().as_str(), "other");
    paste_into(&mut ui, "new-machine-paste", &code);
    ui.click("add-machine");
    ui.wait_until("the other code is redeemed", |_, _, _| {
        other.paired().len() == 1
    });
    ui.settle();
    drop(held);
    ui.wait_until("both are kept", |_, _, _| {
        shared.token(&bridge).is_some_and(|token| token != TOKEN) && shared.text().contains("other")
    });
    assert!(shared.token(&bridge).is_some_and(|it| bridge.takes(&it)));
    assert_eq!(bridge.devices().len(), 2);
    assert_eq!(other.devices().len(), 2);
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
/// and doesn't come back: whether it goes before it is there, as where its
/// token can't be ended, or waits for the keychain to say which one to end.
#[test]
fn a_machine_removed_as_it_moves_leaves_no_token() {
    for at_once in [true, false] {
        let (shared, [first, typed]) = Shared::before();
        if at_once {
            shared.remote.run_version("3.18.0");
        }
        let mut ui = open("bridge-keys-removed", &shared.settings(), &shared.keychain);
        let held = ui.cx.update(|cx| AppKeychain::hold(cx));
        type_address(&mut ui, &typed.address());
        ui.click("remove-machine-devbox");
        shot_dialog(&mut ui, "Remove", "remove");
        ui.click("confirm-ok");
        let gone = |_: &Window, _: &App, _: &RhoApp| !shared.text().contains(DEVBOX);
        if at_once {
            ui.wait_until("it is gone", gone);
        }
        drop(held);
        ui.wait_until("it is gone", gone);
        ui.settle();
        ui.wait_until("no token is left", |_, _, _| {
            shared.keychain.get(BEFORE) == Ok(None)
                && [&first, &typed].iter().all(|it| shared.token(it).is_none())
        });
        assert!(!shared.text().contains(DEVBOX));
    }
}

/// A machine that waits to be removed says so, and nothing about it can be
/// changed meanwhile.
#[test]
fn a_machine_says_that_it_is_being_removed() {
    let (shared, bridge) = Shared::revoking();
    let mut ui = open("bridge-keys-removing", &shared.settings(), &shared.keychain);
    let controls = ["remove-machine-devbox", "machine-token-replace-devbox"];
    let greyed = |window: &Window| controls.map(|id| window.find(id).disabled() == Some(true));
    ui.act(|window, _| assert_eq!(greyed(window), [false; 2]));
    let held = ui.cx.update(|cx| AppKeychain::hold(cx));
    ui.click("remove-machine-devbox");
    ui.click("confirm-ok");
    ui.settle();
    ui.shot("removing");
    ui.act(|window, _| {
        assert_eq!(greyed(window), [true; 2]);
        let remove = window.find("remove-machine-devbox");
        assert_eq!(remove.label(), Some("Removing 127.0.0.1…"));
    });
    paste_into(&mut ui, "machine-address-devbox", "ws://127.0.0.1:1");
    assert_shown(&mut ui, &bridge.address());
    drop(held);
    ui.wait_until("it is gone", |window, _, _| {
        !shared.text().contains(DEVBOX) && !is_visible(window, "remove-machine-devbox")
    });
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

/// Another app moves the machine, then removes it: an open one goes along to
/// the new address, and then says why the machine is gone.
#[test]
fn an_open_app_goes_along_with_what_another_does_to_its_machine() {
    let (shared, [first, moved]) = Shared::before();
    let (settings, keychain) = (shared.settings(), &shared.keychain);
    let mut one = open("bridge-keys-goes-along", &settings, keychain);
    one.cx.update(crate::settings::follow);
    let mut two = open("bridge-keys-changes-it", &settings, keychain);
    assert_eq!(kept_address(&mut one, DEVBOX), first.address().as_str());

    renew(&mut two, &moved);
    one.poll(
        WAIT,
        "the new address",
        |ui| {
            ui.settle();
            kept_address(ui, DEVBOX) == moved.address().as_str()
        },
        Harness::labels_seen,
    );
    wait_connected(&mut one, DEVBOX);

    two.click("remove-machine-devbox");
    two.click("confirm-ok");
    let title = "127.0.0.1 was removed elsewhere";
    one.poll(
        WAIT,
        title,
        |ui| {
            two.settle();
            ui.settle();
            let shown = |_, window: &mut Window, _: &mut App| {
                window.try_find_by_label(title).is_some()
                    && !is_visible(window, "machine-row-devbox")
            };
            ui.cx.update_window(ui.window, shown).expect("a window")
        },
        Harness::labels_seen,
    );
    one.shot("removed-elsewhere");
    two.settle();
    two.act(|window, _| {
        assert!(
            window.try_find_by_label(title).is_none(),
            "it did it itself"
        );
    });
}

/// With a slip in the machine's line of the settings file, which leaves it on
/// the app's list, a new token for its address is kept.
#[test]
fn a_slip_in_the_settings_file_costs_no_token() {
    let (shared, [bridge]) = Shared::before();
    let mut ui = open("bridge-keys-slip", &shared.settings(), &shared.keychain);
    let slip = format!("machine.{DEVBOX}.bridge = http://box\n");
    std::fs::write(shared.settings(), slip).expect("the settings");
    ui.click("machine-token-replace-devbox");
    save_code(&mut ui, &bridge);
    ui.wait_until("the save ends", |_, cx, _| {
        bridge.paired().len() == 1 && !MachineWork::is_under_way(cx)
    });
    let kept = shared.token(&bridge).expect("a token");
    assert!(kept != TOKEN && bridge.takes(&kept));
}

/// While a code's token is being saved, another app puts a machine over ssh in
/// the place of the one it is for: the token is ended, and kept nowhere.
#[test]
fn a_token_for_a_machine_now_over_ssh_is_ended() {
    let (shared, bridge) = Shared::revoking();
    let mut ui = open("bridge-keys-ssh", &shared.settings(), &shared.keychain);
    ui.click("machine-token-replace-devbox");
    let held = ui.cx.update(|cx| AppKeychain::hold(cx));
    save_code(&mut ui, &bridge);
    ui.wait_until("the code redeemed", |_, _, _| bridge.devices().len() == 2);
    std::fs::write(shared.settings(), "machine.devbox.ssh = devbox\n").expect("the settings");
    drop(held);
    ui.wait_until("the token ended", |_, cx, _| {
        bridge.devices().len() == 1 && !MachineWork::is_under_way(cx)
    });
    assert_eq!(shared.token(&bridge), None);
}

/// While the keychain copies the token for an address the user typed, another
/// app moves the machine with a new one: it stays there, with that token.
#[test]
fn a_move_that_crosses_another_apps_leaves_that_ones_token() {
    let (shared, [_first, typed, moved]) = Shared::before();
    let settings = shared.settings();
    let mut one = open("bridge-keys-crossed", &settings, &shared.keychain);
    let mut two = open("bridge-keys-crosses", &settings, &shared.keychain);
    let held = one.cx.update(|cx| AppKeychain::hold(cx));
    type_address(&mut one, &typed.address());
    renew(&mut two, &moved);
    two.wait_until("moved", |_, cx, _| {
        shared.text().contains(moved.address().as_str()) && !MachineWork::is_under_way(cx)
    });
    let kept = shared.token(&moved);
    assert!(kept.is_some());
    let text = shared.text();
    one.cx.update(|cx| Settings::take_linked(&text, cx));
    drop(held);
    wait_connected(&mut one, DEVBOX);
    one.wait_until("the copy goes", |_, _, _| shared.token(&typed).is_none());
    assert_eq!(kept_address(&mut one, DEVBOX), moved.address().as_str());
    assert_eq!(shared.token(&moved), kept);
}

/// Removed in an app with an old list, a machine that another app has moved
/// leaves no token: neither the moved one's nor, there, this app's own.
#[test]
fn a_removal_with_an_old_list_ends_the_token_where_the_machine_is() {
    let (shared, first) = Shared::revoking();
    let (settings, keychain) = (shared.settings(), &shared.keychain);
    let mut one = open("bridge-keys-old-list", &settings, keychain);
    let mut two = open("bridge-keys-moves-it", &settings, keychain);
    // Both are this install's.
    let client = StateDb::in_memory();
    for ui in [&mut one, &mut two] {
        ui.cx.update(|cx| cx.set_global(ClientId::load(&client)));
    }
    let moved = FakeBridge::set_up(&shared.remote, TOKEN);
    renew(&mut two, &moved);
    assert!(shared.token(&moved).is_some());
    assert_eq!(moved.devices().len(), 2);

    one.click("remove-machine-devbox");
    one.click("confirm-ok");
    one.wait_until("no token is left", |_, _, _| {
        !shared.text().contains(DEVBOX)
            && [&*first, &moved]
                .iter()
                .all(|it| shared.token(it).is_none())
    });
    assert_eq!(moved.devices(), [fake_bridge::DEVICE], "ended there");
}

/// A code's token that the keychain refused is held for a retry, and ended
/// once another code is used, or the machine is removed.
#[test]
fn a_token_the_keychain_refused_is_ended_without_a_retry() {
    for removed in [false, true] {
        let (shared, bridge) = Shared::revoking();
        let mut ui = open("bridge-keys-held", &shared.settings(), &shared.keychain);
        ui.click("machine-token-replace-devbox");
        shared.keychain.fail_with(Some(KeychainError::Locked));
        save_code(&mut ui, &bridge);
        ui.wait_until("the keychain refuses it", |window, _, _| {
            bridge.paired().len() == 1 && !save_waits(window)
        });
        assert_eq!(bridge.devices().len(), 2, "held for a retry");
        shared.keychain.fail_with(None);
        if removed {
            ui.click("remove-machine-devbox");
            ui.click("confirm-ok");
        } else {
            save_code(&mut ui, &bridge);
        }
        let left = if removed { 1 } else { 2 };
        ui.wait_until("the held token ended", |_, _, _| {
            bridge.paired().len() == 2 - usize::from(removed) && bridge.devices().len() == left
        });
        if !removed {
            wait_connected(&mut ui, DEVBOX);
            assert!(shared.token(&bridge).is_some_and(|it| bridge.takes(&it)));
        }
    }
}
