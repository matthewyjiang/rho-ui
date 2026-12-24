//! What the user did in a transcript's row, such as playing its video or
//! scrolling its output, which stays while the rows around it change.

use gpui_kit::{
    component::message_scroller::MessageScrollerState, point, px, test::TestWindowExt as _,
    InputEvent as _, ListOffset, Modifiers, MouseDownEvent, MouseUpEvent, Pixels, ScrollDelta,
    SharedString,
};
use rho_ui_core::{
    fake_daemon::{FakeDaemon, HistoryPages, Script, Started},
    Entry, RunState, SessionId,
};

use super::{
    is_usable, is_visible, keep,
    older::{land_page, open_old_paused, open_paused, places},
    select_past_view::{clicks_at, copied, letter_below},
    video, Harness, Projects,
};

/// A reply with a video that can't be read: Play says so, which needs no
/// decoder, and takes more room than Play did.
const REPLY: &str = "Before the video.\n\n```video\ngone.mp4\n```";

/// Has "old" get `reply`, and scrolls to it.
fn deliver(ui: &mut Harness, reply: &str) {
    ui.fake().deliver(&SessionId::from("old"), reply);
    ui.wait_for_session("the reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(said)) if said.text() == reply)
    });
    scroll(ui, MessageScrollerState::scroll_to_end);
    ui.settle();
}

fn scroll(
    ui: &mut Harness,
    to: impl FnOnce(&mut MessageScrollerState, &mut gpui_kit::Context<'_, MessageScrollerState>),
) {
    let scroller = ui.on_transcript(|transcript| transcript.scroller().clone());
    ui.cx.update(|cx| scroller.update(cx, to));
    ui.frame();
}

/// Clicks `id` with no frame drawn until the click was handled: Kit's own
/// `click` draws one before what it caused is told, as the app never does.
fn click(ui: &mut Harness, id: &'static str) {
    ui.wait_until(id, |window, _, _| is_usable(window, id));
    let position = ui.bounds_of(id).center();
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
    for event in [down.to_platform_input(), up.to_platform_input()] {
        ui.cx
            .update_window(ui.window, |_, window, cx| window.dispatch_event(event, cx))
            .expect("window is open");
    }
    ui.frame();
}

/// Presses Play, and waits for what is wrong.
fn play(ui: &mut Harness) {
    click(ui, "video-play");
    ui.wait_until("the error", |window, _, _| {
        is_visible(window, "video-error")
    });
}

/// A video the user opened stays open as a page of older history lands.
#[test]
fn an_open_video_stays_as_older_history_lands() {
    let _turn = video::turn();
    let mut ui = open_paused("video-page", Script::default());
    deliver(&mut ui, REPLY);
    play(&mut ui);
    land_page(&mut ui);
    ui.act(|window, _| {
        assert!(is_visible(window, "video-error"), "the video is as it was");
    });
}

/// As [`an_open_video_stays_as_older_history_lands`], out of view, where a
/// selection keeps its row drawn. Its row stays as tall, so that what is in
/// view and what is selected stay too.
#[test]
fn an_open_video_out_of_view_stays_as_older_history_lands() {
    let _turn = video::turn();
    let mut ui = open_paused("video-held-page", Script::default());
    deliver(&mut ui, &format!("{REPLY}\n\nAfter the video."));
    play(&mut ui);
    let last = ui.session().entries().len() - 1;
    let row = ui.entry_id("reply", last);
    let row = ui.bounds_of(row);
    // In the last line, under the video.
    let line = point(row.left(), ui.bounds_of("video-error").bottom());
    let letter = letter_below(&mut ui, line);
    clicks_at(&mut ui, letter, Modifiers::none(), 3);
    assert_eq!(copied(&mut ui).trim(), "After the video.");
    scroll(&mut ui, |scroller, cx| {
        scroller.scroll_to_item(3, cx);
    });
    ui.settle();
    let held = |ui: &mut Harness| {
        ui.act(|window, _| {
            let video = window.try_find("video-error");
            assert!(video.is_some_and(|video| !video.visible()), "it is held");
        });
    };
    held(&mut ui);
    let was = places(&mut ui);
    land_page(&mut ui);
    held(&mut ui);
    let mut is = places(&mut ui);
    is.retain(|from_end, _| was.contains_key(from_end));
    assert_eq!(is, was);
    assert_eq!(copied(&mut ui).trim(), "After the video.");
    scroll(&mut ui, MessageScrollerState::scroll_to_end);
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, "video-error"), "still open"));
}

