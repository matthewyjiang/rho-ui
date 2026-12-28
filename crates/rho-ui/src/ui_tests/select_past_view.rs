//! A selection that runs past the transcript's rows in view
//! (`session_view/held_rows.rs`).

use gpui_kit::base::TextSelection;
use gpui_kit::{
    point, InputEvent as _, Modifiers, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Point,
    ScrollDelta, ScrollEvent,
};
use rho_ui_core::fake_daemon::{
    tree_start, tree_turn,
    StreamPart::{self, Done, Reply},
};
use rho_ui_core::TreeNodeId;

use super::older::{check_landing, open_paused, Case, Scrolls};
use super::*;

const COPY: &str = if cfg!(target_os = "macos") {
    "cmd-c"
} else {
    "ctrl-c"
};

/// A reply of several parts, each a text of its own, whose middle holds
/// what copies other than it is written.
fn long_reply() -> String {
    let prose = |name: &str| {
        let lines = (1..=14).map(|n| {
            format!("{name} {n}: the build reads every file twice, once for its hash and once to compile it, so a cold run takes about as long as two warm ones.")
        });
        lines.collect::<Vec<_>>().join("\n\n")
    };
    let rich =
        "- one **bold** item\n- two, with [a link](https://example.com/a)\n  - nested `code`\n\n\
        | File | Lines |\n|---|---|\n| src/a.rs | 12 |\n| src/b.rs | 7 |\n| | none |\n| src/c.rs | |\n\n\
        ```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n\n\
        > Quoted, *twice*.";
    [
        prose("First"),
        prose("Second"),
        rich.to_owned(),
        prose("Third"),
        prose("Last"),
    ]
    .join("\n\n")
}

/// The app with [`long_reply`] in a new session, in a window `height` tall.
fn open(name: &'static str, height: f32) -> Harness {
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    let machines = Machines {
        window: Some(size(px(1200.), px(height))),
        ..Machines::default()
    };
    let mut ui = Harness::open_with(name, daemon.target(), Some(daemon), machines);
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("the turn", |session| session.state().is_busy());
    ui
}

fn finish(ui: &mut Harness, reply: &str) {
    ui.fake().stream(&SessionId::from("new-1"), Done(reply));
    ui.wait_for_session("the reply", |session| session.state() == &RunState::Idle);
    ui.settle();
}

/// The element of the reply's part `part`.
fn part_id(part: usize) -> String {
    match part {
        0 => "reply-1-text".to_owned(),
        part => format!("reply-1-{part}-text"),
    }
}

/// Just inside the first letter of part 0, once it is in view.
fn first_letter(ui: &mut Harness) -> Option<Point<Pixels>> {
    let bounds = seen(ui, 0)?;
    (bounds.top() > px(44.)).then(|| bounds.origin + point(px(1.), px(8.)))
}

fn seen(ui: &mut Harness, part: usize) -> Option<Bounds<Pixels>> {
    let id = SharedString::from(part_id(part));
    let mut bounds = None;
    ui.act(|window, _| bounds = window.try_find(id).map(|text| text.bounds()));
    bounds
}

/// Right of the last letter of part `last`, once its line is in view.
fn last_letter(ui: &mut Harness, last: usize) -> Option<Point<Pixels>> {
    let bounds = seen(ui, last)?;
    // Right of its last letter, and still in the text's own box, which ends
    // before the lane beside it: Kit scrolls no drag that began outside one.
    let end = point(
        bounds.left() + bounds.size.width * 0.9,
        bounds.bottom() - px(8.),
    );
    // The transcript ends 57 px above the send button.
    (end.y < ui.bounds_of("composer-send").top() - px(60.)).then_some(end)
}

pub(super) fn wheel(ui: &mut Harness, pixels: f32) {
    ui.act(|window, cx| turn_wheel(pixels, window, cx));
}

pub(super) fn turn_wheel(pixels: f32, window: &mut Window, cx: &mut App) {
    let event = ScrollEvent {
        position: point(px(700.), px(300.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(pixels))),
        ..Default::default()
    };
    window.dispatch_event(event.to_platform_input(), cx);
}

/// Turns the wheel by `pixels` until `there` is in view.
pub(super) fn wheel_until(
    ui: &mut Harness,
    pixels: f32,
    there: impl Fn(&mut Harness) -> Option<Point<Pixels>>,
) -> Point<Pixels> {
    // The reply is some 5,000 px tall.
    for _ in 0..100 {
        if let Some(there) = there(ui) {
            return there;
        }
        wheel(ui, pixels);
    }
    ui.shot("stuck");
    panic!("the wheel stopped before the other end");
}

