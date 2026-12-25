//! Settings → Machines for a machine reached over its daemon's WebSocket
//! bridge (`settings_view/machines.rs`): adding one by its pairing string,
//! or by a token and address for a bridge run by hand, keeps its token in
//! the keychain, never in the settings, and each refusal shows where the
//! user fixes it. A fake bridge relays to a fake daemon.

use rho_ui_core::{
    fake_bridge::{self, FakeBridge},
    fake_daemon::{ConfiguredMethods, FakeCheck, FakeUpdate, MeshMethods},
    BridgeAddress, BridgeRefusal, KeychainError,
};

use super::add_setup::leave_setup;
use super::machines::{inspect_machine, open_add_machine};
use super::updates::offer_app_update;
use super::*;
use crate::{machines::Reach, web_gaps::Gap};

const TOKEN: &str = "rho_daemon_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
/// The ID a machine added at the fake bridge's address by a token alone
/// gets: its host.
const ADDED: &str = "127.0.0.1";
/// The ID of the bridge machine the settings list.
const DEVBOX: &str = "devbox";

/// The app, with a workstation reached over ssh (a fake daemon's socket in
/// its place) and `bridged` machines, which reach `bridge`'s fake daemon,
/// `remote`, on the Machines page.
struct Rig {
    ui: Harness,
    bridge: FakeBridge,
    keychain: Keychain,
    remote: FakeDaemon,
}

/// A fake daemon serving `host` calls, as a remote machine's.
fn remote(host: HostMethods) -> FakeDaemon {
    FakeDaemon::start(Script {
        host,
        ..Script::default()
    })
}

/// What [`open`] shows in the Machines page's inspector.
#[derive(Clone, Copy)]
enum Opens {
    AddForm,
    /// devbox, once element `.0` shows.
    Devbox(&'static str),
}

fn open(
    name: &'static str,
    bridged: impl FnOnce(&FakeBridge) -> Vec<RemoteMachine>,
    keychain: Keychain,
    opens: Opens,
    remote: FakeDaemon,
) -> Rig {
    let local = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let bridge = FakeBridge::set_up(&remote, TOKEN);
    let mut settings = Settings::default();
    settings.machines = std::iter::once(RemoteMachine::new("workstation"))
        .chain(bridged(&bridge))
        .collect();
    let mut ui = Harness::open_with(
        name,
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("workstation".to_owned(), remote_socket)],
            keychain: TestKeychain(keychain.clone()),
            // The mockups' size, so the shots compare.
            window: Some(size(px(1200.), px(1500.))),
            ..Machines::default()
        },
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    match opens {
        Opens::AddForm => open_add_machine(&mut ui),
        Opens::Devbox(shown) => {
            inspect_machine(&mut ui, DEVBOX);
            ui.wait_until(shown, |window, _, _| is_visible(window, shown));
        }
    }
    Rig {
        ui,
        bridge,
        keychain,
        remote,
    }
}

/// The token `keychain` keeps for machine `id` at `address`.
fn token(keychain: &Keychain, id: &str, address: &BridgeAddress) -> Option<String> {
    let account = MachineId::remote(id).token_account(address);
    keychain.token(&account).expect("a memory keychain")
}

/// A keychain that keeps `token` for devbox, for whatever address, as
/// rho-ui once did.
fn keychain_with(token: &str) -> Keychain {
    let keychain = Keychain::memory();
    keychain
        .set(&format!("bridge-token/{DEVBOX}"), token)
        .expect("a memory keychain");
    keychain
}

/// devbox, reached over its bridge at `address`.
fn devbox(address: BridgeAddress) -> Vec<RemoteMachine> {
    vec![RemoteMachine {
        label: DEVBOX.to_owned(),
        ..RemoteMachine::bridge(MachineId::remote(DEVBOX), address, Vec::new())
    }]
}

/// Chooses what Add machine reaches the machine over, `label`: its radio,
/// not a machine's "Reached over" row of the same words.
pub(super) fn choose_reach(ui: &mut Harness, label: &str) {
    let center = ui
        .cx
        .update_window(ui.window, |_, window, _| {
            window
                .within("add-machine-reach")
                .find_by_label(label)
                .bounds()
                .center()
        })
        .expect("window is open");
    ui.act(|window, cx| {
        window.pointer_down(center, MouseButton::Left, cx);
        window.pointer_up(center, MouseButton::Left, cx);
    });
}

/// Pastes `text` into the field `id`, as from the clipboard.
pub(super) fn paste_into(ui: &mut Harness, id: &'static str, text: &str) {
    ui.click(id);
    paste_over(ui, text);
}

/// Pastes `text` over what the field with the keyboard holds.
pub(super) fn paste_over(ui: &mut Harness, text: &str) {
    let text = text.to_owned();
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
        window.press("secondary-v", cx);
    });
}

/// The pairing string of the fake bridge at `address`, on devbox.
fn pairing(address: &BridgeAddress) -> String {
    FakeBridge::pairing(address.as_str(), TOKEN, DEVBOX)
}

