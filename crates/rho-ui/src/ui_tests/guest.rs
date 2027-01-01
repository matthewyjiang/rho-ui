use gpui_kit::{test::TestWindowExt as _, ClipboardItem};
use rho_ui_core::{
    fake_bridge::FakeBridge,
    fake_daemon::{Answers, FakeDaemon, GuestInstalls, MeshMethods, Script},
    GuestAccess,
};

use super::{is_visible, open_from_menu, scale_window, shots, Harness, Machines, TestKeychain};
use crate::{
    keys::AsPage,
    machines::{MachineId, RemoteMachine},
    settings::Settings,
};

const ORIGIN: &str = "https://guests.example.com";

fn open(name: &'static str, guest: Option<Result<(), &'static str>>) -> Harness {
    let daemon = FakeDaemon::start(Script {
        guest,
        mesh: MeshMethods::Served,
        ..Script::default()
    });
    daemon.save_session("another", std::path::Path::new("/w/b"), "Map the coast");
    let mut ui = Harness::start_on(name, daemon, &["s1", "old", "another"]);
    wait(&mut ui, "session-local-old");
    ui.click("session-local-old");
    ui.wait_for_session("attached", |s| !s.is_replaying() && !s.entries().is_empty());
    open_from_menu(&mut ui, "Share session…");
    ui.settle();
    ui
}

fn wait(ui: &mut Harness, id: &'static str) {
    ui.wait_until(id, |window, _, _| is_visible(window, id));
}

fn share_sizes(ui: &mut Harness, step: &str) {
    shots(ui, step);
    scale_window(ui, 100, (390., 844.));
    shots(ui, &format!("{step}-phone"));
    scale_window(ui, 150, (1200., 800.));
    shots(ui, &format!("{step}-large"));
    scale_window(ui, 100, (1200., 800.));
}

/// The dialog forgets the secret, not the daemon's grant or this host's origin.
#[test]
fn guest_sharing_survives_closing_the_dialog() {
    let mut ui = open("guest-share", Some(Ok(())));
    wait(&mut ui, "share-create");
    ui.act(|window, cx| window.input(ORIGIN, cx));
    ui.shot("setup");
    ui.click("share-prompt");
    ui.shot("warning");
    ui.click("share-create");
    wait(&mut ui, "share-copy");
    let grant = ui.fake().guest_grant().unwrap();
    assert_eq!(grant.session.as_str(), "old");
    assert_eq!(grant.access, GuestAccess::Prompt);
    share_sizes(&mut ui, "active");
    ui.click("share-copy");
    wait(&mut ui, "share-revoke");
    let link = ui
        .cx
        .update(|cx| cx.read_from_clipboard().unwrap().text().unwrap());
    assert_eq!(link, format!("{ORIGIN}/guest#test"));
    ui.act(|window, cx| window.press("escape", cx));
    open_from_menu(&mut ui, "Share session…");
    ui.settle();
    wait(&mut ui, "share-revoke");
    ui.act(|window, _| assert!(!is_visible(window, "share-copy")));
    share_sizes(&mut ui, "reopened");
    ui.click("share-revoke");
    wait(&mut ui, "confirm-cancel");
    ui.settle();
    share_sizes(&mut ui, "stop");
    ui.click("confirm-cancel");
    super::configured::wait_gone(&mut ui, "confirm-ok");
    wait(&mut ui, "share-revoke");
    assert_eq!(ui.fake().guest_grant(), Some(grant));
    ui.click("share-revoke");
    ui.click("confirm-ok");
    wait(&mut ui, "share-create");
    assert!(ui.fake().guest_grant().is_none());
    ui.click("share-create");
    wait(&mut ui, "share-copy");
    let grant = ui.fake().guest_grant().unwrap();
    assert_eq!(grant.origin, ORIGIN);
    assert_eq!(grant.access, GuestAccess::View);
}

/// Tabs until `id` has the keyboard.
fn tab_to(ui: &mut Harness, id: &'static str) {
    // The dialog has five stops at most; the bound only ends a loop that never would.
    let reached = (0..10).any(|_| {
        ui.act(|window, cx| window.press("tab", cx));
        let focused = ui
            .cx
            .update_window(ui.window, |_, window, _| window.find(id).focused());
        focused.expect("window is open") == Some(true)
    });
    assert!(reached, "Tab reaches {id}");
}