/// The first letter below `at`, at `at` or right of it. The pointer ends
/// there.
pub(super) fn letter_below(ui: &mut Harness, at: Point<Pixels>) -> Point<Pixels> {
    let mut points = (0..60u8).flat_map(|down| {
        (0..6u8).map(move |right| at + point(px(60.) * f32::from(right), px(6.) * f32::from(down)))
    });
    let mut letter = None;
    ui.act(|window, cx| {
        letter = points.find(|&position| {
            // Kit answers for where the pointer is. Its `pointer_move` would
            // draw a frame for each point.
            let moved = MouseMoveEvent {
                position,
                ..MouseMoveEvent::default()
            };
            window.dispatch_event(moved.to_platform_input(), cx);
            TextSelection::is_selectable_at(position, window, cx)
        });
    });
    letter.unwrap_or_else(|| {
        ui.shot("no-letter");
        panic!("there is no text below {at:?}")
    })
}

fn click_at(ui: &mut Harness, at: Point<Pixels>, modifiers: Modifiers) {
    clicks_at(ui, at, modifiers, 1);
}

pub(super) fn clicks_at(
    ui: &mut Harness,
    at: Point<Pixels>,
    modifiers: Modifiers,
    click_count: usize,
) {
    ui.act(|window, cx| {
        let down = MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers,
            click_count,
            first_mouse: false,
        };
        window.dispatch_event(down.to_platform_input(), cx);
        // At once, as a trackpad's tap: `pointer_up` draws a frame first.
        let up = MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers,
            click_count,
        };
        window.dispatch_event(up.to_platform_input(), cx);
    });
}

/// `text` but for its white space: Kit copies an empty table cell as a space or
/// as nothing, by whether the table was painted.
fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn copied(ui: &mut Harness) -> String {
    ui.act(|window, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("nothing".to_owned()));
        window.press("secondary-c", cx);
    });
    ui.cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .expect("the clipboard holds text")
}

/// What Copy gives one frame after the wheel turned by `pixels`.
fn copied_moving(ui: &mut Harness, pixels: f32) -> String {
    let step = |ui: &mut Harness, act: &mut dyn FnMut(&mut Window, &mut App)| {
        let acted = ui
            .cx
            .update_window(ui.window, |_, window, cx| act(window, cx));
        acted.expect("window is open");
    };
    step(ui, &mut |window, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("nothing".to_owned()));
        turn_wheel(pixels, window, cx);
        window.render_frame(cx);
    });
    step(ui, &mut |window, cx| {
        let key = gpui_kit::Keystroke::parse(COPY).expect("a key");
        window.dispatch_keystroke(key, cx);
    });
    let text = ui.cx.update(|cx| cx.read_from_clipboard()?.text());
    text.expect("the clipboard holds text")
}

/// Holds the button at `at`, over an edge, until `there` is in view.
fn hold_until(
    ui: &mut Harness,
    at: Point<Pixels>,
    there: impl Fn(&mut Harness) -> Option<Point<Pixels>>,
) -> Point<Pixels> {
    ui.act(|window, cx| window.pointer_move(at, Some(MouseButton::Left), cx));
    // At 12 px or more a tick, 1,000 ticks are twice the reply's height.
    for _ in 0..1000 {
        if let Some(there) = there(ui) {
            return there;
        }
        ui.cx.advance_clock(Duration::from_millis(16));
        ui.frame();
    }
    ui.shot("stuck");
    panic!("the transcript stopped before the other end");
}

