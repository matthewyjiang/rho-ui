//! Opening a section in a surface in the transcript.

use gpui_kit::{point, InputEvent as _, MouseDownEvent, MouseUpEvent, ScrollDelta, ScrollEvent};
use rho_ui_core::{
    fake_daemon::{
        Answers,
        StreamPart::{Done, Reply, Surface},
    },
    surface::Target,
};
use serde_json::json;

use super::older::open_long_session;
use super::surfaces::{BASIC_CATALOG, RHO_CATALOG};
use super::*;
use crate::surface_view::{element_id, Part};

fn title(component: &str) -> SharedString {
    element_id("details", Part::Control(&Target::new(component)))
}

fn toggle(ui: &mut Harness, component: &str) {
    ui.act(|window, cx| window.click(title(component), cx));
    ui.settle();
}

pub(super) fn follows(ui: &mut Harness) -> bool {
    let scroller = ui.on_transcript(|transcript| transcript.scroller().clone());
    ui.cx.update(|cx| scroller.read(cx).is_following_tail())
}

pub(super) fn wheel(ui: &mut Harness, up: Pixels) {
    ui.act(|window, cx| {
        let position = window.find("transcript").bounds().center();
        let turn = ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(Pixels::ZERO, up)),
            ..ScrollEvent::default()
        };
        window.dispatch_event(turn.to_platform_input(), cx);
    });
    ui.settle();
}

/// A title stays under the pointer as it opens and shuts: at the end of the
/// transcript, scrolled up from it, and while a reply grows below.
#[test]
fn a_section_opens_and_shuts_under_a_still_title() {
    let mut ui = Harness::start("open-scroll", Script::default());
    replied(&mut ui); // Enough history above the surface to scroll back.
    ui.send("sections");
    ui.wait_until("both titles", |window, _, _| {
        is_visible(window, title("short")) && is_visible(window, title("tall"))
    });
    ui.wait_for_session("the sections turn", |session| {
        session.state() == &RunState::Idle
    });
    ui.settle();
    let view = ui.bounds_of("transcript");
    let at_end = ui.bounds_of(title("tall")).top();
    assert!(follows(&mut ui));
    toggle(&mut ui, "tall");
    // The report is long enough to be parsed in the background: it opens
    // empty, at the end of the transcript, and fills a moment later.
    ui.wait_until("the report", |window, _, _| {
        let panel = window.find(element_id("details", Part::Panel));
        panel.bounds().size.height > view.size.height
    });
    ui.settle();
    assert!((ui.bounds_of(title("tall")).top() - at_end).abs() <= px(1.));
    assert!(!follows(&mut ui));
    toggle(&mut ui, "tall");
    assert!((ui.bounds_of(title("tall")).top() - at_end).abs() <= px(1.));

    ui.send("stream");
    ui.wait_for_session("streaming", |session| session.state().is_busy());
    let id = SessionId::from("new-1");
    ui.fake().stream(&id, Reply("First result.\n\n"));
    ui.wait_for_session("first result", |session| {
        matches!(session.entries().last(), Some(Entry::Agent(reply)) if reply.text().contains("First result."))
    });
    ui.settle();
    assert!(follows(&mut ui), "the transcript follows a message sent");
    wheel(&mut ui, view.size.height / 8.);
    assert!(!follows(&mut ui));
    ui.wait_until("both titles above the reply", |window, _, _| {
        is_visible(window, title("short")) && is_visible(window, title("tall"))
    });
    let short = ui.bounds_of(title("short")).top();
    let tall = ui.bounds_of(title("tall")).top();
    toggle(&mut ui, "short");
    assert!(ui.bounds_of(title("tall")).top() > tall);
    assert!((ui.bounds_of(title("short")).top() - short).abs() <= px(1.));
    ui.fake().stream(&id, Reply("Second result.\n\n"));
    ui.wait_for_session("second result", |session| {
        matches!(session.entries().last(), Some(Entry::Agent(reply)) if reply.text().contains("Second result."))
    });
    ui.settle();
    assert!((ui.bounds_of(title("short")).top() - short).abs() <= px(1.));
    toggle(&mut ui, "short");
    assert!((ui.bounds_of(title("tall")).top() - tall).abs() <= px(1.));

    // Click and turn the wheel before the opening's first frame. Kit's
    // click helper draws a frame itself, so dispatch both mouse events.
    let button = ui.bounds_of(title("tall"));
    let position = button.center();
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
    let distance = button.size.height;
    wheel(&mut ui, distance);
    ui.wait_until("the report", |window, _, _| {
        let panel = window.find(element_id("details", Part::Panel));
        panel.bounds().size.height > view.size.height
    });
    assert!((ui.bounds_of(title("tall")).top() - tall - distance).abs() <= px(1.));
    wheel(&mut ui, -view.size.height);
    assert!(!follows(&mut ui), "the tall section opened");
    wheel(&mut ui, -view.size.height * 20.);
    assert!(follows(&mut ui));
}