/// A key that only closed the dialog would look like a revoke while guests keep
/// access, or lose the only copy of a new link.
#[test]
fn guest_dialog_keys_act_on_the_focused_control() {
    for (name, key) in [("guest-enter", "enter"), ("guest-space", "space")] {
        let mut ui = open(name, Some(Ok(())));
        let press = |ui: &mut Harness| {
            ui.act(|window, cx| window.press(key, cx));
            ui.settle();
        };
        wait(&mut ui, "share-create");
        ui.act(|window, cx| window.input(ORIGIN, cx));
        press(&mut ui);
        ui.act(|window, _| assert!(is_visible(window, "share-create")));
        assert!(ui.fake().guest_grant().is_none());

        tab_to(&mut ui, "share-create");
        press(&mut ui);
        wait(&mut ui, "share-copy");
        let grant = ui.fake().guest_grant();
        assert!(grant.is_some());

        // The button that had the keyboard is gone, so no action has it.
        press(&mut ui);
        ui.act(|window, _| assert!(is_visible(window, "share-copy")));
        assert_eq!(ui.fake().guest_grant(), grant);

        tab_to(&mut ui, "share-copy");
        press(&mut ui);
        ui.wait_until("the link is copied", |window, _, _| {
            is_visible(window, "share-revoke") && !is_visible(window, "share-copy")
        });
        let link = ui
            .cx
            .update(|cx| cx.read_from_clipboard().unwrap().text().unwrap());
        assert_eq!(link, format!("{ORIGIN}/guest#test"));
        assert_eq!(ui.fake().guest_grant(), grant);

        // Opening the dialog must not hand the keyboard to Revoke or Close.
        ui.act(|window, cx| window.press("escape", cx));
        ui.settle();
        ui.act(|window, _| assert!(!is_visible(window, "share-revoke")));
        open_from_menu(&mut ui, "Share session…");
        ui.settle();
        wait(&mut ui, "share-revoke");
        press(&mut ui);
        ui.act(|window, _| assert!(is_visible(window, "share-revoke")));
        assert_eq!(ui.fake().guest_grant(), grant);

        tab_to(&mut ui, "share-revoke");
        ui.shot("revoke-focus");
        press(&mut ui);
        wait(&mut ui, "confirm-ok");
        assert_eq!(ui.fake().guest_grant(), grant);
        tab_to(&mut ui, "confirm-ok");
        press(&mut ui);
        wait(&mut ui, "share-create");
        assert!(ui.fake().guest_grant().is_none());

        tab_to(&mut ui, "close");
        press(&mut ui);
        ui.act(|window, _| assert!(!is_visible(window, "share-create")));
    }
}

/// The owner of a stale dialog must not copy an invalid link or revoke a successor.
#[test]
fn guest_copy_checks_the_current_grant() {
    let mut ui = open("guest-replaced", Some(Ok(())));
    wait(&mut ui, "share-create");
    ui.act(|window, cx| window.input(ORIGIN, cx));
    ui.click("share-create");
    wait(&mut ui, "share-copy");
    ui.fake().replace_guest();
    ui.cx.update(|cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("unchanged".into()));
    });
    ui.click("share-copy");
    wait(&mut ui, "share-refresh");
    assert_eq!(
        ui.cx
            .update(|cx| cx.read_from_clipboard().unwrap().text().unwrap()),
        "unchanged"
    );
    ui.shot("stale");
    ui.click("share-refresh");
    wait(&mut ui, "share-revoke");
    ui.act(|window, _| assert!(!is_visible(window, "share-copy")));
    share_sizes(&mut ui, "other-session");
    assert_eq!(
        ui.label("shared-session").as_deref(),
        Some("Another session is already being shared: Map the coast.")
    );
    ui.fake().replace_guest();
    let successor = ui.fake().guest_grant().unwrap();
    ui.click("share-revoke");
    ui.click("confirm-ok");
    wait(&mut ui, "share-refresh");
    ui.act(|window, _| assert!(!is_visible(window, "share-revoke")));
    assert_eq!(ui.fake().guest_grant(), Some(successor));
    assert_eq!(ui.fake().guest_grant().unwrap().session.as_str(), "another");
}