/// A drag held past an edge, and a Shift+click after scrolling, select all
/// the way: Copy gives what it gives in a window that shows the whole
/// reply, to the letter, and "Add to prompt" goes and comes with the text.
#[test]
fn a_selection_runs_past_the_rows_in_view() {
    let reply = long_reply();
    let last = crate::parts::split(&reply).len() - 1;
    assert!(last >= 3, "the reply is {} parts", last + 1);

    let mut tall = open("select-whole", 6000.);
    finish(&mut tall, &reply);
    let from = first_letter(&mut tall).expect("all of it shows");
    let to = last_letter(&mut tall, last).expect("all of it shows");
    tall.act(|window, cx| window.drag(from, to, cx));
    let whole = copied(&mut tall);
    assert!(whole.starts_with("First 1:") && whole.ends_with("two warm ones."));
    drop(tall);

    let mut ui = open("select-past", 800.);
    finish(&mut ui, &reply);

    // Up, let go over the title bar.
    let end = last_letter(&mut ui, last).expect("the reply's end shows");
    ui.act(|window, cx| {
        window.pointer_down(end, MouseButton::Left, cx);
        // Kit selects once the drag has touched a letter: `end` is right of
        // the last one, and the pointer leaves left of the text.
        let letter = point(px(500.), end.y);
        window.pointer_move(letter, Some(MouseButton::Left), cx);
    });
    let above = point(px(300.), px(5.));
    hold_until(&mut ui, above, first_letter);
    ui.act(|window, cx| window.pointer_up(above, MouseButton::Left, cx));
    // The pointer may have passed the prompt above the reply too.
    let up = copied(&mut ui);
    let reply_part = up.strip_prefix("stream").unwrap_or(&up).trim_start();
    assert_eq!(reply_part, whole, "dragged up");
    ui.act(|window, _| {
        let button = window.find("add-to-prompt").bounds();
        assert!(
            button.top() > above.y,
            "the button is at {button:?}, over the title bar"
        );
    });
    ui.shot("up");

    // Up to the gap above part 1, whose letters are all that is selected, and
    // all but the last part scrolled away: part 0 holds the end, selected not.
    let end = wheel_until(&mut ui, -400., |ui| last_letter(ui, last));
    ui.act(|window, cx| {
        window.pointer_down(end, MouseButton::Left, cx);
        window.pointer_move(point(px(500.), end.y), Some(MouseButton::Left), cx);
    });
    let gap = |ui: &mut Harness| {
        let top = seen(ui, 1)?.top();
        (top > px(100.)).then(|| point(px(500.), top - px(4.)))
    };
    let gap = hold_until(&mut ui, above, gap);
    ui.act(|window, cx| {
        window.pointer_move(gap, Some(MouseButton::Left), cx);
        window.pointer_up(gap, MouseButton::Left, cx);
    });
    let near = copied(&mut ui);
    assert!(
        near.starts_with("Second"),
        "copied from {:?}",
        near.get(..20)
    );
    wheel_until(&mut ui, -400., |ui| last_letter(ui, last));
    let far = copied(&mut ui);
    assert_eq!(words(&far), words(&near), "with part 1 scrolled away");
    wheel_until(&mut ui, 400., first_letter);

    // Down, let go on the last letter. Scrolling takes the button off the
    // first one.
    wheel(&mut ui, 400.);
    let start = first_letter(&mut ui).expect("the reply's start shows");
    ui.act(|window, cx| window.pointer_down(start, MouseButton::Left, cx));
    let end = hold_until(&mut ui, point(px(300.), px(795.)), |ui| {
        last_letter(ui, last)
    });
    ui.act(|window, cx| {
        window.pointer_move(end, Some(MouseButton::Left), cx);
        window.pointer_up(end, MouseButton::Left, cx);
    });
    assert_eq!(copied(&mut ui), whole, "dragged down");

    // A click at one end, then Shift and a click at the other.
    let start = wheel_until(&mut ui, 400., first_letter);
    click_at(&mut ui, start, Modifiers::none());
    let end = wheel_until(&mut ui, -400., |ui| last_letter(ui, last));
    click_at(&mut ui, end, Modifiers::shift());
    assert_eq!(copied(&mut ui), whole, "Shift+click");

    wheel(&mut ui, 100.);
    ui.act(|window, _| assert!(!is_visible(window, "add-to-prompt"), "gone as it scrolls"));
    ui.cx.advance_clock(Duration::from_millis(500));
    ui.wait_until("the button, once it rests", |window, _, _| {
        is_visible(window, "add-to-prompt")
    });
    ui.shot("rests");
    ui.click("add-to-prompt");
    let app = ui.app.clone();
    let quoted = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).composer_prompt(cx).text().to_owned()
    });
    let lines: Vec<_> = quoted
        .lines()
        .map(|line| line.trim_start_matches('>').trim())
        .collect();
    let expected: Vec<_> = whole.lines().map(str::trim).collect();
    assert_eq!(lines, expected);
}

/// Up with Shift from before a part's first letter, which selects none of that
/// part: what lies between is copied all the same.
#[test]
fn a_shift_click_far_above_a_first_letter_copies_what_is_between() {
    let reply = long_reply();
    let last = crate::parts::split(&reply).len() - 1;
    let mut ui = open("select-above", 800.);
    finish(&mut ui, &reply);
    wheel_until(&mut ui, 400., first_letter);
    let start = wheel_until(&mut ui, -300., |ui| {
        let start = seen(ui, last)?.origin + point(px(1.), px(8.));
        (start.y > px(100.) && start.y < px(500.)).then_some(start)
    });
    click_at(&mut ui, start, Modifiers::none());
    let first = wheel_until(&mut ui, 400., first_letter);
    click_at(&mut ui, first, Modifiers::shift());
    let text = copied(&mut ui);
    assert!(
        text.starts_with("First 1:") && text.contains("Second 7:") && !text.contains("Last 14:"),
        "copied {text:?}"
    );
}

