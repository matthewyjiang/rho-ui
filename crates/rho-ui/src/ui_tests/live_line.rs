//! What a running turn leaves of the transcript as it ends, and the button
//! that says so over it.

use std::collections::BTreeMap;

use gpui_kit::{point, InputEvent as _, ScrollDelta, ScrollEvent};
use rho_ui_core::fake_daemon::StreamPart;

use super::older::places;
use super::*;

const SESSION: &str = "new-1";

/// Where the person reads as the turn ends.
#[derive(Clone, Copy, Debug)]
enum Reads {
    /// The turn's prompt, and what follows it.
    Prompt,
    /// In the turn, its prompt out of view.
    Steps,
    /// The turn before.
    Earlier,
}

pub(super) fn long(what: &str) -> String {
    let lines = (1..=30).map(|n| format!("{what} {n}: every file is read twice."));
    lines.collect::<Vec<_>>().join("\n\n")
}

/// Turns the wheel over the transcript, up if positive.
pub(super) fn wheel(ui: &mut Harness, up: f32) {
    let position = ui.bounds_of("transcript").center();
    ui.act(|window, cx| {
        let turn = ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(up))),
            ..ScrollEvent::default()
        };
        window.dispatch_event(turn.to_platform_input(), cx);
    });
    ui.settle();
}

pub(super) fn is_seen(ui: &mut Harness, id: &'static str) -> bool {
    let mut seen = false;
    ui.act(|window, _| seen = is_visible(window, id));
    seen
}

/// A session whose second turn runs: it wrote a long message, then ran
/// commands. Its entries: a prompt, a long reply, the second prompt, the
/// message, and steps.
fn working(name: &'static str) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    let id = SessionId::from(SESSION);
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("the first turn", |session| session.state().is_busy());
    let first = long("First");
    ui.fake().stream(&id, StreamPart::Reply(&first));
    ui.fake().stream(&id, StreamPart::Done(&first));
    ui.wait_for_session("its end", |session| session.state() == &RunState::Idle);
    ui.send("stream");
    ui.wait_for_session("the second turn", |session| session.state().is_busy());
    ui.fake().stream(&id, StreamPart::Reply(&long("Second")));
    ui.fake().work(SESSION, 4);
    ui.wait_for_session("its steps", |session| {
        matches!(session.entries().last(), Some(Entry::Tool(tool)) if tool.status() == ToolStatus::Done)
    });
    ui.settle();
    ui.settle();
    ui
}

/// Ends the turn as the person reads above its end, and says where what they
/// read was and is.
fn end(ui: &mut Harness, part: StreamPart<'_>) -> [BTreeMap<usize, Pixels>; 2] {
    let was = places(ui);
    ui.fake().stream(&SessionId::from(SESSION), part);
    ui.wait_for_session("the end", |session| !session.state().is_busy());
    ui.settle();
    ui.settle();
    [was, places(ui)]
}

/// What is read stays where it is as a turn ends, wherever that is; the
/// turn's line then comes once it moves nothing, and folds what was kept.
#[test]
fn what_is_read_stays_as_its_turn_ends() {
    for reads in [Reads::Prompt, Reads::Steps, Reads::Earlier] {
        let mut ui = working("live-line-reads");
        // How far below the transcript's top the second prompt is then.
        let down = match reads {
            Reads::Prompt => 100.,
            Reads::Steps => -200.,
            Reads::Earlier => 5000.,
        };
        for _ in 0..40 {
            if is_seen(&mut ui, "user-2") {
                break;
            }
            wheel(&mut ui, 200.);
        }
        let at = ui.bounds_of("user-2").top() - ui.bounds_of("transcript").top();
        wheel(&mut ui, down - f32::from(at));
        let [was, is] = end(&mut ui, StreamPart::Done(""));
        assert!(!was.is_empty(), "{reads:?}");
        assert_eq!(was, is, "{reads:?}");
        if matches!(reads, Reads::Prompt) {
            assert!(!is_seen(&mut ui, "worked-1"), "it would push");
            wheel(&mut ui, -300.);
            let passed = places(&mut ui);
            ui.settle();
            assert_eq!(passed, places(&mut ui), "the line came out of view");
            wheel(&mut ui, 300.);
            assert!(is_seen(&mut ui, "worked-1"));
            // The message, by how many entries there are from it on.
            let message = ui.session().entries().len() - 3;
            let back = places(&mut ui);
            assert_eq!(back[&message], was[&message], "and moved nothing below");
        }
        if matches!(reads, Reads::Prompt | Reads::Steps) {
            wheel(&mut ui, 300.);
            ui.toggle_turn("worked-1");
            ui.settle();
            assert!(!is_seen(&mut ui, "reply-3"), "{reads:?}: folded");
        }
    }
}

