//! Settings → Machines for a machine reached over its daemon's WebSocket
//! bridge (`settings_view/machines.rs`): adding one keeps its token in the
//! keychain, never in the settings, and each refusal shows where the user
//! fixes it. A fake bridge relays to a fake daemon.

use rho_ui_core::{
    fake_bridge::FakeBridge,
    fake_daemon::{FakeCheck, FakeUpdate},
    BridgeAddress, BridgeRefusal,
};

use super::*;
use crate::machines::Reach;

const TOKEN: &str = "rho_daemon_test";
/// The ID a machine added at the fake bridge's address gets: its host.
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

fn open(
    name: &'static str,
    bridged: impl FnOnce(&FakeBridge) -> Vec<RemoteMachine>,
    keychain: Keychain,
    shown: &'static str,
    remote: FakeDaemon,
) -> Rig {
    let local = FakeDaemon::start(Script::default());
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
        remote,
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
        remote: _remote,
    } = open(
        "bridge-add",
        |_| Vec::new(),
        Keychain::memory(),
        "new-machine-host",
        remote(HostMethods::Served),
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
    // It serves host calls, as rho 3.11's does: the page says nothing of rho.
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
        remote: _remote,
    } = open(
        "bridge-refused",
        |bridge| devbox(bridge.address()),
        keychain_with("rho_daemon_revoked"),
        "machine-token-devbox",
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
        assert_eq!(rho.label(), Some("3.10.0, sessions only"));
        assert!(
            !is_visible(window, "machine-rho-update-devbox"),
            "a daemon before 3.11 can't update rho"
        );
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
        remote: _remote,
    } = open(
        "bridge-host-refused",
        |bridge| devbox(bridge.address_by_name()),
        keychain_with(TOKEN),
        "machine-address-note-devbox",
        remote(HostMethods::Served),
    );
    ui.act(|window, _| {
        let note = window.find("machine-address-note-devbox");
        assert_eq!(note.label(), Some("The bridge refused the name localhost."));
        assert!(is_visible(window, "machine-token-replace-devbox"));
    });
    ui.shot("refused");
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
/// Try again, which installs it; the daemon restarts onto it and rho-ui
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
        "machine-rho-update-devbox",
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

/// A bridge daemon that refused rho-ui's hello for being older still
/// updates rho over that connection. Busy, it restarts onto the new rho
/// once its tasks end, which the row says; then rho-ui connects to it.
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
        "machine-rho-update-devbox",
        remote,
    );
    ui.act(|window, _| {
        let row = window.find("machine-rho-devbox");
        assert_eq!(row.label(), Some("Older than rho-ui"));
    });
    ui.shot("older");

    ui.click("machine-rho-update-devbox");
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
        "machine-rho-update-devbox",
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
        "machine-rho-devbox",
        remote,
    );
    wait_for_row(&mut ui, "up to date", |says| says.ends_with(", up to date"));
    ui.act(|window, _| assert!(!is_visible(window, "machine-rho-update-devbox")));
    ui.shot("up-to-date");

    close_dialogs(&mut ui);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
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
        "machine-rho-devbox",
        remote,
    );
    // Update shows until the check answers.
    ui.wait_until("older, with nothing to update to", |window, _, _| {
        window
            .try_find("machine-rho-devbox")
            .is_some_and(|row| row.label() == Some("Older than rho-ui"))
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
            bridge_stall_after: Some(Duration::from_millis(1500)),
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
        .set(&account(DEVBOX), "rho_daemon_revoked")
        .expect("a memory keychain");
    bridge.stall();
    ui.wait_until("the redial's refusal shown", |_, cx, app| {
        app.machine_status(&there, cx) == Some(MachineStatus::Refused(BridgeRefusal::Token))
    });
}