/// A step's output stays scrolled as pages land that go on with its run of
/// work, until the last brings the prompt of its turn.
#[test]
fn a_scrolled_output_stays_as_older_history_joins_its_run() {
    let fake = FakeDaemon::start(Script::default());
    fake.start_session("s1", "w9", "Walk the tree", Started::Working);
    fake.work("w9", 20);
    keep(&fake, &["s1", "old"]);
    fake.history_pages(HistoryPages::Refused);
    let target = fake.target();
    let mut ui = Harness::open("output-page", target, Some(fake), Projects::default());
    ui.search_sidebar("Walk the tree");
    ui.click("session-local-w9");
    ui.wait_for_session("w9 caught up", |session| {
        session.id().as_str() == "w9" && !session.is_replaying()
    });
    ui.wait_until("the run of work", |window, _, _| {
        is_visible(window, "work-summary")
    });
    ui.click("work-summary");
    scroll(&mut ui, |scroller, cx| {
        scroller.scroll_to_item(0, cx);
    });
    let command =
        |entry: &Entry| matches!(entry, Entry::Tool(tool) if tool.label().contains("walk("));
    let command = ui.session().entries().iter().position(command);
    let command = command.expect("a command is loaded");
    let step = ui.entry_id("step", command);
    ui.act(|window, cx| window.within(step).click("step-line", cx));
    ui.settle();
    let (output, text) = (
        ui.entry_id("output", command),
        ui.entry_id("output-text", command),
    );
    // How far it is scrolled.
    let scrolled = |ui: &mut Harness| -> Pixels {
        ui.bounds_of(output.clone()).top() - ui.bounds_of(text.clone()).top()
    };
    ui.act(|window, cx| {
        let down = ScrollDelta::Pixels(point(px(0.), px(-100.)));
        window.scroll(output.clone(), down, cx);
    });
    assert_eq!(scrolled(&mut ui), px(100.));

    assert!(ui.session().earlier().is_some(), "opened mid-turn");
    ui.fake().history_pages(HistoryPages::Served);
    while ui.session().earlier().is_some() {
        land_page(&mut ui);
        assert_eq!(scrolled(&mut ui), px(100.), "the output is as it was");
    }
}

/// "old", scrolled to its first row: the last step of a turn, alone until a
/// page lands with the ones before it.
fn open_at_lone_step(case: &'static str) -> Harness {
    let script = Script {
        replay_turns: 60,
        ..Script::default()
    };
    let mut ui = Harness::start(case, script);
    // Turn 50's last call: the turns after it are taller than the view.
    ui.fake().open_from("old", "t50-script");
    open_old_paused(&mut ui);
    assert!(
        matches!(
            ui.session().entries(),
            [Entry::Tool(_), Entry::Agent(_), ..]
        ),
        "opens with a step alone"
    );
    scroll(&mut ui, |scroller, cx| {
        scroller.scroll_to_item(0, cx);
    });
    ui
}

/// A step the user opened stays open as a page lands with the steps before
/// it, which then stand under one line that folds.
#[test]
fn an_open_step_stays_as_older_history_joins_it() {
    let mut ui = open_at_lone_step("step-page");
    let (step, details) = (ui.entry_id("step", 0), ui.entry_id("details", 0));
    ui.act(|window, cx| window.within(step).click("step-line", cx));
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, details.clone()), "opened"));
    land_page(&mut ui);
    ui.act(|window, _| assert!(is_visible(window, details), "still open"));
}

/// The step find is on still shows, its details closed, as a page lands
/// with the steps before it.
#[test]
fn a_found_step_stays_as_older_history_joins_it() {
    let mut ui = open_at_lone_step("found-step-page");
    let step = ui.entry_id("step", 0);
    ui.act(|window, cx| window.press("secondary-f", cx));
    // Each turn ends its steps with such a call: find starts from the view's.
    ui.act(|window, cx| window.input("codemode", cx));
    ui.wait_until("a match", |window, _, _| {
        window
            .try_find("find-count")
            .is_some_and(|count| count.label().is_some_and(|says| says.starts_with("1 of ")))
    });
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, step.clone()), "found"));
    land_page(&mut ui);
    ui.act(|window, _| assert!(is_visible(window, step), "still shown"));
}

/// A video in the row at the view's top grows and shrinks as it is played
/// and closed, and what is under the row stays where it is read.
#[test]
fn a_video_at_the_top_moves_nothing_under_it() {
    let _turn = video::turn();
    let mut ui = open_paused("video-top", Script::default());
    deliver(&mut ui, REPLY);
    let video = ui.session().entries().len() - 1;
    let below = "Under the video.\n\n".repeat(60);
    deliver(&mut ui, below.trim_end());
    let row = ui.entry_id("reply", video);
    let items = ui.on_transcript(|transcript| transcript.scroller().clone());
    let items = ui.cx.update(|cx| items.read(cx).item_count());
    // Into the video's row, which starts above the view then.
    let found = (0..items).rev().any(|item_ix| {
        scroll(&mut ui, |scroller, cx| {
            let into = ListOffset {
                item_ix,
                offset_in_item: px(8.),
            };
            scroller.scroll_to_offset(into, cx);
        });
        let top = ui.bounds_of("transcript").top();
        let row: SharedString = row.clone();
        let mut at_top = false;
        ui.act(|window, _| {
            at_top = window
                .try_find(row)
                .is_some_and(|row| row.visible() && row.bounds().top() < top);
        });
        at_top
    });
    assert!(found, "the view starts in the video's row");
    // What starts under it.
    let after = ui.session().entries().len() - video;
    let under = |ui: &mut Harness| {
        let mut under = places(ui);
        under.retain(|&from_end, _| from_end < after);
        under
    };
    let was = under(&mut ui);
    assert!(!was.is_empty(), "something under the video shows");
    play(&mut ui);
    assert_eq!(under(&mut ui), was, "as it opened");
    // Its row is another one's then.
    land_page(&mut ui);
    click(&mut ui, "video-close");
    assert_eq!(under(&mut ui), was, "as it closed");
}