/// Waits until machine `id` is connected and its token row is In the
/// keychain.
pub(super) fn wait_connected(ui: &mut Harness, id: &str) {
    let there = MachineId::remote(id);
    let replace = SharedString::from(format!("machine-token-replace-{id}"));
    ui.wait_until("the bridge machine connected", |window, cx, app| {
        matches!(
            app.machine_status(&there, cx),
            Some(MachineStatus::Ready { .. })
        ) && is_visible(window, replace.clone())
    });
}

/// The address machine `id` is reached at, as the settings keep it.
pub(super) fn kept_address(ui: &mut Harness, id: &str) -> String {
    ui.cx.update(|cx| {
        let settings = cx.global::<Settings>();
        let machine = settings.machine(id).expect("the machine");
        let Reach::Bridge { address, .. } = &machine.reach else {
            panic!("a bridge machine: {:?}", machine.reach);
        };
        address.as_str().to_owned()
    })
}

/// Added by its pairing string, a machine takes the name and address it
/// carries and connects with its token, which the keychain now keeps, the
/// settings never hold, and the page never shows again. Removing it takes
/// the token from the keychain.
#[test]
fn a_bridge_machine_is_added_by_its_pairing_string_and_leaves_with_its_token() {
    let Rig {
        mut ui,
        bridge,
        keychain,
        remote: _remote,
    } = open(
        "bridge-add",
        |_| Vec::new(),
        Keychain::memory(),
        Opens::AddForm,
        remote(HostMethods::Served),
    );
    choose_reach(&mut ui, "Pairing code");
    let wrong = TOKEN.replace('0', "f");
    let refused = FakeBridge::pairing(&bridge.address().to_string(), &wrong, DEVBOX);
    paste_into(&mut ui, "new-machine-paste", &refused);
    ui.click("add-machine");
    ui.wait_until("a refused token stays out of settings", |window, _, _| {
        is_visible(window, "new-machine-note")
    });
    assert_eq!(token(&keychain, DEVBOX, &bridge.address()), None);
    ui.cx
        .update(|cx| assert!(cx.global::<Settings>().machine(DEVBOX).is_none()));
    paste_into(&mut ui, "new-machine-paste", &pairing(&bridge.address()));
    let address = bridge.address().to_string();
    ui.act(|window, _| {
        let paired = window.find("new-machine-paired");
        assert_eq!(paired.label(), Some(format!("devbox, {address}").as_str()));
    });
    ui.shot("form");

    ui.click("add-machine");
    leave_setup(&mut ui);
    wait_connected(&mut ui, DEVBOX);
    assert_eq!(
        token(&keychain, DEVBOX, &bridge.address()).as_deref(),
        Some(TOKEN)
    );
    assert_eq!(kept_address(&mut ui, DEVBOX), address);
    ui.cx.update(|cx| {
        let machine = cx.global::<Settings>().machine(DEVBOX).cloned();
        assert_eq!(
            machine.map(|machine| machine.label),
            Some(DEVBOX.to_owned())
        );
    });
    ui.act(|window, _| {
        let reached = window.find("machine-reached-devbox");
        assert_eq!(reached.label(), Some("WebSocket bridge"));
        assert!(
            window.try_find("machine-token-devbox").is_none(),
            "the token box stays shut"
        );
        assert!(
            window.try_find("new-machine-paired").is_none(),
            "the form empties"
        );
    });
    // It serves host calls, as rho 3.11's does: the page says nothing of rho.
    ui.shot("peer");

    ui.click("remove-machine-devbox");
    shot_dialog(&mut ui, "Remove", "peer-remove");
    ui.click("confirm-ok");
    ui.wait_until("the machine gone", |window, _, _| {
        !is_visible(window, "remove-machine-devbox")
    });
    ui.wait_until("the token gone from the keychain", |_, _, _| {
        token(&keychain, DEVBOX, &bridge.address()).is_none()
    });
    // Another app may hold it too.
    ui.wait_until("that the token stays there", |window, _, _| {
        is_visible(window, "notice-words")
    });
    assert_eq!(bridge.devices(), [fake_bridge::DEVICE]);
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("stays");
}

/// The token a code got is ended there once a new one opens the machine, and
/// as the machine is removed. No other device's is.
#[test]
fn a_token_of_this_devices_own_is_ended_as_it_goes() {
    let Rig {
        mut ui,
        bridge,
        keychain,
        remote: _remote,
    } = open(
        "bridge-end-token",
        |_| Vec::new(),
        Keychain::memory(),
        Opens::AddForm,
        FakeDaemon::start(Script {
            mesh: MeshMethods::Served,
            ..Script::default()
        }),
    );
    // Its daemon is devbox's.
    ui.cx.update(|cx| {
        crate::settings::update(cx, |settings| settings.machines.clear());
    });
    ui.wait_until("the workstation gone", |_, cx, _| {
        let workstation = MachineId::remote("workstation");
        crate::machines::KnownDaemons::of(&workstation, cx).is_none()
    });
    let code = || bridge.pairing_code(bridge.address().as_str(), DEVBOX);
    choose_reach(&mut ui, "Pairing code");
    paste_into(&mut ui, "new-machine-paste", &code());
    ui.click("add-machine");
    leave_setup(&mut ui);
    // Beside the list, its settings need no scrolling to.
    ui.click("machines-view-list");
    wait_connected(&mut ui, DEVBOX);
    let added = bridge.devices();
    assert_eq!(added.len(), 2, "{added:?}");

    ui.click("machine-token-replace-devbox");
    paste_into(&mut ui, "machine-token-devbox", &code());
    ui.click("machine-token-save-devbox");
    ui.wait_until("the old token ended", |_, _, _| {
        bridge.paired().len() == 2 && bridge.devices().len() == 2
    });
    assert_ne!(bridge.devices(), added, "the new one stays");
    wait_connected(&mut ui, DEVBOX);

    ui.click("remove-machine-devbox");
    ui.click("confirm-ok");
    ui.wait_until("the machine and its token gone", |window, _, _| {
        !is_visible(window, "remove-machine-devbox")
            && token(&keychain, DEVBOX, &bridge.address()).is_none()
    });
    assert_eq!(bridge.devices(), [fake_bridge::DEVICE]);
    ui.settle();
    ui.act(|window, _| assert!(!is_visible(window, "notice-words")));
}

