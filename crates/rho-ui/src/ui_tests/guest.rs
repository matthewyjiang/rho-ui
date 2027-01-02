use gpui_kit::{test::TestWindowExt as _, ClipboardItem};
use rho_ui_core::{
    fake_daemon::{Answers, FakeDaemon, GuestInstalls, Script},
    GuestAccess,
};

use super::{is_visible, open_from_menu, scale_window, shots, Harness};
use crate::keys::AsPage;

const ORIGIN: &str = "https://guests.example.com";

/// The app with Share open on session "old".
fn open(name: &'static str) -> Harness {
    let mut ui = start(name, Script::default());
    open_from_menu(&mut ui, "Share session…");
    ui.settle();
    ui
}

/// The app on session "old" of a daemon that holds `script`.
fn start(name: &'static str, script: Script) -> Harness {
    let daemon = FakeDaemon::start(script);
    daemon.save_session("another", std::path::Path::new("/w/b"), "Map the coast");
    let mut ui = Harness::start_on(name, daemon, &["s1", "old", "another"]);
    wait(&mut ui, "session-local-old");
    ui.click("session-local-old");
    ui.wait_for_session("attached", |s| !s.is_replaying() && !s.entries().is_empty());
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
    let mut ui = open("guest-share");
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
        let mut ui = open(name);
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
    let mut ui = open("guest-replaced");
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
    let mut ui = open("guest-page");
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

/// Opening Share on a machine without the page guests open downloads it
/// there and goes on to the setup with no click. A failed download says so,
/// and Retry gets there.
#[test]
fn guest_setup_downloads_the_missing_page() {
    let home = tempfile::tempdir().unwrap();
    let mut ui = start(
        "guest-pack",
        Script {
            no_guest_pack: Some("no pack"),
            guest_installs: GuestInstalls::Fails(
                "could not install the guest page: could not reach github.com: connection timed out",
            ),
            ..Script::default()
        },
    );
    ui.fake().set_rho_home(home.path());
    ui.fake().hold(Answers::GuestInstalls);
    open_from_menu(&mut ui, "Share session…");
    ui.settle();
    wait(&mut ui, "share-downloading");
    shots(&mut ui, "downloading");
    ui.fake().release(Answers::GuestInstalls);
    wait(&mut ui, "share-retry");
    shots(&mut ui, "failed");
    ui.fake().set_guest_installs(GuestInstalls::Works);
    ui.click("share-retry");
    wait(&mut ui, "share-create");
}

/// Recovering SSH must not revive an old link or leave management waiting forever.
#[cfg(unix)]
#[test]
fn guest_status_after_ssh_stall() {
    use super::reconnect::is_down;

    let (_home, remote, sshd, mut ui) =
        super::reconnect::open_old_on_box("guest-stall", Script::default());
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
