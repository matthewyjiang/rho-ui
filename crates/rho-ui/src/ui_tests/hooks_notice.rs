//! The notice above the composer that a session's project has hooks that
//! don't run: `session_view/hooks_notice.rs`.

use gpui_kit::component::{Theme, ThemeMode};
use rho_ui_core::{
    fake_daemon::{Answers, Delivered, ProjectHooks, StreamPart, HOOKS_OFF},
    HookTrust,
};

use super::*;

const NOTICE: &str = "hooks-notice";

/// Opens "old".
fn open_old(ui: &mut Harness) {
    ui.click("session-local-old");
    ui.wait_for_session("old open", |session| session.id().as_str() == "old");
    ui.settle();
}

fn skips_hooks(ui: &mut Harness) {
    ui.wait_until("its hooks read as skipped", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).skips_hooks())
    });
    ui.settle();
}

fn stands(ui: &mut Harness) -> bool {
    ui.cx
        .update_window(ui.window, |_, window, _| is_visible(window, NOTICE))
        .expect("window is open")
}

/// Sends a message, and waits for its turn to end.
fn run_turn(ui: &mut Harness) {
    let before = ui.session().entries().len();
    ui.send("move");
    ui.wait_for_session("the turn's end", |session| {
        session.state() == &RunState::Idle
            && (session.entries().iter().skip(before)).any(|entry| matches!(entry, Entry::Agent(_)))
    });
    ui.settle();
}

/// The notice in the light and the dark theme, at 1200x800 and on a phone.
fn shots(ui: &mut Harness) {
    for (size, bounds) in [("desktop", (1200., 800.)), ("phone", (390., 844.))] {
        scale_window(ui, 100, bounds);
        for (theme, mode) in [("light", ThemeMode::Light), ("dark", ThemeMode::Dark)] {
            ui.act(|window, cx| Theme::change(mode, Some(window), cx));
            ui.settle();
            ui.shot(&format!("{size}-{theme}"));
        }
    }
    scale_window(ui, 100, (1200., 800.));
    ui.settle();
}

/// Rho's card that hooks are off shows as the notice alone, even before
/// they are read. Its button asks what the switch does. Trusted, as the
/// daemon says then, it goes.
#[test]
fn the_hooks_notice_trusts_them_once_asked() {
    let mut ui = Harness::start("hooks-notice", Script::default());
    let old = SessionId::from("old");
    ui.fake().set_hooks_file(&old, ProjectHooks::Untrusted);
    ui.fake().hold(Answers::Reports);
    open_old(&mut ui);
    assert!(!stands(&mut ui), "nothing says they are off");
    ui.fake()
        .deliver_messages(&old, &[Delivered::Card(&HOOKS_OFF)], "Done.");
    ui.wait_for_session("the card, and the reply after it", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
            && (session.entries().iter()).any(|entry| matches!(entry, Entry::Notice(_)))
    });
    ui.settle();
    let labels = ui.labels_seen();
    assert!(!labels.contains(HOOKS_OFF.title), "{labels}");
    assert!(stands(&mut ui), "the card says it");
    ui.fake().release(Answers::Reports);
    skips_hooks(&mut ui);
    assert!(stands(&mut ui));
    let read_out = ui
        .cx
        .update_window(ui.window, |_, window, _| {
            (window.find_all_by_role(gpui_kit::Role::Alert).iter())
                .any(|alert| alert.label() == Some("Project hooks are off"))
        })
        .expect("window is open");
    assert!(read_out, "a screen reader says why there is a button");
    shots(&mut ui);

    ui.click("hooks-notice-trust");
    shot_dialog(&mut ui, "Trust hooks", "asks");
    ui.click("confirm-cancel");
    configured::wait_gone(&mut ui, "confirm-cancel");
    assert!(stands(&mut ui), "Cancel leaves them off");
    ui.click("hooks-notice-trust");
    shot_dialog(&mut ui, "Trust hooks", "asks-again");
    ui.click("confirm-ok");
    ui.wait_until("no notice once trusted", |window, _, _| {
        !is_visible(window, NOTICE)
    });
}

/// A session opened while its turn runs, which Rho reports no hooks of then,
/// shows the notice once that ends. It goes once someone, here another
/// client, turns the trust off: that is an answer too.
#[test]
fn the_hooks_notice_comes_to_a_session_opened_in_its_turn() {
    let mut ui = Harness::start("hooks-notice-turn", Script::default());
    let old = SessionId::from("old");
    ui.fake().set_hooks_file(&old, ProjectHooks::Untrusted);
    open_old(&mut ui);
    ui.send("stream");
    ui.wait_for_session("the turn", |session| session.state().is_busy());

    let mut ui = ui.reopen("hooks-notice-turn-reopened");
    open_old(&mut ui);
    ui.wait_for_session("its turn", |session| session.state().is_busy());
    ui.settle();
    assert!(!stands(&mut ui), "nothing says they are off");
    ui.fake().stream(&old, StreamPart::Done("Done."));
    ui.wait_until("the notice after the turn", |window, _, _| {
        is_visible(window, NOTICE)
    });

    ui.fake().trust_hooks(HookTrust::Untrusted);
    ui.wait_until("no notice once turned off", |window, _, _| {
        !is_visible(window, NOTICE)
    });
}

/// The conversation stays where it is as the notice comes and goes: over a
/// long one it waits for the next message, and closed it leaves its room
/// until the one after. It doesn't come back to that session, even once the
/// app starts again.
#[test]
fn the_hooks_notice_never_moves_the_conversation() {
    let script = Script {
        replay_turns: 12,
        ..Script::default()
    };
    let mut ui = Harness::start("hooks-notice-long", script);
    let old = SessionId::from("old");
    open_old(&mut ui);
    // Its hooks are read again as a turn ends.
    ui.fake().set_hooks_file(&old, ProjectHooks::Untrusted);
    ui.fake()
        .deliver_messages(&old, &[Delivered::Card(&HOOKS_OFF)], "Done.");
    skips_hooks(&mut ui);
    assert!(!stands(&mut ui), "it would move what is read");
    live_line::wheel(&mut ui, 300.);
    run_turn(&mut ui);
    assert!(
        !stands(&mut ui),
        "a message scrolls nothing read further up"
    );
    ui.click("jump-to-latest");
    ui.settle();

    run_turn(&mut ui);
    assert!(stands(&mut ui), "it comes with the next message");
    let read = older::places(&mut ui);
    ui.click("hooks-notice-close");
    ui.settle();
    assert!(!stands(&mut ui));
    assert_eq!(older::places(&mut ui), read, "closing it moves nothing");
    let before = ui.bounds_of("transcript").size.height;
    run_turn(&mut ui);
    assert!(
        ui.bounds_of("transcript").size.height > before,
        "its room goes with the next message"
    );

    let mut ui = ui.reopen("hooks-notice-closed");
    open_old(&mut ui);
    skips_hooks(&mut ui);
    run_turn(&mut ui);
    assert!(!stands(&mut ui), "closed for good in this session");
}