/// Where Rho there is too old to say whose the token is, the person hears
/// that it stays before they remove the machine, and not again.
#[test]
fn a_token_that_will_stay_is_said_before_the_removal() {
    let older = remote(HostMethods::Served);
    older.run_version("3.18.0");
    let Rig {
        mut ui,
        bridge,
        keychain,
        remote: _remote,
    } = open(
        "bridge-token-stays",
        |bridge| devbox(bridge.address()),
        keychain_with(TOKEN),
        Opens::Devbox("machine-token-replace-devbox"),
        older,
    );
    wait_connected(&mut ui, DEVBOX);
    let connections = bridge.connections();
    ui.click("remove-machine-devbox");
    shot_dialog(&mut ui, "Remove", "asks");
    ui.click("confirm-ok");
    ui.wait_until("the token gone from the keychain", |_, _, _| {
        token(&keychain, DEVBOX, &bridge.address()).is_none()
    });
    ui.settle();
    ui.act(|window, _| assert!(!is_visible(window, "notice-words")));
    assert_eq!(bridge.connections(), connections, "it wasn't tried");
}

/// The bridge and the configured SSH host reach the same daemon. Its
/// second address must not get another entry or a token in the keychain,
/// nor leave the one its code got behind there.
#[test]
fn a_bridge_cant_add_the_same_machine_again() {
    let remote = FakeDaemon::start(Script {
        mesh: MeshMethods::Served,
        ..Script::default()
    });
    let id = remote.daemon_id();
    let Rig {
        mut ui,
        bridge,
        keychain,
        remote: _remote,
    } = open(
        "bridge-duplicate",
        |_| Vec::new(),
        Keychain::memory(),
        Opens::AddForm,
        remote,
    );
    ui.wait_until("the SSH machine identified itself", |_, cx, _| {
        crate::machines::KnownDaemons::of(&MachineId::remote("workstation"), cx).as_ref()
            == Some(&id)
    });
    choose_reach(&mut ui, "Pairing code");
    let code = bridge.pairing_code(bridge.address().as_str(), DEVBOX);
    paste_into(&mut ui, "new-machine-paste", &code);
    ui.click("add-machine");
    ui.wait_until("duplicate machine", |window, _, _| {
        is_visible(window, "new-machine-note")
    });
    ui.cx
        .update(|cx| assert_eq!(cx.global::<Settings>().machines.len(), 1));
    assert_eq!(token(&keychain, DEVBOX, &bridge.address()), None);
    assert_eq!(bridge.paired().len(), 1);
    assert_eq!(bridge.devices(), [fake_bridge::DEVICE]);
    ui.shot("duplicate");
}

/// A pairing string of a one-time code (rho 3.12) is redeemed on the
/// bridge for a token of this device's own, by its hostname, and the
/// machine added with that token. A code the bridge refuses says why under
/// the form and adds nothing. A token the keychain didn't keep is kept on
/// the next Add, without redeeming the spent code again.
#[test]
fn a_one_time_code_pairs_this_device_with_a_token_of_its_own() {
    let Rig {
        mut ui,
        bridge,
        keychain,
        remote: _remote,
    } = open(
        "bridge-code",
        |_| Vec::new(),
        Keychain::memory(),
        Opens::AddForm,
        remote(HostMethods::Served),
    );
    let at = bridge.address().to_string();
    let note_says = |ui: &mut Harness, what: &'static str, says: &'static str| {
        ui.wait_until(what, move |window, _, _| {
            window
                .try_find("new-machine-note")
                .is_some_and(|note| note.label() == Some(says))
        });
    };
    choose_reach(&mut ui, "Pairing code");
    let expired = bridge.pairing_code(&at, DEVBOX);
    bridge.expire_codes();
    paste_into(&mut ui, "new-machine-paste", &expired);
    ui.act(|window, _| {
        let paired = window.find("new-machine-paired");
        assert_eq!(paired.label(), Some(format!("devbox, {at}").as_str()));
    });
    ui.shot("form");
    ui.click("add-machine");
    note_says(&mut ui, "the expired code", "Pairing code expired");
    ui.cx.update(|cx| {
        assert!(cx.global::<Settings>().machine(DEVBOX).is_none());
    });
    ui.shot("expired");

    keychain.fail_with(Some(KeychainError::Locked));
    paste_into(
        &mut ui,
        "new-machine-paste",
        &bridge.pairing_code(&at, DEVBOX),
    );
    ui.click("add-machine");
    note_says(&mut ui, "the locked keychain", "The keychain is locked.");
    keychain.fail_with(None);
    ui.click("add-machine");
    leave_setup(&mut ui);
    wait_connected(&mut ui, DEVBOX);
    let hostname = gethostname::gethostname().to_string_lossy().into_owned();
    let hostname = hostname.split('.').next().unwrap_or_default().to_owned();
    assert_eq!(
        bridge.paired(),
        vec![(hostname, Some(std::env::consts::OS.to_owned()))],
        "one redeem, by this machine's hostname"
    );
    let kept = token(&keychain, DEVBOX, &bridge.address());
    assert!(
        kept.is_some_and(|token| token != TOKEN),
        "the device's own token, which the bridge took"
    );
    ui.shot("paired");
}