/// What is read in a running turn stays where it is as the session is followed
/// again, which doesn't say at first whether the turn still runs.
#[test]
fn what_is_read_stays_as_the_session_is_followed_again() {
    let mut ui = working("live-line-again");
    wheel(&mut ui, 300.);
    let was = places(&mut ui);
    let id = SessionId::from(SESSION);
    let attached = ui.fake().attaches(SESSION);
    ui.fake().fall_behind(&id);
    ui.wait_for_daemon("the session attached again", |fake| {
        fake.attaches(SESSION) > attached
    });
    ui.wait_for_session("the session caught up", |session| {
        !session.is_replaying() && session.state().is_busy()
    });
    ui.settle();
    ui.settle();
    assert_eq!(places(&mut ui), was);
}

/// An open step's output stays scrolled as its turn ends.
#[test]
fn a_scrolled_output_stays_as_its_turn_ends() {
    let mut ui = working("live-line-output");
    ui.click("work-summary");
    ui.settle();
    ui.click("jump-to-latest");
    ui.settle();
    let command =
        |entry: &Entry| matches!(entry, Entry::Tool(tool) if tool.label().contains("walk("));
    let command = ui.session().entries().iter().rposition(command);
    let command = command.expect("a command");
    let step = ui.entry_id("step", command);
    ui.act(|window, cx| window.within(step).click("step-line", cx));
    ui.settle();
    ui.click("jump-to-latest");
    ui.settle();
    wheel(&mut ui, 60.);
    let output = ui.entry_id("output", command);
    let text = ui.entry_id("output-text", command);
    ui.act(|window, cx| {
        let down = ScrollDelta::Pixels(point(px(0.), px(-30.)));
        window.scroll(output.clone(), down, cx);
    });
    let place = |ui: &mut Harness| [output.clone(), text.clone()].map(|id| ui.bounds_of(id).top());
    let was = place(&mut ui);
    assert!(was[1] < was[0], "scrolled: {was:?}");
    end(&mut ui, StreamPart::Done(""));
    assert_eq!(place(&mut ui), was);
    let row = ui.bounds_of("work-4");
    let top = ui.bounds_of("transcript").top();
    ui.act(|window, cx| {
        let up = ScrollDelta::Pixels(point(px(0.), top - row.top()));
        window.scroll("transcript", up, cx);
    });
    ui.settle();
    assert!(is_seen(&mut ui, "step-4"));
    assert!(!is_seen(&mut ui, "work-summary"));
}

/// A message the person sends takes them to the end, which then stays in view
/// as the answer comes.
#[test]
fn a_sent_message_goes_to_the_end_and_follows_it() {
    let mut ui = working("send-to-end");
    let id = SessionId::from(SESSION);
    end(&mut ui, StreamPart::Done(""));
    wheel(&mut ui, 600.);
    assert!(is_seen(&mut ui, "jump-to-latest"), "scrolled up");
    ui.send("stream");
    ui.wait_for_session("the third turn", |session| session.state().is_busy());
    ui.settle();
    assert!(!is_seen(&mut ui, "jump-to-latest"), "sent");
    ui.fake().stream(&id, StreamPart::Reply(&long("Third")));
    ui.wait_for_session("the answer", |session| {
        matches!(session.entries().last(), Some(Entry::Agent(reply)) if reply.text().contains("Third"))
    });
    ui.settle();
    assert!(
        !is_seen(&mut ui, "jump-to-latest"),
        "the answer is followed"
    );
}