/// A short conversation fits the view, also with a section that is empty
/// until its long text is parsed, so the list counts as at its end. What
/// then grows below the title must not push it out.
#[test]
fn a_title_stays_as_what_is_below_it_grows() {
    let mut ui = Harness::start("open-growing", Script::default());
    new_session_with(&mut ui, "sections");
    ui.wait_for_session("the sections turn", |session| {
        session.state() == &RunState::Idle && !session.entries().is_empty()
    });
    ui.wait_until("both titles", |window, _, _| {
        is_visible(window, title("short")) && is_visible(window, title("tall"))
    });
    ui.settle();
    let view = ui.bounds_of("transcript");
    let tall = ui.bounds_of(title("tall")).top();
    toggle(&mut ui, "tall");
    ui.wait_until("the report", |window, _, _| {
        let panel = window.find(element_id("details", Part::Panel));
        panel.bounds().size.height > view.size.height
    });
    ui.settle();
    assert!((ui.bounds_of(title("tall")).top() - tall).abs() <= px(1.));
    toggle(&mut ui, "tall");
    // In a view too low for all of it, the end goes out of view, not the
    // title up: at another width, and at the same. A window under 720 px
    // wide has a taller message above it, which would move the title.
    let short = ui.bounds_of(title("short")).top();
    for (height, fits) in [(360., false), (1000., true), (360., false)] {
        scale_window(&mut ui, 100, (760., height));
        assert_eq!(follows(&mut ui), fits, "at {height} px");
        assert!((ui.bounds_of(title("short")).top() - short).abs() <= px(1.));
    }

    ui.send("stream");
    ui.wait_for_session("streaming", |session| session.state().is_busy());
    scale_window(&mut ui, 100, (760., 420.));
    toggle(&mut ui, "short");
    assert!(!follows(&mut ui), "the end is below the fold");
    // Another width makes the app scroll to keep the place, here to where
    // the end is in view. The reader didn't, so the title still stays.
    scale_window(&mut ui, 100, (1200., 1000.));
    assert!(follows(&mut ui), "the end is in view");
    let short = ui.bounds_of(title("short")).top();
    let lines = "A line of the reply.\n\n".repeat(100);
    ui.fake().stream(&SessionId::from("new-1"), Reply(&lines));
    ui.wait_for_session("the reply", |session| {
        matches!(session.entries().last(), Some(Entry::Agent(reply)) if reply.text().len() >= lines.trim_end().len())
    });
    ui.settle();
    assert!((ui.bounds_of(title("short")).top() - short).abs() <= px(1.));
}

/// What a turn did folds as it ends, but not above a section the reader
/// opened, also with the end of the transcript in view.
#[test]
fn a_title_stays_as_its_turn_ends() {
    let mut ui = Harness::start("open-turn-ends", Script::default());
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("streaming", |session| session.state().is_busy());
    let id = SessionId::from("new-1");
    ui.fake().stream(&id, Reply("I read the files first.\n\n"));
    ui.fake().work("new-1", 4);
    let surface = json!({"version":"1.0", "createSurface":{
    "surfaceId":"details", "catalogId":BASIC_CATALOG, "components":[
        {"id":"root","component":"Collapsible","@catalogId":RHO_CATALOG,"title":"Why?","content":"why"},
        {"id":"why","component":"Text","text":"Every file is read twice."}
    ]}});
    ui.fake().stream(&id, Surface("ask", "details", &[surface]));
    ui.wait_until("the title", |window, _, _| {
        is_visible(window, title("root"))
    });
    ui.settle();
    let at = ui.bounds_of(title("root")).top();
    toggle(&mut ui, "root");
    ui.fake().stream(&id, Done("Done."));
    ui.wait_for_session("its end", |session| !session.state().is_busy());
    ui.settle();
    ui.settle();
    assert!((ui.bounds_of(title("root")).top() - at).abs() <= px(1.));
}

/// With the start and the end of what is loaded in view, a page of older
/// history still goes above a section the reader opened.
#[test]
fn a_section_stays_in_view_as_older_history_lands() {
    let mut ui = open_long_session("open-older");
    ui.send("sections");
    ui.wait_until("the title", |window, _, _| {
        is_visible(window, title("short"))
    });
    scale_window(&mut ui, 100, (1200., 4000.));
    ui.wait_until("the start", |window, _, _| {
        is_visible(window, "older-history")
    });
    ui.wait_for_daemon("a page asked for", |fake| {
        fake.waiting(Answers::HistoryPages) == 1
    });
    toggle(&mut ui, "short");
    assert!(follows(&mut ui), "the end is in view");
    let loaded = ui.session().entries().len();
    ui.fake().release(Answers::HistoryPages);
    ui.wait_for_session("a page", |session| session.entries().len() > loaded);
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, title("short"))));
}