/// Copy takes no message that Kit left out though it lies between two presses:
/// a drag from a table cell stays in the cell, and a click on no text leaves
/// nothing for Shift+click to go on from.
#[test]
fn copy_takes_no_message_that_is_not_selected() {
    let head = "Files that a cold build reads";
    let reply = format!(
        "| {head} | Lines |\n|---|---|\n| a | 1 |\n\n{}",
        long_reply()
    );
    let last = crate::parts::split(&reply).len() - 1;
    let mut ui = open("select-less", 800.);
    finish(&mut ui, &reply);

    let start = wheel_until(&mut ui, 400., first_letter);
    let cell = start + point(px(60.), px(10.));
    ui.act(|window, cx| {
        window.pointer_down(cell, MouseButton::Left, cx);
        let beside = cell + point(px(40.), px(0.));
        window.pointer_move(beside, Some(MouseButton::Left), cx);
    });
    let end = hold_until(&mut ui, point(px(300.), px(795.)), |ui| {
        last_letter(ui, last)
    });
    ui.act(|window, cx| {
        window.pointer_move(end, Some(MouseButton::Left), cx);
        window.pointer_up(end, MouseButton::Left, cx);
    });
    let from_cell = copied(&mut ui);
    assert!(head.contains(&from_cell), "copied {from_cell:?}");

    // The composer is no text to select from; two presses above it are.
    ui.click("composer");
    let start = wheel_until(&mut ui, 400., first_letter);
    let line = letter_below(&mut ui, start + point(px(60.), px(200.)));
    click_at(&mut ui, line, Modifiers::shift());
    let line = letter_below(&mut ui, line + point(px(0.), px(150.)));
    click_at(&mut ui, line, Modifiers::shift());
    let two_lines = copied(&mut ui);
    assert!(
        two_lines.len() > 50 && two_lines.len() < 1000,
        "copied {} characters",
        two_lines.len()
    );
}

/// "Add to prompt" goes when Kit drops the selection it offers, as when a text
/// is parsed again: a video in it shows once the turn ends. It would add
/// nothing.
#[test]
fn a_dropped_selection_takes_its_offer_back() {
    let reply = "Some words to select.\n\n```video\nclip.mp4\n```";
    let mut ui = open("select-dropped", 800.);
    let id = SessionId::from("new-1");
    ui.fake().stream(&id, Reply(reply));
    ui.wait_until("the reply so far", |window, _, _| {
        window.try_find("reply-1-text").is_some()
    });
    let start = first_letter(&mut ui).expect("the reply shows");
    ui.act(|window, cx| window.drag(start, start + point(px(100.), px(0.)), cx));
    ui.wait_until("the button", |window, _, _| {
        is_visible(window, "add-to-prompt")
    });
    finish(&mut ui, reply);
    ui.wait_until("the button to go", |window, _, _| {
        !is_visible(window, "add-to-prompt")
    });
}

/// A selection scrolled out of view stays as it was while the reply it is
/// in is still being written, and as it ends.
#[test]
fn a_selection_out_of_view_outlasts_a_growing_reply() {
    let reply = long_reply();
    let (early, late) = reply.split_at(reply.find("Second 1:").expect("it is in it"));
    let mut ui = open("select-growing", 800.);
    let id = SessionId::from("new-1");
    ui.fake().stream(&id, Reply(early));
    ui.wait_until("the reply so far", |window, _, _| {
        window.try_find("reply-1-text").is_some()
    });
    let start = wheel_until(&mut ui, 400., first_letter);
    ui.act(|window, cx| window.drag(start, start + point(px(200.), px(60.)), cx));
    let selected = copied(&mut ui);
    assert!(selected.starts_with("First 1:"), "selected {selected:?}");

    for line in late.split_inclusive("\n\n") {
        ui.fake().stream(&id, Reply(line));
    }
    ui.wait_for_session("more of the reply", |session| {
        matches!(session.entries().last(), Some(Entry::Agent(message)) if message.text().contains("Last 14"))
    });
    for _ in 0..40 {
        wheel(&mut ui, -400.);
    }
    assert_eq!(copied(&mut ui), selected);
    finish(&mut ui, &reply);
    assert_eq!(copied(&mut ui), selected);

    // A word picked by a double click stays too. Its button comes back with it,
    // and not over what is read meanwhile.
    let start = wheel_until(&mut ui, 400., first_letter);
    clicks_at(&mut ui, start, Modifiers::none(), 2);
    assert_eq!(copied(&mut ui), "First");
    for _ in 0..40 {
        wheel(&mut ui, -400.);
    }
    assert_eq!(copied(&mut ui), "First");
    ui.settle();
    ui.act(|window, _| assert!(!is_visible(window, "add-to-prompt"), "over other text"));
    wheel_until(&mut ui, 400., first_letter);
    ui.cx.advance_clock(Duration::from_millis(500));
    ui.wait_until("the button, once it rests", |window, _, _| {
        is_visible(window, "add-to-prompt")
    });
}