/// A page shows where a bridge machine is, and says where to change that.
#[test]
fn a_page_says_where_to_change_a_bridges_address() {
    let Rig {
        mut ui,
        bridge,
        remote: _remote,
        ..
    } = open(
        "bridge-page-address",
        |bridge| devbox(bridge.address()),
        keychain_with(TOKEN),
        Opens::Devbox("machine-address-devbox"),
        remote(HostMethods::Served),
    );
    ui.cx.update(|cx| cx.set_global(crate::keys::AsPage));
    ui.settle();
    ui.shot("shown");
    paste_into(&mut ui, "machine-address-devbox", "ws://127.0.0.1:1");
    ui.act(|window, _| {
        let field = window.find("machine-address-devbox");
        assert_eq!(field.value(), Some(bridge.address().as_str()));
        let why = window.find("machine-address-gap-devbox");
        assert_eq!(why.label(), Some(Gap::BridgeAddress.why()));
    });
}

/// A paste that isn't a pairing string says why, under the bridge's form
/// alone; a token alone, from a
/// bridge run by hand, brings the address field with the keyboard in it,
/// and the machine is added at the address typed there.
#[test]
fn a_token_alone_brings_the_address_field_for_a_bridge_run_by_hand() {
    let Rig {
        mut ui,
        bridge,
        keychain,
        remote: _remote,
    } = open(
        "bridge-by-hand",
        |_| Vec::new(),
        Keychain::memory(),
        Opens::AddForm,
        remote(HostMethods::Served),
    );
    choose_reach(&mut ui, "Pairing code");
    let paired = pairing(&bridge.address());
    paste_into(&mut ui, "new-machine-paste", &paired[..paired.len() - 12]);
    ui.act(|window, _| {
        let note = window.find("new-machine-note");
        assert_eq!(
            note.label(),
            Some("This pairing string is damaged. Copy all of it.")
        );
        assert!(window.try_find("new-machine-address").is_none());
    });
    // ssh's form says ssh's problems alone.
    choose_reach(&mut ui, "SSH");
    ui.act(|window, _| assert!(window.try_find("new-machine-note").is_none()));
    choose_reach(&mut ui, "Pairing code");

    paste_into(&mut ui, "new-machine-paste", TOKEN);
    ui.wait_until("the address field", |window, _, _| {
        is_visible(window, "new-machine-address") && window.try_find("new-machine-note").is_none()
    });
    // Typed where the keyboard went.
    let address = bridge.address().to_string();
    ui.act(|window, cx| window.input(&address, cx));
    ui.shot("token");
    ui.act(|window, cx| window.press("enter", cx));
    leave_setup(&mut ui);
    wait_connected(&mut ui, ADDED);
    assert_eq!(
        token(&keychain, ADDED, &bridge.address()).as_deref(),
        Some(TOKEN)
    );
    assert_eq!(kept_address(&mut ui, ADDED), address);
}

/// A token the bridge refuses (401) reopens the token box, saying so;
/// saving the pairing string setup printed again keeps its token over the
/// old and connects with it. A daemon without host calls, as before rho
/// 3.11, gets its sessions alone, and the page says so.
#[test]
fn a_refused_token_reopens_its_box_and_a_new_pairing_string_connects() {
    let Rig {
        mut ui,
        keychain,
        bridge,
        remote: _remote,
    } = open(
        "bridge-refused",
        |bridge| devbox(bridge.address()),
        keychain_with("rho_daemon_revoked"),
        Opens::Devbox("machine-token-devbox"),
        remote(HostMethods::Missing),
    );
    ui.cx.update(|cx| {
        assert_eq!(
            ui.app
                .read(cx)
                .machine_status(&MachineId::remote(DEVBOX), cx),
            Some(MachineStatus::Refused(BridgeRefusal::Token))
        );
    });
    ui.act(|window, _| {
        let note = window.find("machine-token-note-devbox");
        assert_eq!(note.label(), Some("The bridge refused this token."));
    });
    paste_into(&mut ui, "machine-token-devbox", &pairing(&bridge.address()));
    ui.act(|window, _| {
        assert!(
            window.try_find("machine-token-moves-devbox").is_none(),
            "the same address"
        );
    });
    ui.shot("refused");

    ui.click("machine-token-save-devbox");
    wait_connected(&mut ui, DEVBOX);
    assert_eq!(
        token(&keychain, DEVBOX, &bridge.address()).as_deref(),
        Some(TOKEN)
    );
    ui.wait_until("the Rho row", |window, _, _| {
        is_visible(window, "machine-rho-devbox-sessions-only")
    });
    ui.act(|window, _| {
        let rho = window.find("machine-rho-devbox-sessions-only");
        assert_eq!(rho.label(), Some("3.10.0, sessions only"));
        assert!(
            !is_visible(window, "machine-rho-update-devbox"),
            "a daemon before 3.11 can't update rho"
        );
    });
    ui.shot("older-rho");
}

