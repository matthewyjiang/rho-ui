//! Settings → Machines for a machine reached over its daemon's WebSocket
//! bridge (`settings_view/machines.rs`): adding one keeps its token in the
//! keychain, never in the settings, and each refusal shows where the user
//! fixes it. A fake bridge relays to a fake daemon.

use rho_ui_core::{fake_bridge::FakeBridge, BridgeAddress, BridgeRefusal};

use super::*;
use crate::machines::{Reach, Serves};

const TOKEN: &str = "rho_daemon_test";
/// The ID a machine added at the fake bridge's address gets: its host.
const ADDED: &str = "127.0.0.1";
/// The ID of the bridge machine the settings list.
const DEVBOX: &str = "devbox";

/// The app, with a workstation reached over ssh (a fake daemon's socket in
/// its place) and `bridged` machines, which reach `bridge`'s fake daemon,
/// on the Machines page.
struct Rig {
    ui: Harness,
    bridge: FakeBridge,
    keychain: Keychain,
    _remote: FakeDaemon,
}

fn open(
    name: &'static str,
    bridged: impl FnOnce(&FakeBridge) -> Vec<RemoteMachine>,
    keychain: Keychain,
    shown: &'static str,
) -> Rig {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let bridge = FakeBridge::start(&remote_socket, TOKEN);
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
    ui.wait_until(shown, |window, _, _| is_visible(window, shown));
    Rig {
        ui,
        bridge,
        keychain,
        _remote: remote,
    }
}

/// What the keychain keeps machine `id`'s token as.
fn account(id: &str) -> String {
    MachineId::remote(id).token_account()
}

/// A keychain that keeps `token` for devbox.
fn keychain_with(token: &str) -> Keychain {
    let keychain = Keychain::memory();
    keychain
        .set(&account(DEVBOX), token)
        .expect("a memory keychain");
    keychain
}

/// devbox, reached over its bridge at `address`.
fn devbox(address: BridgeAddress) -> Vec<RemoteMachine> {
    vec![RemoteMachine {
        label: DEVBOX.to_owned(),
        ..RemoteMachine::bridge(MachineId::remote(DEVBOX), address)
    }]
}

/// Added by address and token, a machine connects over its bridge with the
/// token the keychain now keeps, which the settings never hold and the
/// page never shows again. Removing it takes the token from the keychain.
#[test]
fn a_bridge_machine_is_added_with_its_token_in_the_keychain_and_leaves_with_it() {
    let Rig {
        mut ui,
        bridge,
        keychain,
        _remote,
    } = open(
        "bridge-add",
        |_| Vec::new(),
        Keychain::memory(),
        "new-machine-host",
    );
    click_label(&mut ui, "WebSocket bridge");
    ui.click("new-machine-address");
    let address = bridge.address().to_string();
    ui.act(|window, cx| window.input(&address, cx));
    ui.click("new-machine-token");
    ui.act(|window, cx| window.input(TOKEN, cx));
    ui.shot("form");

    ui.click("add-machine");
    let there = MachineId::remote(ADDED);
    ui.wait_until("the bridge machine connected", |window, cx, app| {
        matches!(
            app.machine_status(&there, cx),
            Some(MachineStatus::Ready { .. })
        ) && is_visible(window, "machine-token-replace-127.0.0.1")
    });
    assert_eq!(keychain.get(&account(ADDED)), Ok(Some(TOKEN.to_owned())));
    ui.cx.update(|cx| {
        let settings = cx.global::<Settings>();
        let machine = settings.machine(ADDED).expect("the machine added");
        assert!(
            matches!(&machine.reach, Reach::Bridge { address: added, trusted } if added.as_str() == address && trusted.is_empty()),
            "{:?}",
            machine.reach
        );
    });
    ui.act(|window, _| {
        let reached = window.find("machine-reached-127.0.0.1");
        assert_eq!(reached.label(), Some("WebSocket bridge"));
        assert!(
            window.try_find("machine-token-127.0.0.1").is_none(),
            "the token box stays shut"
        );
    });
    // The fake daemon serves no host calls; with them, as rho 3.11's
    // does, the page says nothing of rho.
    ui.cx.update(|cx| {
        let machines = ui.app.read(cx).machine_list().clone();
        machines.update(cx, |machines, cx| {
            let Some(MachineStatus::Ready {
                version,
                pid,
                another_build,
                ..
            }) = machines.status(&there).cloned()
            else {
                panic!("{there} is connected");
            };
            let host = MachineStatus::Ready {
                version,
                pid,
                another_build,
                serves: Serves::Host,
            };
            machines.set_status(&there, host);
            cx.notify();
        });
    });
    ui.shot("peer");

    ui.click("remove-machine-127.0.0.1");
    ui.wait_until("the machine gone", |window, _, _| {
        !is_visible(window, "remove-machine-127.0.0.1")
    });
    ui.wait_until("the token gone from the keychain", |_, _, _| {
        keychain.get(&account(ADDED)) == Ok(None)
    });
}

/// A token the bridge refuses (401) reopens the token box, saying so;
/// saving another keeps it over the old and connects with it. A daemon
/// without host calls, as before rho 3.11, gets its sessions alone, and
/// the page says so.
#[test]
fn a_refused_token_reopens_its_box_and_a_new_one_connects() {
    let Rig {
        mut ui,
        keychain,
        bridge: _bridge,
        _remote,
    } = open(
        "bridge-refused",
        |bridge| devbox(bridge.address()),
        keychain_with("rho_daemon_revoked"),
        "machine-token-devbox",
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
    ui.click("machine-token-devbox");
    ui.act(|window, cx| window.input(TOKEN, cx));
    ui.shot("refused");

    ui.click("machine-token-save-devbox");
    let there = MachineId::remote(DEVBOX);
    ui.wait_until("the bridge machine connected", |window, cx, app| {
        matches!(
            app.machine_status(&there, cx),
            Some(MachineStatus::Ready { .. })
        ) && is_visible(window, "machine-token-replace-devbox")
    });
    assert_eq!(keychain.get(&account(DEVBOX)), Ok(Some(TOKEN.to_owned())));
    ui.wait_until("the Rho row", |window, _, _| {
        is_visible(window, "machine-rho-devbox-sessions-only")
    });
    ui.act(|window, _| {
        let rho = window.find("machine-rho-devbox-sessions-only");
        assert_eq!(rho.label(), Some("9.9.9, sessions only"));
    });
    ui.shot("older-rho");
}

/// A host name the bridge wasn't told to allow (403) is said under the
/// address; the token stays kept.
#[test]
fn a_refused_host_name_shows_under_the_address() {
    let Rig {
        mut ui,
        bridge: _bridge,
        keychain: _keychain,
        _remote,
    } = open(
        "bridge-host-refused",
        |bridge| devbox(bridge.address_by_name()),
        keychain_with(TOKEN),
        "machine-address-note-devbox",
    );
    ui.act(|window, _| {
        let note = window.find("machine-address-note-devbox");
        assert_eq!(note.label(), Some("The bridge refused the name localhost."));
        assert!(is_visible(window, "machine-token-replace-devbox"));
    });
    ui.shot("refused");
}
