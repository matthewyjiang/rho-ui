//! The desktop app changes a bridge machine's address and its token, with its
//! settings in a file: whatever stops it, and whatever another app of the
//! same user changes meanwhile, a token goes only to an address it is for.

use std::{path::Path, sync::Arc};

use rho_ui_core::{fake_bridge::FakeBridge, BridgeAddress};

use super::bridge::{kept_address, paste_into, wait_connected};
use super::machines::inspect_machine;
use super::*;
use crate::key_watch::KeyWatch;

/// The token every bridge here takes, as one that moved with its machine.
const TOKEN: &str = "rho_daemon_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const DEVBOX: &str = "devbox";
/// What rho-ui before 0.31 kept devbox's token as, at whatever address.
const BEFORE: &str = "bridge-token/devbox";

/// What the apps of one user share.
struct Shared {
    folder: tempfile::TempDir,
    keychain: Keychain,
    remote: FakeDaemon,
}

impl Shared {
    /// devbox as rho-ui before 0.31 left it, and `N` bridges that reach it:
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
        }
        watch.assert_each_address_had_its_token();
        if watch.changes() <= refused {
            assert!(moved() && refused > 2, "{refused}");
            break;
        }
    }
}

/// A token alone is for where the machine is, so it can't be saved while the
/// machine is on its way to an address the user typed.
#[test]
fn a_token_waits_for_the_address_typed_before_it() {
    let (shared, [_first, typed]) = Shared::before();
    let mut ui = open("bridge-keys-wait", &shared.settings(), &shared.keychain);
    ui.click("machine-token-replace-devbox");
    let held = ui.cx.update(|cx| crate::machines::AppKeychain::hold(cx));
    type_address(&mut ui, &typed.address());
    paste_into(&mut ui, "machine-token-devbox", TOKEN);
    ui.wait_until("the token can't be saved", |window, _, _| {
        window.find("machine-token-save-devbox").disabled() == Some(true)
    });

    drop(held);
    ui.wait_until("it moves, and the token can be saved", |window, _, _| {
        shared.text().contains(typed.address().as_str())
            && window.find("machine-token-save-devbox").disabled() != Some(true)
    });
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