/// A browser may refuse a copy that waits for the daemon, and doesn't say so:
/// a page copies during the click, and keeps the link in reach until the
/// link ends.
#[test]
fn a_page_copies_during_the_click_and_keeps_the_link() {
    let mut ui = open("guest-page", Some(Ok(())));
    ui.cx.update(|cx| cx.set_global(AsPage));
    let copy = |ui: &mut Harness| {
        ui.act(|window, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string("before".into()));
            window.click("share-copy", cx);
            let copied = cx.read_from_clipboard().and_then(|item| item.text());
            assert_eq!(copied, Some(format!("{ORIGIN}/guest#test")));
        });
    };
    wait(&mut ui, "share-create");
    ui.act(|window, cx| window.input(ORIGIN, cx));
    ui.click("share-create");
    wait(&mut ui, "share-copy");
    ui.act(|window, _| assert!(!is_visible(window, "share-link")));
    copy(&mut ui);
    wait(&mut ui, "share-link");
    share_sizes(&mut ui, "link");
    copy(&mut ui);
    wait(&mut ui, "share-link");

    ui.fake().replace_guest();
    copy(&mut ui);
    wait(&mut ui, "share-refresh");
    ui.act(|window, _| assert!(!is_visible(window, "share-link")));
}

/// An old daemon should not offer desktop hosting.
#[test]
fn guest_setup_requires_daemon_support() {
    let mut ui = open("guest-old", None);
    wait(&mut ui, "share-refresh");
    ui.act(|window, _| assert!(!is_visible(window, "share-create")));
    ui.shot("unavailable");
}

/// Opening Share on a machine without the page guests open downloads it
/// there and goes on to the setup with no click. A failed download says so,
/// and Retry gets there.
#[cfg(unix)]
#[test]
fn guest_setup_downloads_the_missing_page() {
    let (dir, _remote, _sshd, mut ui) = super::reconnect::open_old_on_box(
        "guest-pack",
        Script {
            guest: Some(Err("no pack")),
            ..Script::default()
        },
    );
    let home = dir.path().join("home");
    std::fs::create_dir(home.join("bin")).unwrap();
    // Answers once the test writes to `gate`: with the files in `release`,
    // or as a release that isn't there.
    rho_ui_core::fake_daemon::write_program(
        &home.join("bin/curl"),
        r#"#!/bin/sh
for arg; do [ "$last" = -o ] && out=$arg; last=$arg; done
case $last in
  */latest) printf '%s' 'https://github.com/matthewyjiang/rho-ui/releases/tag/v0.27.0'; exit ;;
  */SHA256SUMS) read -r _ <"$HOME/gate" ;;
esac
cp "$HOME/release/${last##*/}" "$out" || { printf 404; exit 22; }
"#,
    );
    let gate = home.join("gate");
    assert!(std::process::Command::new("mkfifo")
        .arg(&gate)
        .status()
        .unwrap()
        .success());
    // Opening the pipe waits for curl, which needs the window to go on.
    let answer = || {
        let gate = gate.clone();
        std::thread::spawn(move || std::fs::write(gate, "go\n").unwrap());
    };

    open_from_menu(&mut ui, "Share session…");
    ui.settle();
    wait(&mut ui, "share-downloading");
    super::shots(&mut ui, "downloading");
    answer();
    wait(&mut ui, "share-retry");
    super::shots(&mut ui, "failed");

    let release = home.join("release");
    std::fs::create_dir(&release).unwrap();
    std::fs::write(release.join("rho-ui-guest-v1.zip"), "pack").unwrap();
    let sum = "4862f447f2c7f272fa2f4aaf89dadb3b1ac09105bd5864f8d1a0c9452bb0a226";
    std::fs::write(
        release.join("SHA256SUMS"),
        format!("{sum}  rho-ui-guest-v1.zip\n"),
    )
    .unwrap();
    ui.click("share-retry");
    wait(&mut ui, "share-downloading");
    answer();
    wait(&mut ui, "share-create");
}

