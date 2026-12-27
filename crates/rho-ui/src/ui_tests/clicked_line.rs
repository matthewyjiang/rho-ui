//! A line of the transcript's own that is clicked stays where it is as it
//! opens and shuts: a turn's, a step's, a card's.

use gpui_kit::{InputEvent as _, MouseDownEvent, MouseUpEvent};
use rho_ui_core::fake_daemon::StreamPart::{Reply, Thought, Tool};

use super::{
    agents_tab::tab_to,
    history::tap,
    open_scroll::follows,
    sidebar_keys::{highlighted, press},
    *,
};

const JUMP: &str = "jump-to-latest";

/// Checks that `id` is at `was`, from the window's top.
fn assert_stays(ui: &mut Harness, id: impl Into<ElementId>, was: Pixels, what: &str) {
    let moved = ui.bounds_of(id).top() - was;
    assert!(moved.abs() <= px(1.), "{what}: it moved by {moved}");
}

fn shows(ui: &mut Harness, id: &'static str) -> bool {
    let mut shows = false;
    ui.act(|window, _| shows = is_visible(window, id));
    shows
}

/// At the end of the transcript a finished turn springs open and shut under
/// a still line, clicked or from the keyboard. Open, it takes the end out of
/// view, where the pill goes back to; shut, the end is followed again.
#[test]
fn a_turn_opens_and_shuts_under_a_still_line() {
    let script = Script {
        replay_turns: 3,
        ..Script::default()
    };
    let mut ui = Harness::start("clicked-turn", script);
    ui.open_old_session();
    ui.settle();
    let line = "worked-2";
    let was = ui.bounds_of(line).top();
    let click: fn(&mut Harness) = |ui| ui.click("worked-2");
    let enter: fn(&mut Harness) = |ui| {
        tab_to(ui, "transcript");
        assert_eq!(highlighted(ui).as_deref(), Some("worked-2"));
        press(ui, "enter");
    };
    for (how, toggle) in [("a click", click), ("Enter", enter)] {
        for opens in [true, false] {
            assert_eq!(follows(&mut ui), opens, "{how}: the end is in view");
            toggle(&mut ui);
            for _ in 0..60 {
                assert_stays(&mut ui, line, was, how);
                ui.cx.advance_clock(Duration::from_millis(16));
                ui.frame();
            }
            assert_stays(&mut ui, line, was, how);
            assert_eq!(shows(&mut ui, JUMP), opens, "{how}: the pill");
        }
    }
    ui.click(line);
    advance_until(&mut ui, Duration::from_millis(16), "the pill", |ui| {
        assert_stays(ui, line, was, "opening again");
        shows(ui, JUMP)
    });
    assert!(!follows(&mut ui));
    ui.click(JUMP);
    ui.settle();
    assert!(follows(&mut ui));
}

/// While a turn runs, a step's line stays as it opens. With the end out of
/// view then, the reply isn't followed; with the end still in view, it is.
#[test]
fn a_running_turn_is_followed_on_only_with_its_end_in_view() {
    let mut ui = Harness::start("clicked-running", Script::default());
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("streaming", |session| session.state().is_busy());
    let id = SessionId::from("new-1");
    // Long enough to be parsed in the background: it opens empty.
    let thought = "Every file is read twice.\n\n".repeat(400);
    ui.fake().stream(&id, Thought(&thought));
    let step = "step-line";
    ui.wait_until("the thought", |window, _, _| is_visible(window, step));
    scale_window(&mut ui, 100, (1200., 420.));
    let was = ui.bounds_of(step).top();
    ui.click(step);
    ui.wait_until("its text", |window, _, _| {
        let details = window.try_find("details-1");
        details.is_some_and(|details| details.bounds().size.height > px(100.))
    });
    ui.settle();
    assert_stays(&mut ui, step, was, "the end out of view");
    assert!(!follows(&mut ui));
    let reply = |ui: &mut Harness, lines: usize| {
        let lines = "A line of the reply.\n\n".repeat(lines);
        ui.fake().stream(&id, Reply(&lines));
        ui.wait_for_session("the reply", |session| {
            matches!(session.entries().last(), Some(Entry::Agent(reply)) if reply.text().contains(&lines))
        });
        ui.settle();
    };
    reply(&mut ui, 1);
    assert_stays(&mut ui, step, was, "as the reply begins");

    scale_window(&mut ui, 100, (1200., 1600.));
    let was = ui.bounds_of(step).top();
    for _ in 0..2 {
        ui.click(step);
        ui.settle();
        assert_stays(&mut ui, step, was, "the end in view");
        assert!(follows(&mut ui));
    }
    reply(&mut ui, 100);
    assert!(follows(&mut ui), "the reply is followed");
}

/// A file in an open step's diff opens under its still header too.
#[test]
fn a_diffs_file_opens_under_its_still_header() {
    let mut ui = Harness::start("clicked-file", Script::default());
    replied(&mut ui); // More than the view holds.
    ui.send("stream");
    ui.wait_for_session("streaming", |session| session.state().is_busy());
    ui.fake().stream(&SessionId::from("new-1"), Tool);
    ui.wait_until("the step", |window, _, _| is_visible(window, "step-line"));
    ui.settle();
    ui.click("step-line");
    ui.settle();
    ui.click(JUMP);
    ui.settle();
    let file = "collapse-file";
    ui.click(file);
    ui.settle();
    let was = ui.bounds_of(file).top();
    assert!(follows(&mut ui), "shut, the end is in view");
    // Kit says so in an event, which comes before the next frame, but after
    // the one its click helper draws itself.
    let position = ui.bounds_of(file).center();
    ui.act(|window, cx| {
        let down = MouseDownEvent {
            position,
            click_count: 1,
            ..MouseDownEvent::default()
        };
        let up = MouseUpEvent {
            position,
            click_count: 1,
            ..MouseUpEvent::default()
        };
        window.dispatch_event(down.to_platform_input(), cx);
        window.dispatch_event(up.to_platform_input(), cx);
    });
    ui.settle();
    assert_stays(&mut ui, file, was, "the file's header");
    assert!(!follows(&mut ui), "open, it isn't");
}

/// On a phone, a finger on a card moves no title: not the one it is on, nor,
/// as it goes to another card, that one's. What a card shows under it comes
/// only as it opens.
#[test]
fn a_tap_on_a_phone_moves_no_cards_title() {
    let script = Script {
        old_cards: true,
        ..Script::default()
    };
    let mut ui = Harness::start("clicked-phone", script);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_session("the replayed cards", |session| {
        !session.is_replaying() && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    for (percent, width) in [(100, 320.), (100, 360.), (100, 390.), (125, 390.)] {
        scale_window(&mut ui, percent, (width, 1600.));
        for card in ["card-n-test-line-0", "card-n-question-line-0"] {
            let was = ui.bounds_of(card);
            for does in ["opens", "shuts"] {
                tap(&mut ui, &card.into());
                ui.settle();
                let now = ui.bounds_of(card);
                assert_eq!(now.origin, was.origin, "{card} {does} at {width} px");
                assert_eq!(now.size.height, was.size.height, "{card} {does}");
            }
        }
    }
}