/// Read above its end, a turn at work says so on the button that goes there,
/// and that it is done until the person goes; one that failed doesn't.
#[test]
fn the_button_to_the_latest_says_what_the_turn_does() {
    let mut ui = working("live-line-pill");
    let says = |ui: &mut Harness| ui.label("jump-to-latest").unwrap_or_default();
    assert!(is_seen(&mut ui, "live-line"));
    assert!(!is_seen(&mut ui, "jump-to-latest"));
    wheel(&mut ui, 600.);
    assert!(!is_seen(&mut ui, "live-line"));
    assert!(says(&mut ui).ends_with("Working"), "{}", says(&mut ui));
    shots(&mut ui, "working");
    end(&mut ui, StreamPart::Done(""));
    assert!(says(&mut ui).ends_with("Done"), "{}", says(&mut ui));
    shots(&mut ui, "done");
    ui.click("jump-to-latest");
    ui.settle();
    ui.settle();
    assert!(!is_seen(&mut ui, "jump-to-latest"), "at the end");
    wheel(&mut ui, 600.);
    let plain = says(&mut ui);
    assert!(!plain.ends_with("Done"), "{plain}");

    ui.send("stream");
    ui.wait_for_session("the next turn", |session| session.state().is_busy());
    ui.settle();
    wheel(&mut ui, 600.);
    end(&mut ui, StreamPart::Failed);
    assert_eq!(says(&mut ui), plain, "a failed turn isn't done");
}

/// The pixels of the square at the start of `id`, as tall as it is.
fn start_of(ui: &mut Harness, id: &'static str) -> image::RgbaImage {
    ui.frame();
    let at = ui.bounds_of(id);
    let scale = (ui.cx)
        .update_window(ui.window, |_, window, _| window.scale_factor())
        .expect("window is open");
    let shown = (ui.cx)
        .capture_screenshot(ui.window)
        .expect("the window renders offscreen");
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a length in the window is a small positive number"
    )]
    let device = |side: Pixels| (f32::from(side) * scale) as u32;
    let side = device(at.size.height);
    image::imageops::crop_imm(&shown, device(at.left()), device(at.top()), side, side).to_image()
}

/// The mark of a turn at work turns, in its line and on the button.
#[test]
fn the_mark_of_a_turn_at_work_turns() {
    let mut ui = working("live-line-mark");
    for id in ["live-line", "jump-to-latest"] {
        let before = start_of(&mut ui, id);
        // A quarter turn.
        ui.cx.advance_clock(Duration::from_millis(350));
        assert!(before != start_of(&mut ui, id), "{id}'s mark stands still");
        wheel(&mut ui, 600.);
        ui.settle();
    }
}

/// Opening the turn reveals the steps on both sides of an update without
/// asking the reader to open each group separately.
#[test]
fn one_line_opens_work_across_an_update() {
    let mut ui = Harness::start("work-update", Script::default());
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("the turn", |session| session.state().is_busy());
    let id = SessionId::from(SESSION);
    ui.fake()
        .stream(&id, StreamPart::Thought("Check the path."));
    ui.fake().stream(&id, StreamPart::Tool);
    ui.fake()
        .stream(&id, StreamPart::Reply("I'll check the callers too."));
    ui.fake().work(SESSION, 1);
    end(&mut ui, StreamPart::Done(""));
    ui.toggle_turn("worked-0");
    ui.act(|window, _| {
        for id in ["step-2", "reply-3", "step-4"] {
            assert!(is_visible(window, id), "missing {id}");
        }
        assert!(!is_visible(window, "work-summary"));
    });
}

/// The turn line replaces the running summary without moving the answer or
/// undoing the reader's choice to close the steps.
#[test]
fn the_turn_line_takes_over_the_running_fold() {
    for open in [false, true] {
        let mut ui = Harness::start("work-reading", Script::default());
        new_session_with(&mut ui, "stream");
        ui.wait_for_session("the turn", |session| session.state().is_busy());
        let id = SessionId::from(SESSION);
        ui.fake().work(SESSION, 1);
        let answer = long("Answer");
        ui.fake().stream(&id, StreamPart::Reply(&answer));
        ui.wait_for_session("the answer", |session| {
            matches!(session.entries().last(), Some(Entry::Agent(reply)) if reply.text() == answer)
        });
        ui.settle();
        super::surfaces::scroll(&mut ui, |list, cx| {
            list.scroll_to_item(0, cx);
        });
        ui.settle();
        ui.click("work-summary");
        ui.settle();
        if !open {
            ui.click("work-summary");
            ui.settle();
        }
        let was = ui.bounds_of("reply-6").top();
        end(&mut ui, StreamPart::Done(&answer));
        assert_eq!(ui.bounds_of("reply-6").top(), was);
        assert!(is_seen(&mut ui, "worked-0"));
        assert!(!is_seen(&mut ui, "work-summary"));
        assert_eq!(is_seen(&mut ui, "step-1"), open);
        ui.toggle_turn("worked-0");
        assert_eq!(is_seen(&mut ui, "step-1"), !open);
    }
}
