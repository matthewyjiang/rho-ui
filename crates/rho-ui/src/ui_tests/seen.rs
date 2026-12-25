//! When the app tells a session's daemon that the user looks at it
//! (`rho/session/seen`), which rho also reads as the user coming back.

use rho_ui_core::{
    fake_daemon::{Pose, StreamPart},
    JobFeed, PromptedBy,
};

use super::*;

/// Waits until the daemon heard of `sights` looks at s1.
fn heard(ui: &mut Harness, sights: usize, what: &str) {
    ui.wait_for_daemon(what, |fake| fake.sights("s1") >= sights);
    assert_eq!(ui.fake().sights("s1"), sights, "{what}");
}

/// Opens the other session. A connection's requests arrive in order, so
/// once the daemon hears of that look it has every one of s1.
fn open_the_other(ui: &mut Harness) {
    let before = ui.fake().sights("old");
    ui.click("session-local-old");
    ui.wait_for_daemon("the other session seen", |fake| fake.sights("old") > before);
}

fn the_other_works(ui: &mut Harness) {
    ui.fake().pose("old", Pose::Working);
    ui.wait_until("the other session's turn", |window, _, _| {
        says(window, "session-local-old", "Working")
    });
}

fn come_back(ui: &mut Harness) {
    ui.act(|window, _| window.activate_window());
}

/// The daemon hears of each look once, Done or not: the session opened, a
/// turn ending in view, the focus coming back. It hears of none while the
/// session streams, other sessions work, or the window has no focus.
#[test]
fn each_look_at_a_session_is_told_once() {
    let mut ui = Harness::start("seen", Script::default());
    let s1 = SessionId::from("s1");
    ui.click("session-local-s1");
    heard(&mut ui, 1, "opened, not Done");

    ui.fake().pose("s1", Pose::Working);
    for part in 1..=3 {
        ui.fake().stream(&s1, StreamPart::Reply("more "));
        the_other_works(&mut ui);
        ui.fake().finish("old");
        ui.wait_until("the other session's end", |window, _, _| {
            !says(window, "session-local-old", "Working")
        });
        assert_eq!(ui.fake().sights("s1"), 1, "after part {part}");
    }
    ui.fake().finish("s1");
    heard(&mut ui, 2, "a turn ended in view");

    ui.blur();
    ui.fake().pose("s1", Pose::Working);
    ui.fake().finish("s1");
    ui.wait_for_label("session-local-s1-status", "Done");
    heard(&mut ui, 2, "a turn ended with nobody there");
    come_back(&mut ui);
    heard(&mut ui, 3, "back to it Done");
    ui.blur();
    come_back(&mut ui);
    heard(&mut ui, 4, "back to it, not Done");

    open_the_other(&mut ui);
    ui.click("session-local-s1");
    heard(&mut ui, 5, "switched to, not Done");
    open_the_other(&mut ui);
    assert_eq!(ui.fake().sights("s1"), 5, "no look told twice");
}

/// A look while the connection is gone, as when a phone's page comes back
/// to one its browser dropped, is told once the daemon is back.
#[test]
fn a_look_with_no_connection_is_told_once_it_is_back() {
    let mut ui = Harness::start("seen-offline", Script::default());
    ui.click("session-local-s1");
    heard(&mut ui, 1, "opened");
    ui.blur();
    ui.fake().crash();
    ui.wait_until("the crash", |window, _, _| {
        is_visible(window, "retry-local")
    });
    come_back(&mut ui);
    ui.click("retry-local");
    heard(&mut ui, 2, "back to it, once connected");
    the_other_works(&mut ui);
    open_the_other(&mut ui);
    assert_eq!(ui.fake().sights("s1"), 2, "told once");
}

/// A restored session shows as it was when the app started, so a later turn
/// elsewhere stays Done though the user comes back to the window: a look
/// told then would clear what they haven't been shown. While that turn asks
/// there is no Done to clear, and the look is told.
#[test]
fn a_look_at_an_older_replay_leaves_a_newer_turn_done() {
    let (local, remote) = (restore::machine(), restore::machine());
    keep(&remote, &["s1"]);
    remote.pose("old", Pose::Working);
    remote.finish("old");
    let state = restore::saved(&local, &remote);
    let before = remote.sights("old");
    let mut ui = restore::launch(&local, &remote, &state);
    ui.wait_for_session("the replay", |session| session.entries().len() > 20);
    let app = ui.app.clone();
    let mut sights = 0;
    advance_until(&mut ui, JobFeed::POLL, "the launch told", |ui| {
        let view = ui.cx.update(|cx| app.read(cx).active_session());
        let snapshot = view.is_some_and(|view| ui.cx.update(|cx| view.read(cx).snapshot()));
        sights = remote.sights("old");
        snapshot && sights > before
    });

    ui.blur();
    remote.set_prompted_by("old", PromptedBy::Person);
    remote.pose("old", Pose::Question("Which one?"));
    ui.wait_until("its question", |window, _, _| {
        says(window, "session-box-old", "Needs you")
    });
    come_back(&mut ui);
    sights += 1;
    ui.wait_until("the return to a question told", |_, _, _| {
        remote.sights("old") == sights
    });

    ui.blur();
    remote.pose("old", Pose::Working);
    remote.finish("old");
    ui.wait_for_label("session-box-old-status", "Done");
    come_back(&mut ui);
    ui.click("session-box-s1");
    ui.wait_until("the other session seen", |_, _, _| remote.sights("s1") > 0);
    assert_eq!(remote.sights("old"), sights, "the return isn't told");
    assert!(remote.seen("old").ended_unseen(), "its turn is still Done");
}