/// A selection out of view goes with its session, and with a message that
/// holds one of its ends: Copy then takes nothing of either.
#[test]
fn a_selection_goes_with_its_session_and_its_messages() {
    let script = Script {
        replay_turns: 8,
        ..Script::default()
    };
    let mut ui = Harness::start("select-gone", script);
    let old = SessionId::from("old");
    let mut rows = vec![tree_start("start"), tree_turn("u0", "start", None)];
    rows.extend((1..8).map(|n| tree_turn(&format!("u{n}"), &format!("u{}", n - 1), None)));
    rows.push(tree_turn("other", "u1", None));
    ui.fake().set_tree(&old, rows, "u7");
    ui.fake().replay_before_prompt(&old, "other", "u2");
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old") && is_visible(window, "session-local-s1")
    });
    let last_reply = |ui: &mut Harness, id: &'static str| {
        ui.wait_for_session("its last reply", move |session| {
            !session.is_replaying()
                && matches!(session.entries().last(), Some(Entry::Agent(reply)) if reply.id() == id)
        });
        ui.settle();
    };
    // From an early message to the last one, neither in view after.
    let select_past = |ui: &mut Harness| {
        ui.load_whole_history();
        for _ in 0..40 {
            wheel(ui, 400.);
        }
        let from = letter_below(ui, point(px(380.), px(150.)));
        click_at(ui, from, Modifiers::none());
        for _ in 0..40 {
            wheel(ui, -400.);
        }
        let to = letter_below(ui, point(px(380.), px(200.)));
        click_at(ui, to, Modifiers::shift());
        for _ in 0..3 {
            wheel(ui, 400.);
        }
        assert!(copied(ui).contains("Question 4"), "it runs past the view");
    };
    ui.click("session-local-old");
    last_reply(&mut ui, "r7");
    select_past(&mut ui);
    ui.click("session-local-s1");
    ui.settle();
    assert_eq!(copied(&mut ui), "nothing", "in another session");
    ui.click("session-local-old");
    ui.settle();
    assert_eq!(copied(&mut ui), "nothing", "back in its own");

    // A drag down goes on past the gaps between messages, bubbles among them.
    for _ in 0..40 {
        wheel(&mut ui, 400.);
    }
    // It starts right of a line's end, and Kit selects once it touches a letter.
    let from = letter_below(&mut ui, point(px(380.), px(150.)));
    ui.act(|window, cx| {
        window.pointer_down(from + point(px(400.), px(0.)), MouseButton::Left, cx);
        window.pointer_move(from, Some(MouseButton::Left), cx);
    });
    let app = ui.app.clone();
    hold_until(&mut ui, point(px(300.), px(795.)), |ui| {
        ui.cx.update(|cx| {
            let view = app.read(cx).active_session()?.read(cx);
            let scroller = view.transcript().scroller().read(cx);
            let is_last = scroller.logical_scroll_top().item_ix + 4 >= scroller.item_count();
            is_last.then_some(from)
        })
    });
    // Far below the window, where no text is that could end the selection.
    ui.act(|window, cx| {
        let below = point(px(300.), px(5000.));
        window.pointer_move(below, Some(MouseButton::Left), cx);
        window.pointer_up(below, MouseButton::Left, cx);
    });
    let down = copied(&mut ui);
    assert!(down.contains("Question 4"), "dragged down: {down:?}");

    select_past(&mut ui);
    ui.act(|window, cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.update(cx, |view, cx| {
            view.switch_branch(&TreeNodeId::new("other"), window, cx);
        });
    });
    last_reply(&mut ui, "r1");
    assert_eq!(copied(&mut ui), "nothing", "without its last message");
}