/// A host name the bridge wasn't told to allow (403) is said under the
/// address, the token kept. Replace, which Cancel undoes, takes the pairing string setup prints
/// for another address, says the machine moves there, and Save moves it.
#[test]
fn a_refused_host_name_shows_under_the_address_and_a_pairing_string_moves_it() {
    let Rig {
        mut ui,
        bridge,
        keychain: _keychain,
        remote: _remote,
    } = open(
        "bridge-host-refused",
        |bridge| devbox(bridge.address_by_name()),
        keychain_with(TOKEN),
        Opens::Devbox("machine-address-note-devbox"),
        remote(HostMethods::Served),
    );
    ui.act(|window, _| {
        assert!(is_visible(window, "machine-address-note-devbox"));
        assert!(is_visible(window, "machine-token-replace-devbox"));
    });
    ui.shot("refused");

    // Cancel puts the box away, and what was pasted in it.
    ui.click("machine-token-replace-devbox");
    paste_into(&mut ui, "machine-token-devbox", "not a token");
    ui.act(|window, _| assert!(is_visible(window, "machine-token-note-devbox")));
    ui.shot("replacing");
    ui.click("machine-token-cancel-devbox");
    ui.click("machine-token-replace-devbox");
    ui.act(|window, _| {
        assert!(is_visible(window, "machine-token-devbox"));
        assert!(window.try_find("machine-token-note-devbox").is_none());
    });
    paste_into(&mut ui, "machine-token-devbox", &pairing(&bridge.address()));
    let moves = format!("Moves to {}", bridge.address().authority());
    ui.act(|window, _| {
        let line = window.find("machine-token-moves-devbox");
        assert_eq!(line.label(), Some(moves.as_str()));
    });
    ui.shot("moves");
    ui.click("machine-token-save-devbox");
    wait_connected(&mut ui, DEVBOX);
    let address = bridge.address().to_string();
    assert_eq!(kept_address(&mut ui, DEVBOX), address);
    ui.act(|window, _| {
        let field = window.find("machine-address-devbox");
        assert_eq!(field.value(), Some(address.as_str()), "the field follows");
        assert!(window.try_find("machine-address-note-devbox").is_none());
    });
}

/// A locked keychain says so in one line on each path: on the token row,
/// with Retry and no box to paste into, as nothing could be kept there
/// either, and under Add machine, which adds nothing and is the retry.
/// Once unlocked, Retry connects.
#[test]
fn a_locked_keychain_says_so_and_retry_connects_once_it_is_unlocked() {
    let keychain = keychain_with(TOKEN);
    keychain.fail_with(Some(KeychainError::Locked));
    let Rig {
        mut ui,
        keychain,
        bridge: _bridge,
        remote,
    } = open(
        "bridge-locked",
        |bridge| devbox(bridge.address()),
        keychain,
        Opens::Devbox("machine-token-retry-devbox"),
        remote(HostMethods::Served),
    );
    ui.act(|window, _| {
        let note = window.find("machine-token-note-devbox");
        assert_eq!(note.label(), Some("The keychain is locked."));
        assert!(window.try_find("machine-token-devbox").is_none());
        assert!(window.try_find("machine-token-replace-devbox").is_none());
    });
    ui.shot("locked");

    open_add_machine(&mut ui);
    choose_reach(&mut ui, "Pairing code");
    let DaemonTarget::Socket(socket) = remote.target() else {
        panic!("fake socket")
    };
    let other_bridge = FakeBridge::start(&socket, TOKEN);
    let other = FakeBridge::pairing(&other_bridge.address().to_string(), TOKEN, "other");
    paste_into(&mut ui, "new-machine-paste", &other);
    ui.click("add-machine");
    ui.wait_until("the add form's note", |window, _, _| {
        window
            .try_find("new-machine-note")
            .is_some_and(|note| note.label() == Some("The keychain is locked."))
    });
    ui.cx.update(|cx| {
        assert!(cx.global::<Settings>().machine("other").is_none());
    });

    keychain.fail_with(None);
    ui.click("machine-inspector-close");
    inspect_machine(&mut ui, DEVBOX);
    ui.click("machine-token-retry-devbox");
    wait_connected(&mut ui, DEVBOX);
}