/// Whether it answers a question or a form, the reader is on to what comes
/// of it: at its end, the transcript follows again.
#[test]
fn an_answer_lets_go_of_the_section_opened_before_it() {
    let mut ui = Harness::start("open-answered", Script::default());
    new_session_with(&mut ui, "sections");
    ui.wait_until("the title", |window, _, _| {
        is_visible(window, title("short"))
    });
    ui.wait_for_session("the sections turn", |session| {
        session.state() == &RunState::Idle
    });
    ui.send("list the files");
    ui.wait_until("the question", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.settle();
    toggle(&mut ui, "short");
    assert!(follows(&mut ui), "the end is in view");
    ui.click("approval-allow-once");
    ui.wait_for_session("the answered turn", |session| {
        session.state() == &RunState::Idle
    });
    scale_window(&mut ui, 100, (1200., 360.));
    assert!(follows(&mut ui), "after a question");

    scale_window(&mut ui, 100, (1200., 1000.));
    ui.send("stream");
    ui.wait_for_session("streaming", |session| session.state().is_busy());
    let id = SessionId::from("new-1");
    let surface = json!({"version":"1.0", "createSurface":{
    "surfaceId":"form", "catalogId":BASIC_CATALOG, "components":[
        {"id":"root","component":"Collapsible","@catalogId":RHO_CATALOG,"title":"Merge it?","actions":["yes"],"content":"why"},
        {"id":"yes","component":"Button","child":"label","action":{"event":{"name":"yes"}}},
        {"id":"label","component":"Text","text":"Merge"},
        {"id":"why","component":"Text","text":"Every check passes."}
    ]}});
    ui.fake().stream(&id, Surface("ask", "form", &[surface]));
    let [root, yes] = ["root", "yes"].map(|id| element_id("form", Part::Control(&Target::new(id))));
    ui.wait_until("the form", |window, _, _| is_visible(window, yes.clone()));
    ui.act(|window, cx| window.click(root, cx));
    ui.settle();
    assert!(follows(&mut ui), "the end is in view");
    ui.act(|window, cx| window.click(yes, cx));
    ui.wait_for_daemon("the answer", |fake| fake.surface_actions(&id).len() == 1);
    let lines = "A line of the reply.\n\n".repeat(100);
    ui.fake().stream(&id, Reply(&lines));
    ui.wait_for_session("the reply", |session| {
        matches!(session.entries().last(), Some(Entry::Agent(reply)) if reply.text().len() >= lines.trim_end().len())
    });
    ui.settle();
    assert!(follows(&mut ui), "after a form");
}

/// In a surface taller than the view, at the end of the transcript, a title
/// isn't scrolled out as what is below it wraps to more lines.
#[test]
fn a_title_stays_in_view_as_a_tall_surface_gets_narrower() {
    let mut ui = Harness::start("open-narrower", Script::default());
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("streaming", |session| session.state().is_busy());
    let above = "A result.\n\n".repeat(12);
    let below = format!("{}\n\n", "Every file is read twice. ".repeat(30)).repeat(3);
    let surface = json!({"version":"1.0", "createSurface":{
    "surfaceId":"details", "catalogId":BASIC_CATALOG, "components":[
        {"id":"root","component":"Column","children":["above","why","below"]},
        {"id":"above","component":"Text","text":above},
        {"id":"why","component":"Collapsible","@catalogId":RHO_CATALOG,"title":"Why?","content":"body"},
        {"id":"body","component":"Text","text":"It was read once."},
        {"id":"below","component":"Text","text":below}
    ]}});
    ui.fake().stream(
        &SessionId::from("new-1"),
        Surface("ask", "details", &[surface]),
    );
    ui.wait_until("the surface", |window, _, _| {
        window.try_find(title("why")).is_some()
    });
    ui.settle();
    // A window tall enough for all of the surface but its first 40 px, in
    // any fonts: at another width the view starts the same share of the way
    // down the surface, which must be well above the title.
    let view = ui.bounds_of("transcript");
    let panel = ui.bounds_of(element_id("details", Part::Panel));
    let height = 800. + f32::from(view.top() - px(40.) - panel.top());
    scale_window(&mut ui, 100, (1200., height));
    toggle(&mut ui, "why");
    toggle(&mut ui, "why");
    assert!(follows(&mut ui), "the end is in view");
    let panel = ui.bounds_of(element_id("details", Part::Panel));
    assert!(panel.top() < view.top(), "{panel:?} {view:?}");
    scale_window(&mut ui, 100, (320., height));
    let title = ui.bounds_of(title("why"));
    let panel = ui.bounds_of(element_id("details", Part::Panel));
    let view = ui.bounds_of("transcript");
    assert!(
        panel.bottom() - title.top() > view.size.height,
        "at the end the title is out of view: {title:?} {panel:?} {view:?}"
    );
    assert!(title.top() >= view.top(), "{title:?} {view:?}");
}