/// The app on session "old" of box, reached over a bridge, whose rho has no
/// pack and does `installs`, on a machine of system `os`: its rho home and
/// the bridge must outlast the test.
fn open_over_bridge(
    name: &'static str,
    installs: GuestInstalls,
    os: &str,
) -> (tempfile::TempDir, FakeDaemon, FakeBridge, Harness) {
    const TOKEN: &str =
        "rho_daemon_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let home = tempfile::tempdir().unwrap();
    let remote = FakeDaemon::start(Script {
        guest: Some(Err("no pack")),
        guest_installs: installs,
        ..Script::default()
    });
    remote.set_rho_home(home.path());
    // The app learns it as it connects.
    remote.set_os(os);
    let bridge = FakeBridge::start(remote.socket(), TOKEN);
    let id = MachineId::remote("box");
    let keychain = TestKeychain::default();
    let account = id.token_account(&bridge.address());
    keychain.0.keep_token(&account, TOKEN).unwrap();
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine {
        label: "box".to_owned(),
        ..RemoteMachine::bridge(id, bridge.address(), Vec::new())
    }];
    let local = FakeDaemon::start(Script::default());
    let mut ui = Harness::open_with(
        name,
        local.target(),
        Some(local),
        Machines {
            settings,
            keychain,
            ..Machines::default()
        },
    );
    wait(&mut ui, "toggle-settled");
    ui.click("toggle-settled");
    wait(&mut ui, "session-box-old");
    ui.click("session-box-old");
    ui.wait_for_session("the replayed history", |session| !session.is_replaying());
    (home, remote, bridge, ui)
}

/// Over a bridge, rho downloads the missing page itself, and sharing goes
/// on with no click. A failed download says so, and Retry gets there.
#[test]
fn guest_setup_downloads_the_missing_page_over_a_bridge() {
    const OFFLINE: GuestInstalls = GuestInstalls::Fails(
        "could not install the guest page: could not reach github.com: connection timed out",
    );
    let (_home, remote, _bridge, mut ui) = open_over_bridge("guest-pack-bridge", OFFLINE, "linux");
    remote.hold(Answers::GuestInstalls);
    open_from_menu(&mut ui, "Share session…");
    ui.settle();
    wait(&mut ui, "share-downloading");
    super::shots(&mut ui, "downloading");
    remote.release(Answers::GuestInstalls);
    wait(&mut ui, "share-retry");
    super::shots(&mut ui, "failed");
    remote.set_guest_installs(GuestInstalls::Works);
    ui.click("share-retry");
    wait(&mut ui, "share-create");
}

/// Where nothing can download the page, the dialog has the line to run
/// there, and Retry goes on once it was run.
#[test]
fn guest_setup_over_a_bridge_to_an_older_rho_gives_the_line_to_run() {
    let (home, _remote, _bridge, mut ui) =
        open_over_bridge("guest-pack-by-hand", GuestInstalls::Missing, "windows");
    open_from_menu(&mut ui, "Share session…");
    ui.settle();
    wait(&mut ui, "share-copy-command");
    super::shots(&mut ui, "windows");
    super::scale_window(&mut ui, 100, (390., 844.));
    super::shots(&mut ui, "windows-narrow");
    ui.click("share-copy-command");
    let copied = ui
        .cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(
        copied.as_deref(),
        Some("irm https://matthewyjiang.github.io/rho-ui/install-guest.ps1 | iex")
    );
    std::fs::create_dir(home.path().join("guest")).unwrap();
    std::fs::write(home.path().join("guest/rho-ui-guest-v1.zip"), "pack").unwrap();
    ui.click("share-retry");
    wait(&mut ui, "share-create");
}

/// Recovering SSH must not revive an old link or leave management waiting forever.
#[cfg(unix)]
#[test]
fn guest_status_after_ssh_stall() {
    use super::reconnect::is_down;

    let (_home, remote, sshd, mut ui) = super::reconnect::open_old_on_box(
        "guest-stall",
        Script {
            guest: Some(Ok(())),
            ..Script::default()
        },
    );
    open_from_menu(&mut ui, "Share session…");
    ui.settle();
    wait(&mut ui, "share-create");
    ui.act(|window, cx| window.input(ORIGIN, cx));
    ui.click("share-create");
    wait(&mut ui, "share-copy");
    let grant = remote.guest_grant().unwrap();
    sshd.unreachable();
    sshd.stall();
    ui.wait_until("stalled", |_, cx, app| is_down(app, cx));
    sshd.resume();
    ui.wait_until("recovered", |_, cx, app| !is_down(app, cx));
    ui.act(|window, _| assert!(!is_visible(window, "share-copy")));
    ui.shot("offline");
    ui.act(|w, cx| w.press("escape", cx));
    ui.settle();
    open_from_menu(&mut ui, "Share session…");
    ui.settle();
    wait(&mut ui, "share-revoke");
    assert_eq!(remote.guest_grant(), Some(grant));
    ui.click("share-revoke");
    ui.click("confirm-ok");
    wait(&mut ui, "share-create");
    assert!(remote.guest_grant().is_none());
}
