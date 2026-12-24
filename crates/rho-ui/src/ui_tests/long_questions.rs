//! A questionnaire taller than the room the session view has for its card,
//! as at a large UI scale: the fake daemon asks one on the prompt
//! "questions long" (`fake_daemon::long_questions`).

use super::*;
use crate::input_card::CARD_MAX_SHARE;

/// At 150%, a questionnaire too tall for the window takes at most its
/// share of the session view, and scrolls between its title and its
/// buttons, which stay on screen whole. Moving the keyboard down a
/// question brings each answer it reaches into view, down to the box for
/// the user's own text; the next question starts at its top; and Submit
/// sends every answer.
#[test]
fn a_long_questionnaire_scrolls_between_its_title_and_its_buttons() {
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1", "old"]);
    let mut settings = Settings::default();
    settings.ui_scale = UiScale::from_percent(150).expect("a scale on offer");
    let mut ui = Harness::open_with(
        "long-questions",
        daemon.target(),
        Some(daemon),
        Machines {
            settings,
            ..Machines::default()
        },
    );
    new_session_with(&mut ui, "questions long");
    ui.wait_until("the first question", |window, _, _| {
        is_visible(window, "question-scope-scope-1")
    });
    ui.shot("first");
    ui.act(|window, _| {
        assert_pinned(
            window,
            &["questions-next", "approval-decline", "input-header"],
        );
        assert!(
            !shown_whole(window, "question-scope-other"),
            "the question is taller than the card's room, so it scrolls"
        );
        assert_share(window);
    });
    // The window loses height, and is drawn only as often as that asks for,
    // not by `frame`.
    ui.cx
        .update_window(ui.window, |_, window, cx| {
            window.resize(size(px(1200.), px(560.)));
            window.bounds_changed(cx);
        })
        .expect("window is open");
    ui.cx
        .update_window(ui.window, |_, window, _| assert_share(window))
        .expect("window is open");
    scale_window(&mut ui, 150, (1200., 800.));

    // GPUI tells of focus moving only in the active window, as the user's is.
    ui.act(|window, _| window.activate_window());
    walk_down(&mut ui, "scope");
    // A window that loses height, as a page does to a phone's keyboard,
    // keeps the box being typed in in view.
    scale_window(&mut ui, 150, (1200., 560.));
    ui.wait_until("the box, still in view", |window, _, _| {
        shown_whole(window, "question-scope-other")
    });
    scale_window(&mut ui, 150, (1200., 800.));
    ui.click("questions-next");
    ui.wait_until("the second question, from its top", |window, _, _| {
        shown_whole(window, "question-checks-checks-1")
    });
    ui.click("question-checks-checks-2");
    ui.click("questions-next");
    ui.wait_until("the last question", |window, _, _| {
        is_visible(window, "question-owner-owner-1")
    });
    ui.act(|window, _| {
        assert_pinned(
            window,
            &["questions-submit", "approval-decline", "input-header"],
        );
    });

    walk_down(&mut ui, "owner");
    ui.act(|window, cx| window.input("Pat", cx));
    ui.shot("last");
    ui.act(|window, _| {
        assert_pinned(
            window,
            &["questions-submit", "approval-decline", "input-header"],
        );
    });
    ui.click("questions-submit");

    ui.wait_for_session("the answered turn", |session| {
        session.state() == &RunState::Idle && session.inputs().is_empty()
    });
    // Down moves a single choice's pick with the keyboard, to the eighth.
    assert_eq!(
        last_reply(&mut ui),
        "you answered checks=checks-2; owner=Pat; scope=scope-8"
    );
}

/// Clicks the first answer to `question`, then walks the keyboard down
/// the rest to the box for the user's own text, waiting for each to come
/// into view whole as it takes the keyboard.
fn walk_down(ui: &mut Harness, question: &str) {
    let first = SharedString::from(format!("question-{question}-{question}-1"));
    ui.act(|window, cx| window.click(first, cx));
    let answers = (2..=8).map(|n| format!("question-{question}-{question}-{n}"));
    for id in answers.chain([format!("question-{question}-other")]) {
        let id = SharedString::from(id);
        ui.act(|window, cx| window.press("down", cx));
        ui.wait_until(&format!("{id} in view"), |window, _, _| {
            shown_whole(window, id.clone())
        });
    }
}

/// Asserts that each of `ids` shows whole in the window, as the card's
/// title and buttons do whatever the height of what scrolls between them.
fn assert_pinned(window: &Window, ids: &[&'static str]) {
    for &id in ids {
        assert!(
            shown_whole(window, id),
            "{id} shows whole: {:?} in {:?}",
            window.try_find(id).map(|element| element.bounds()),
            window.viewport_size()
        );
    }
}

/// Asserts the card leaves the transcript its share of the session view.
fn assert_share(window: &Window) {
    let view = window.find("session-view").bounds().size.height;
    let card = window.find("input-card").bounds().size.height;
    assert!(
        card <= view * CARD_MAX_SHARE + px(1.),
        "the transcript keeps its strip: {card:?} of {view:?}"
    );
}

/// Whether element `id` shows whole: in the window, and inside the card's
/// scrolling part if it is in one.
fn shown_whole(window: &Window, id: impl Into<ElementId>) -> bool {
    let Some(element) = window
        .try_find(id)
        .filter(gpui_kit::test::ElementSnapshot::visible)
    else {
        return false;
    };
    let mut room = Bounds::new(gpui_kit::Point::default(), window.viewport_size());
    if element.path().contains(&ElementId::from("input-card-body")) {
        room = room.intersect(&window.find("input-card-body").bounds());
    }
    let bounds = element.bounds();
    room.intersect(&bounds) == bounds
}