/// What the fake updater installs.
const NEWER: &str = "10.0.0";

/// Waits until devbox's daemon runs `version` and its Rho row says
/// `shown`.
fn wait_for_rho(ui: &mut Harness, version: &str, shown: &str) {
    let devbox = MachineId::remote(DEVBOX);
    ui.wait_until(shown, |window, cx, app| {
        matches!(
            app.machine_status(&devbox, cx),
            Some(MachineStatus::Ready { version: running, .. }) if running == version
        ) && window
            .try_find("machine-rho-devbox")
            .is_some_and(|row| row.label() == Some(shown))
    });
}

/// Update on a bridge machine has its daemon update rho: the row shows the
/// updater's newest line as it runs, and a failure with what rho said and
/// Retry, which installs it; the daemon restarts onto it and rho-ui
/// connects to it again.
#[test]
fn a_bridge_machine_updates_rho_through_its_daemon() {
    let Rig {
        mut ui,
        remote,
        bridge: _bridge,
        keychain: _keychain,
    } = open(
        "bridge-update",
        |bridge| devbox(bridge.address()),
        keychain_with(TOKEN),
        Opens::Devbox("machine-rho-update-devbox"),
        remote(HostMethods::Served),
    );
    ui.shot("ready");
    let devbox = MachineId::remote(DEVBOX);
    let updating = |ui: &mut Harness| {
        let app = ui.app.clone();
        ui.cx
            .update(|cx| app.read(cx).installs().read(cx).updating(&devbox))
    };

    remote.hold(Answers::Updates);
    remote.answer_updates(FakeUpdate::fails(
        "error: failed to download rho-coding-agent v10.0.0\n\nCaused by:\n  got 503",
        &["    Updating crates.io index"],
    ));
    ui.click("machine-rho-update-devbox");
    ui.wait_until("the updater's line", |window, _, _| {
        window
            .try_find("machine-rho-progress-devbox")
            .is_some_and(|line| line.label() == Some("Updating crates.io index"))
    });
    assert!(updating(&mut ui));
    ui.shot("updating");

    remote.release(Answers::Updates);
    ui.wait_until("the failure", |window, _, _| {
        is_visible(window, "machine-rho-failed-devbox-notice")
    });
    assert!(!updating(&mut ui));
    ui.shot("failed");

    // Opening Settings again checks nothing, so the failure stays.
    close_dialogs(&mut ui);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    inspect_machine(&mut ui, DEVBOX);
    ui.act(|window, _| assert!(is_visible(window, "machine-rho-failed-devbox-notice")));

    remote.answer_updates(FakeUpdate::installs(
        NEWER,
        &["   Compiling rho-coding-agent v10.0.0"],
    ));
    ui.click("machine-rho-retry-devbox");
    wait_for_rho(&mut ui, NEWER, &format!("{NEWER}, up to date"));
    assert_eq!(remote.updates(), 2);
    ui.shot("updated");
}

/// A message that a bridge machine's Rho is too old updates it through its
/// daemon even where that can't tell whether a newer Rho is out, so the
/// Updates dialog has no row for it.
#[test]
fn a_too_old_message_updates_a_bridge_machine_that_cant_check() {
    const UPDATE: &str = "configured-too-old-update";
    let remote = FakeDaemon::start(Script {
        host: HostMethods::Served,
        configured: ConfiguredMethods::Unserved,
        ..Script::default()
    });
    remote.answer_updates(FakeUpdate::installs(NEWER, &[]));
    let Rig {
        mut ui,
        remote,
        bridge: _bridge,
        keychain: _keychain,
    } = open(
        "bridge-too-old",
        |bridge| devbox(bridge.address()),
        keychain_with(TOKEN),
        Opens::Devbox("machine-rho-update-devbox"),
        remote,
    );
    open_settings_page(&mut ui, "MCP & hooks");
    ui.click("machine-picker-machine");
    click_menu_item(&mut ui, DEVBOX);
    ui.wait_until("Update", |window, _, _| is_usable(window, UPDATE));
    ui.click(UPDATE);
    ui.wait_until("updated, with nothing more to do", |window, _, _| {
        is_visible(window, "configured-too-old") && !is_visible(window, UPDATE)
    });
    assert_eq!(remote.updates(), 1);
}