/// A drag between a side chat and the session's transcript stays in the one it
/// began in: Copy gives the same however either scrolls.
#[test]
fn a_drag_from_a_side_chat_adds_no_message() {
    let script = Script {
        replay_turns: 8,
        ..Script::default()
    };
    let mut ui = Harness::start("select-side", script);
    ui.wait_until("the saved session", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_session("its last reply", |session| {
        !session.is_replaying()
            && matches!(session.entries().last(), Some(Entry::Agent(reply)) if reply.id() == "r7")
    });
    ui.load_whole_history();
    ui.send("/side why ls");
    ui.wait_for_panel();
    ui.wait_until("the side chat's approval", |_, cx, app| {
        app.side_chat(cx)
            .is_some_and(|view| view.read(cx).session().state() == &RunState::NeedsAction)
    });
    for _ in 0..40 {
        wheel(&mut ui, 400.);
    }
    // The press is then level with Answer 0, and Question 1 between the two.
    wheel(&mut ui, -150.);
    let panel = ui.bounds_of("right-panel");
    let from = letter_below(&mut ui, point(panel.left() + px(40.), px(120.)));
    let to = letter_below(&mut ui, point(px(380.), px(530.)));
    ui.act(|window, cx| {
        window.pointer_down(from, MouseButton::Left, cx);
        window.pointer_move(from + point(px(20.), px(0.)), Some(MouseButton::Left), cx);
        window.pointer_move(to, Some(MouseButton::Left), cx);
        window.pointer_up(to, MouseButton::Left, cx);
    });
    // The side chat's to offer, as the press was in it.
    let button = ui.bounds_of("add-to-prompt");
    assert!(button.left() > panel.left(), "it is at {button:?}");
    // The session's own Copy, which the keyboard reaches without a press.
    ui.focus_composer();
    let near = copied(&mut ui);
    for _ in 0..6 {
        wheel(&mut ui, -200.);
    }
    let far = copied(&mut ui);
    assert!(
        far == near && far != "nothing" && !far.contains("Answer"),
        "copied {near:?}, then {far:?}"
    );

    // From the transcript onto the side chat's text or blank space there,
    // level with any line of a message or the gap under it, then on either
    // way: it stays the same, in the frame after the wheel turned too.
    let starts = (0..8u8).map(|n| (400., -45. * f32::from(n), -200.));
    for (first, start, on) in starts.chain([(-400., 0., 200.)]) {
        for x in [40., 300.] {
            // To the first message or the last.
            wheel(&mut ui, first * 40.);
            wheel(&mut ui, start);
            let from = letter_below(&mut ui, point(px(380.), px(60.)));
            let line = letter_below(&mut ui, point(panel.left() + px(40.), px(330.)));
            let to = point(panel.left() + px(x), line.y);
            ui.act(|window, cx| {
                window.pointer_down(from, MouseButton::Left, cx);
                window.pointer_move(from + point(px(20.), px(0.)), Some(MouseButton::Left), cx);
                window.pointer_move(to, Some(MouseButton::Left), cx);
                window.pointer_up(to, MouseButton::Left, cx);
            });
            ui.focus_composer();
            let near = copied(&mut ui);
            assert!(near != "nothing" && !near.contains("ls"), "copied {near:?}");
            let moving = copied_moving(&mut ui, on * 8.);
            assert_eq!(words(&moving), words(&near), "scrolling");
            assert_eq!(words(&copied(&mut ui)), words(&near), "at rest");
        }
    }
}

/// Where the ends of a selection are in their messages stays as they scroll:
/// both past one edge, or with the pointer let go above the message there.
#[test]
fn a_selection_keeps_its_ends_past_either_edge() {
    let script = Script {
        replay_turns: 8,
        ..Script::default()
    };
    let mut ui = Harness::start("select-ends", script);
    ui.wait_until("the saved session", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_session("its last reply", |session| {
        !session.is_replaying()
            && matches!(session.entries().last(), Some(Entry::Agent(reply)) if reply.id() == "r7")
    });
    ui.load_whole_history();
    let session = ui.session();
    let entries = session.entries().iter().enumerate();
    let replies: Vec<_> = entries
        .filter(|(_, entry)| matches!(entry, Entry::Agent(_)))
        .map(|(ix, _)| format!("{}-text", ui.entry_id("reply", ix)))
        .collect();
    let bounds = |ui: &mut Harness, reply: &str| {
        let id = SharedString::from(reply.to_owned());
        let mut bounds = None;
        ui.act(|window, _| bounds = window.try_find(id).map(|text| text.bounds()));
        bounds
    };
    // Turns the wheel to where the fifth reply is in the middle.
    let to_fifth = |ui: &mut Harness| {
        for _ in 0..40 {
            wheel(ui, 400.);
        }
        wheel_until(ui, -50., |ui| {
            let fifth = bounds(ui, &replies[4])?;
            (fifth.top() < px(420.)).then_some(fifth.origin)
        })
    };

    // From the end of one message to the start of the next.
    let fifth = to_fifth(&mut ui);
    let fourth = bounds(&mut ui, &replies[3]).expect("the one above shows");
    let from = letter_below(&mut ui, fourth.bottom_left() + point(px(20.), px(-60.)));
    let to = letter_below(&mut ui, fifth + point(px(40.), px(4.)));
    ui.act(|window, cx| window.drag(from, to, cx));
    let near = words(&copied(&mut ui));
    assert!(near.contains("Question 3"), "selected {near:?}");
    for by in [-400., 400.] {
        for _ in 0..4 {
            wheel(&mut ui, by);
        }
        assert_eq!(words(&copied(&mut ui)), near, "scrolled by {by}");
        // On the way, one frame after the wheel turned.
        let moving = copied_moving(&mut ui, by / 10.);
        assert_eq!(words(&moving), near, "scrolling by {by}");
        to_fifth(&mut ui);
        assert_eq!(words(&copied(&mut ui)), near, "and back");
    }

    // Up over the title bar, let go at any point of the way.
    for frames in 0..8 {
        let fifth = to_fifth(&mut ui);
        let from = letter_below(&mut ui, fifth + point(px(80.), px(60.)));
        let above = point(px(400.), px(2.));
        ui.act(|window, cx| {
            window.pointer_down(from, MouseButton::Left, cx);
            window.pointer_move(from - point(px(20.), px(0.)), Some(MouseButton::Left), cx);
            window.pointer_move(above, Some(MouseButton::Left), cx);
        });
        for _ in 0..frames * 5 {
            ui.cx.advance_clock(Duration::from_millis(16));
            ui.frame();
        }
        ui.act(|window, cx| window.pointer_up(above, MouseButton::Left, cx));
        let near = words(&copied(&mut ui));
        for by in [60., 60., 400., 400., -400., -400., -400.] {
            wheel(&mut ui, by);
            assert_eq!(words(&copied(&mut ui)), near, "after {frames}, by {by}");
        }
    }
}

/// A press on a step's line, over which the long thought before it would
/// run if it weren't cut off, is none on the thought.
#[test]
fn a_press_on_a_steps_line_adds_no_message() {
    let mut ui = open("select-step", 800.);
    finish(&mut ui, &long_reply());
    ui.send("stream");
    ui.wait_for_session("the second turn", |session| session.state().is_busy());
    let id = SessionId::from("new-1");
    let thought = long_reply();
    ui.fake().stream(&id, StreamPart::Thought(&thought));
    ui.fake().stream(&id, StreamPart::Tool);
    ui.wait_until("its steps", |window, _, _| {
        is_visible(window, "work-summary")
    });
    ui.click("work-summary");
    ui.wait_until("the thought", |window, _, _| is_visible(window, "step-3"));
    ui.settle();
    wheel(&mut ui, -400.);
    ui.act(|window, cx| window.within("step-3").click("step-line", cx));
    ui.wait_until("its text", |window, _, _| is_visible(window, "details-3"));
    ui.settle();
    ui.click("jump-to-latest");
    ui.settle();
    ui.act(|window, cx| window.within("step-4").click("step-line", cx));
    ui.settle();
    ui.click("jump-to-latest");
    ui.settle();
    ui.wait_until("the edit", |window, _, _| is_visible(window, "details-4"));
    let edit = ui.bounds_of("details-4");
    let from = letter_below(&mut ui, edit.origin + point(px(60.), px(60.)));
    click_at(&mut ui, from, Modifiers::none());
    let to = wheel_until(&mut ui, 400., |ui| {
        let second = seen(ui, 1)?.origin + point(px(1.), px(8.));
        (second.y > px(100.)).then_some(second)
    });
    click_at(&mut ui, to, Modifiers::shift());
    let text = copied(&mut ui);
    assert!(
        text.contains("Second 7") && !text.contains("Third 7"),
        "copied {text:?}"
    );

    // Nor is a selection let go there dropped, its other end out of view.
    let from = wheel_until(&mut ui, 400., |ui| {
        let second = seen(ui, 1)?.origin + point(px(1.), px(8.));
        (second.y > px(100.)).then_some(second)
    });
    click_at(&mut ui, from, Modifiers::none());
    for _ in 0..20 {
        wheel(&mut ui, -400.);
    }
    let edit = ui.bounds_of("details-4");
    let to = letter_below(&mut ui, edit.origin + point(px(60.), px(60.)));
    click_at(&mut ui, to, Modifiers::shift());
    let text = copied(&mut ui);
    assert!(
        text != "nothing" && !text.contains("Third 7"),
        "copied {text:?}"
    );
}

/// Kit drops a selection that ends on a tool call's output as that leaves
/// the view. If it does before a frame showed what was selected, the next press
/// with Shift still starts over, and adds nothing up to the old anchor.
#[test]
fn a_selection_dropped_at_once_leaves_no_anchor() {
    let mut ui = open("select-dropped", 800.);
    finish(&mut ui, &long_reply());
    ui.send("stream");
    ui.wait_for_session("the second turn", |session| session.state().is_busy());
    ui.fake()
        .stream(&SessionId::from("new-1"), StreamPart::Tool);
    ui.wait_until("its step", |window, _, _| is_visible(window, "step-3"));
    ui.act(|window, cx| window.within("step-3").click("step-line", cx));
    ui.settle();
    ui.click("jump-to-latest");
    ui.settle();
    ui.wait_until("the edit", |window, _, _| is_visible(window, "details-3"));
    wheel_until(&mut ui, 100., |ui| {
        let mut asked = None;
        ui.act(|window, _| asked = window.try_find("user-2").map(|it| it.bounds().origin));
        asked.filter(|asked| asked.y > px(60.))
    });
    let bubble = ui.bounds_of("user-2");
    let asked = letter_below(&mut ui, bubble.origin + point(px(15.), px(6.)));
    let edit = ui.bounds_of("details-3");
    let to = letter_below(&mut ui, edit.origin + point(px(60.), px(60.)));
    ui.act(|window, cx| {
        window.pointer_down(asked, MouseButton::Left, cx);
        window.pointer_move(to, Some(MouseButton::Left), cx);
    });
    let acted = ui.cx.update_window(ui.window, |_, window, cx| {
        let up = MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            modifiers: Modifiers::none(),
            click_count: 1,
        };
        window.dispatch_event(up.to_platform_input(), cx);
        // Over the message, as the output scrolls by itself.
        let moved = MouseMoveEvent {
            position: asked,
            pressed_button: None,
            modifiers: Modifiers::none(),
        };
        window.dispatch_event(moved.to_platform_input(), cx);
        turn_wheel(3000., window, cx);
        window.render_frame(cx);
    });
    acted.expect("window is open");
    assert_eq!(copied(&mut ui), "nothing", "both ends are out of view");
    let from = letter_below(&mut ui, point(px(400.), px(100.)));
    let to = letter_below(&mut ui, point(px(400.), px(200.)));
    click_at(&mut ui, from, Modifiers::shift());
    click_at(&mut ui, to, Modifiers::shift());
    let text = copied(&mut ui);
    assert!(
        text.contains("First 14") && !text.contains("Third"),
        "copied {text:?}"
    );
}

/// Kit forgets the anchor a click left at a Shift press on a button, and as a
/// dialog opens: the next Shift presses start over, and copy nothing up to it.
#[test]
fn an_anchor_kit_forgot_adds_no_message() {
    let mut ui = open("select-forgotten", 800.);
    finish(&mut ui, &long_reply());
    for by_dialog in [false, true] {
        let first = wheel_until(&mut ui, 400., first_letter);
        click_at(&mut ui, first, Modifiers::none());
        if by_dialog {
            ui.act(|window, cx| window.press("secondary-k", cx));
            ui.settle();
            ui.act(|window, cx| window.press("escape", cx));
            ui.settle();
        }
        for _ in 0..40 {
            wheel(&mut ui, -400.);
        }
        if !by_dialog {
            // With nothing to send it stops the press.
            let button = ui.bounds_of("composer-send").center();
            click_at(&mut ui, button, Modifiers::shift());
        }
        let from = letter_below(&mut ui, point(px(400.), px(100.)));
        let to = letter_below(&mut ui, point(px(400.), px(200.)));
        click_at(&mut ui, from, Modifiers::shift());
        click_at(&mut ui, to, Modifiers::shift());
        let text = copied(&mut ui);
        assert!(
            text != "nothing" && !text.contains("Third 1:"),
            "by a dialog: {by_dialog}, copied {text:?}"
        );
    }
}

/// Pages of older history go above a selection, one end of it far above what
/// is read: nothing on screen moves but as the user scrolls, and Copy stays
/// the same.
#[test]
fn a_selection_stays_as_older_history_lands() {
    use Scrolls::{PageUp, Wheel};

    let mut ui = open_paused("select-older", Script::default());
    let from = letter_below(&mut ui, point(px(380.), px(150.)));
    click_at(&mut ui, from, Modifiers::none());
    for _ in 0..10 {
        wheel(&mut ui, -400.);
    }
    let to = letter_below(&mut ui, point(px(380.), px(300.)));
    click_at(&mut ui, to, Modifiers::shift());
    let selected = words(&copied(&mut ui));
    assert!(selected.len() > 1000, "copied {selected:?}");
    let cases: [Case; 5] = [
        (30, 0., &[], 1, &[Wheel(30.)]),
        (20, 30., &[Wheel(500.)], 1, &[Wheel(-400.)]),
        (6, 30., &[PageUp], 1, &[Wheel(-400.)]),
        (1, 10., &[], 2, &[Wheel(30.)]),
        (40, 0., &[Wheel(900.)], 0, &[Wheel(-600.)]),
    ];
    for case in cases {
        check_landing(&mut ui, case);
        ui.settle();
        assert_eq!(words(&copied(&mut ui)), selected, "{case:?}");
    }
}