/// A bridge daemon that refused rho-ui's hello for being older still
/// updates rho over that connection. Busy, it restarts onto the new rho
/// once its tasks end, which the row says; then rho-ui connects to it.
/// rho-ui's own update, in the same run, doesn't wait for those tasks.
#[test]
fn an_older_bridge_daemon_updates_rho_over_its_refused_connection() {
    let remote = remote(HostMethods::Served);
    let never = tempfile::tempdir().expect("a folder");
    let cost = RestartCost {
        in_progress: 0,
        clients: 0,
    };
    remote.speak_older_protocol(cost, &never.path().join("never"));
    remote.answer_updates(FakeUpdate::installs_when_idle(NEWER, 2));
    remote.hold(Answers::Updates);
    let Rig {
        mut ui,
        remote,
        bridge: _bridge,
        keychain: _keychain,
    } = open(
        "bridge-update-older",
        |bridge| devbox(bridge.address()),
        keychain_with(TOKEN),
        Opens::Devbox("machine-rho-update-devbox"),
        remote,
    );
    ui.act(|window, _| {
        let row = window.find("machine-rho-devbox");
        assert_eq!(row.label(), Some("Older than Rho UI"));
    });
    ui.shot("older");

    let (installs, _restarts) = offer_app_update(&mut ui, None);
    close_dialogs(&mut ui);
    open_updates(&mut ui);
    ui.click("updates-update");
    ui.click("update-one-devbox");
    installs.unbounded_send(Ok(())).expect("the install waits");
    ui.wait_until("the countdown", |window, cx, app| {
        matches!(entry(app, cx), Some(UpdatesEntry::Restarting { .. }))
            && window.find("update-state-devbox").label() == Some("Restarts when 2 tasks end")
    });
    ui.shot("countdown");

    close_dialogs(&mut ui);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    inspect_machine(&mut ui, DEVBOX);
    let waits = format!("{NEWER} · restarts when 2 tasks end");
    ui.wait_until(&waits, |window, _, _| {
        window
            .try_find("machine-rho-devbox")
            .is_some_and(|row| row.label() == Some(waits.as_str()))
    });
    ui.shot("waits");

    // Its tasks end.
    remote.release(Answers::Updates);
    wait_for_rho(&mut ui, NEWER, &format!("{NEWER}, up to date"));
    assert_eq!(remote.updates(), 1);
}

/// Waits until devbox's Rho row says what `says` accepts.
fn wait_for_row(ui: &mut Harness, what: &str, says: impl Fn(&str) -> bool + 'static) {
    ui.wait_until(what, move |window, _, _| {
        window
            .try_find("machine-rho-devbox")
            .and_then(|row| row.label().map(&says))
            .unwrap_or_default()
    });
}

/// A bridge machine whose daemon finds a newer rho out is listed in the
/// Updates dialog, as an ssh machine is, and the dialog's Update has the
/// daemon install it.
#[test]
fn a_bridge_machine_with_a_newer_rho_updates_from_the_updates_dialog() {
    let remote = remote(HostMethods::Served);
    remote.answer_update_checks(FakeCheck::Latest(NEWER.to_owned()));
    remote.answer_updates(FakeUpdate::installs(NEWER, &[]));
    let Rig {
        mut ui,
        remote,
        bridge: _bridge,
        keychain: _keychain,
    } = open(
        "bridge-check",
        |bridge| devbox(bridge.address()),
        keychain_with(TOKEN),
        Opens::Devbox("machine-rho-update-devbox"),
        remote,
    );
    ui.wait_until("devbox's update out", |_, cx, app| {
        entry(app, cx) == Some(UpdatesEntry::Available { count: 1 })
    });
    close_dialogs(&mut ui);
    open_updates(&mut ui);
    ui.act(|window, _| assert!(is_visible(window, "update-check-devbox")));
    ui.shot("dialog");

    ui.click("updates-update");
    let devbox = MachineId::remote(DEVBOX);
    ui.wait_until("devbox on the new rho", move |_, cx, app| {
        matches!(
            app.machine_status(&devbox, cx),
            Some(MachineStatus::Ready { version, .. }) if version == NEWER
        )
    });
    assert_eq!(remote.updates(), 1);
}

/// A bridge machine updated from the Updates dialog whose daemon's next
/// check fails says why in its row, with Retry in place of an update that
/// would fail as it did. Retry brings the update back.
#[test]
fn a_failed_check_of_a_bridge_machine_says_why_and_retries() {
    let remote = remote(HostMethods::Served);
    remote.answer_update_checks(FakeCheck::Latest(NEWER.to_owned()));
    remote.answer_updates(FakeUpdate::installs(NEWER, &[]));
    let Rig {
        mut ui,
        remote,
        bridge: _bridge,
        keychain: _keychain,
    } = open(
        "bridge-check-failed",
        |bridge| devbox(bridge.address()),
        keychain_with(TOKEN),
        Opens::Devbox("machine-rho-update-devbox"),
        remote,
    );
    ui.wait_until("devbox's update out", |_, cx, app| {
        entry(app, cx) == Some(UpdatesEntry::Available { count: 1 })
    });
    close_dialogs(&mut ui);
    open_updates(&mut ui);
    ui.click("updates-update");
    let devbox = MachineId::remote(DEVBOX);
    ui.wait_until("devbox updated", move |_, cx, app| {
        row_state(app, &UpdateItem::Rho(devbox.clone()), cx) == Some(RowState::Done)
    });
    close_dialogs(&mut ui);

    // Another update in a terminal there has the next look check again.
    remote.answer_update_checks(FakeCheck::Fails(
        "could not check for a rho update: could not check the latest rho release: HTTP status \
         client error (403 Forbidden) for url (https://api.github.com/)"
            .to_owned(),
    ));
    remote.run_version("10.0.1");
    remote.restart();
    ui.wait_until("the new rho", |_, cx, app| {
        matches!(
            app.machine_status(&MachineId::remote(DEVBOX), cx),
            Some(MachineStatus::Ready { version, .. }) if version == "10.0.1"
        )
    });
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    inspect_machine(&mut ui, DEVBOX);
    ui.wait_until("why, with Retry", |window, _, _| {
        is_visible(window, "machine-rho-unchecked") && is_usable(window, "retry-check-devbox")
    });
    ui.act(|window, _| assert!(!is_visible(window, "machine-rho-update-devbox")));
    ui.shot("failed");

    // Updates says so too, once it no longer shows that update as done.
    ui.cx.advance_clock(Duration::from_secs(10));
    ui.wait_until("the failed check in Updates", |_, cx, app| {
        let rows = app.updates().read(cx).rows(cx);
        rows.iter().any(|row| {
            // Not the versions of the update that is done.
            let versions = (row.from.as_deref(), row.to.as_deref());
            row.item == UpdateItem::Rho(MachineId::remote(DEVBOX))
                && row.state == RowState::CheckFailed
                && versions == (Some("10.0.1"), None)
        })
    });

    remote.answer_update_checks(FakeCheck::Latest("99.0.0".to_owned()));
    ui.click("retry-check-devbox");
    ui.wait_until("the update out", |window, _, _| {
        is_usable(window, "machine-rho-update-devbox")
            && !is_visible(window, "machine-rho-unchecked")
    });
}

/// A bridge machine whose daemon finds its rho the newest offers no
/// update, and opening Settings again asks the daemon nothing more within
/// the hour: each ask is a lookup on GitHub.
#[test]
fn an_up_to_date_bridge_machine_offers_no_update_and_isnt_asked_again() {
    let remote = remote(HostMethods::Served);
    remote.answer_update_checks(FakeCheck::UpToDate);
    let Rig {
        mut ui,
        remote,
        bridge: _bridge,
        keychain: _keychain,
    } = open(
        "bridge-check-current",
        |bridge| devbox(bridge.address()),
        keychain_with(TOKEN),
        Opens::Devbox("machine-rho-devbox"),
        remote,
    );
    wait_for_row(&mut ui, "up to date", |says| says.ends_with(", up to date"));
    ui.act(|window, _| assert!(!is_visible(window, "machine-rho-update-devbox")));
    ui.shot("up-to-date");

    close_dialogs(&mut ui);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    inspect_machine(&mut ui, DEVBOX);
    wait_for_row(&mut ui, "still up to date", |says| {
        says.ends_with(", up to date")
    });
    assert_eq!(remote.update_checks(), 1);
}

/// A bridge daemon that refused rho-ui for being older, and whose rho is
/// the newest out, says so over its refused connection: rho-ui offers no
/// update, which would install nothing.
#[test]
fn an_older_bridge_daemon_with_nothing_newer_offers_no_update() {
    let remote = remote(HostMethods::Served);
    let never = tempfile::tempdir().expect("a folder");
    let cost = RestartCost {
        in_progress: 0,
        clients: 0,
    };
    remote.speak_older_protocol(cost, &never.path().join("never"));
    remote.answer_update_checks(FakeCheck::UpToDate);
    let Rig {
        mut ui,
        remote,
        bridge: _bridge,
        keychain: _keychain,
    } = open(
        "bridge-check-older",
        |bridge| devbox(bridge.address()),
        keychain_with(TOKEN),
        Opens::Devbox("machine-rho-devbox"),
        remote,
    );
    // Update shows until the check answers.
    ui.wait_until("older, with nothing to update to", |window, _, _| {
        window
            .try_find("machine-rho-devbox")
            .is_some_and(|row| row.label() == Some("Older than Rho UI"))
            && !is_visible(window, "machine-rho-update-devbox")
    });
    assert_eq!(remote.update_checks(), 1);
    ui.shot("older");
}

/// A bridge machine whose connection stalls, and whose redial the bridge
/// refuses, as on a network the user hasn't trusted, says why, with
/// Retry, rather than leave the stalled connection to recover by itself
/// with nothing dialing it.
#[test]
fn a_refused_redial_shows_its_refusal() {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let bridge = FakeBridge::start(&remote_socket, TOKEN);
    let keychain = keychain_with(TOKEN);
    let mut settings = Settings::default();
    settings.machines = devbox(bridge.address());
    let mut ui = Harness::open_with(
        "bridge-redial-refused",
        local.target(),
        Some(local),
        Machines {
            settings,
            keychain: TestKeychain(keychain.clone()),
            bridge_clock: bridge.heartbeat_clock(),
            ..Machines::default()
        },
    );
    let there = MachineId::remote(DEVBOX);
    ui.wait_until("devbox connected", |_, cx, app| {
        matches!(
            app.machine_status(&there, cx),
            Some(MachineStatus::Ready { .. })
        )
    });

    keychain
        .keep_token(
            &there.token_account(&bridge.address()),
            "rho_daemon_revoked",
        )
        .expect("a memory keychain");
    bridge.stall();
    ui.wait_until("the redial's refusal shown", |_, cx, app| {
        app.machine_status(&there, cx) == Some(MachineStatus::Refused(BridgeRefusal::Token))
    });
}
