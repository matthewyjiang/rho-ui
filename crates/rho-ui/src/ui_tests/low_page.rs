//! A request that waits where a phone's own keyboard leaves room for it or
//! for the message, not both.

use gpui_kit::{point, InputEvent as _, ScrollDelta, ScrollEvent};

use rho_ui_core::fake_daemon::Pose;

use super::{
    composer_footer::{footer_fits, full_footer},
    history::tap,
    *,
};
use crate::{design::FINGER, keys::AsPage};

const PAGE: (f32, f32) = (402., 731.);

/// What a keyboard leaves of a small phone on its side.
const STRIP: (f32, f32) = (667., 149.);

/// A phone's page with a reply on it.
fn start(name: &'static str) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    replied(&mut ui);
    ui.cx.update(|cx| cx.set_global(AsPage));
    ui.act(|window, _| window.activate_window());
    scale_window(&mut ui, 100, PAGE);
    ui
}

#[track_caller]
fn assert_whole(ui: &mut Harness, ids: &[&'static str]) {
    for &id in ids {
        assert!(is_whole(ui, id), "{id} leaves the page");
    }
}

/// Where a phone's keyboard leaves room for a request or the message, one
/// that comes while the user writes shows its header and leaves them the
/// keyboard. Opened, it can be read and answered, with the permission mode in
/// sight, and the message is there to go back to.
#[test]
fn a_request_can_be_answered_over_a_phones_keyboard() {
    let cases = [
        (
            "secret",
            "question-reason",
            &["secret-value", "secret-save", "approval-decline"][..],
        ),
        (
            "list the files",
            "approval-subject",
            &["approval-allow-once", "approval-deny"],
        ),
        (
            "questions",
            "question-lang-rust",
            &["questions-next", "approval-decline"],
        ),
    ];
    for (asks, words, answers) in cases {
        let mut ui = start("phone-low");
        ui.send(asks);
        ui.type_in("half a message");
        ui.wait_until("the request", |window, _, _| {
            is_visible(window, "input-header")
        });
        for size in [STRIP, (320., 228.)] {
            let shot = |what: &str| format!("{}-{}x{}-{what}", &asks[..4], size.0, size.1);
            scale_window(&mut ui, 100, size);
            ui.shot(&shot("writing"));
            ui.act(|window, cx| assert!(window.has_focused_input(cx), "{asks} at {size:?}"));
            let (header, composer) = (ui.bounds_of("input-header"), ui.bounds_of("composer"));
            assert!(
                header.bottom() <= composer.top(),
                "the composer covers what waits: {asks} at {size:?}"
            );
            assert_whole(
                &mut ui,
                &["input-header", "composer", "composer-stop", "config-mode"],
            );

            tap(&mut ui, &"input-header".into());
            ui.settle();
            scroll_card(&mut ui, px(1000.));
            ui.shot(&shot("asks"));
            assert_whole(&mut ui, &["input-header", "input-card", "input-mode"]);
            let middle = ui.bounds_of("input-card-body").size.height;
            assert!(
                middle >= px(24.),
                "{middle:?} is under a line: {asks} at {size:?}"
            );
            let back = ui.bounds_of("questions-toggle").size;
            assert!(
                back.width >= FINGER && back.height >= FINGER,
                "the way back is {back:?}: {asks} at {size:?}"
            );
            assert_reached_in_card(&mut ui, words);
            for id in answers {
                assert_reached_in_card(&mut ui, id);
            }
            ui.shot(&shot("answers"));

            tap(&mut ui, &"questions-toggle".into());
            ui.settle();
            assert_eq!(ui.composer_text(), "half a message");
        }
        tap(&mut ui, &"questions-toggle".into());
        ui.settle();
        let refuse = answers[answers.len() - 1];
        assert_reached_in_card(&mut ui, refuse);
        ui.click(refuse);
        ui.wait_for_session("the answered turn", |session| {
            session.state() == &RunState::Idle && session.inputs().is_empty()
        });
        assert_eq!(ui.composer_text(), "half a message");
    }
}

/// A field that takes the keyboard before it is drawn is drawn: a request that
/// comes to an empty composer, one that follows an answered one, and one that a
/// mouse opens.
#[test]
fn a_request_that_takes_the_keyboard_is_opened_for_it() {
    let mut ui = start("phone-low-takes");
    scale_window(&mut ui, 100, STRIP);
    ui.send("secret");
    assert_opened(&mut ui, "one that comes", Some("secret-value"));

    let id = active_key(&mut ui).id;
    ui.fake().pose(id.as_str(), Pose::Question("Another"));
    ui.wait_for_session("both requests", |session| session.inputs().len() == 2);
    ui.act(|window, cx| {
        window.input("ghp_new", cx);
        window.press("enter", cx);
    });
    ui.wait_for_session("the first answered", |session| session.inputs().len() == 1);
    assert_opened(&mut ui, "one that follows", None);
    // The first goes to an answer from the question, the next picks one.
    for _ in 0..2 {
        ui.act(|window, cx| window.press("down", cx));
    }
    assert_reached_in_card(&mut ui, "questions-next");
    ui.click("questions-next");
    // Its answers lie under what shows of it.
    ui.wait_until("the next question, once one is picked", |window, _, _| {
        window.try_find("question-checks-fmt").is_some()
    });

    let mut ui = start("phone-low-click");
    ui.send("secret");
    ui.type_in("half a message");
    scale_window(&mut ui, 100, STRIP);
    ui.click("questions-toggle");
    assert_opened(&mut ui, "one that is clicked", Some("secret-value"));
}

/// The request is open and, with a `field` for the user's words, that field has
/// the keyboard.
#[track_caller]
fn assert_opened(ui: &mut Harness, what: &str, field: Option<&'static str>) {
    ui.wait_until(what, |window, _, _| is_visible(window, "questions-toggle"));
    ui.settle();
    ui.act(|window, cx| {
        // The button's label tells the request's shape.
        let shape = window.find("questions-toggle").label().map(str::to_owned);
        let focused = field.map(|id| window.try_find(id).and_then(|field| field.focused()));
        let anywhere = window.focused(cx).is_some();
        assert!(
            is_visible(window, "input-card-body") && focused.is_none_or(|it| it == Some(true)),
            "{what}: the button says {shape:?}, {field:?} focused: {focused:?}, \
             a focus anywhere: {anywhere}"
        );
    });
}

/// The box the user types in shows as a keyboard leaves its request a strip:
/// one that opens there, and one tapped before the keyboard rose.
#[test]
fn a_requests_box_is_in_view_while_typed_in() {
    let mut ui = start("phone-low-secret");
    scale_window(&mut ui, 100, STRIP);
    ui.send("secret");
    assert_in_view(&mut ui, "secret-value");

    for (asks, field) in [("list the files", "input-text"), ("secret", "secret-value")] {
        let mut ui = start("phone-low-tapped");
        scale_window(&mut ui, 100, (667., 320.));
        ui.send(asks);
        ui.wait_until("the request", |window, _, _| is_visible(window, field));
        tap(&mut ui, &field.into());
        scale_window(&mut ui, 100, STRIP);
        assert_in_view(&mut ui, field);
    }
}

#[track_caller]
fn assert_in_view(ui: &mut Harness, field: &'static str) {
    ui.wait_until(field, |window, _, _| window.try_find(field).is_some());
    ui.settle();
    ui.shot("typing");
    let (at, middle) = (ui.bounds_of(field), ui.bounds_of("input-card-body"));
    assert!(
        middle.top() <= at.top() && at.bottom() <= middle.bottom(),
        "{field} at {at:?} is out of {middle:?}"
    );
}

/// The composer keeps its room while one of its menus has the keyboard, also
/// with find open, and its text keeps its own beside a long model name.
#[test]
fn a_composers_menu_opens_beside_a_waiting_request() {
    let mut ui = full_footer("phone-low-menus");
    ui.send("list files");
    ui.wait_for_session("the request", |session| !session.inputs().is_empty());
    ui.cx.update(|cx| cx.set_global(AsPage));
    scale_window(&mut ui, 100, STRIP);
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, "find-bar")));
    assert_whole(&mut ui, &["input-header", "input-mode"]);
    tap(&mut ui, &"questions-toggle".into());
    ui.settle();
    ui.shot("composer");
    ui.act(|window, _| {
        footer_fits(window, px(0.), "composer-stop");
        let text = window.within("composer").find("input-state").bounds();
        assert!(
            text.size.width >= px(128.),
            "the model leaves the message {text:?}"
        );
    });
    for (button, menu) in [
        ("config-mode", "popup-menu"),
        ("config-panel", "config-panel-content"),
        ("mcp-status-button", "mcp-status-servers"),
    ] {
        ui.click(button);
        ui.settle();
        ui.shot(button);
        ui.act(|window, _| {
            assert!(is_visible(window, menu), "{button} opens nothing");
            assert!(is_visible(window, "composer"), "{button} is gone");
        });
        ui.act(|window, cx| window.press("escape", cx));
        ui.settle();
    }
}

/// The card's middle scrolls to show `id` whole, or nothing but `id`.
#[track_caller]
fn assert_reached_in_card(ui: &mut Harness, id: &'static str) {
    let (at, middle) = (ui.bounds_of(id), ui.bounds_of("input-card-body"));
    scroll_card(ui, middle.bottom() - at.bottom());
    let (at, middle) = (ui.bounds_of(id), ui.bounds_of("input-card-body"));
    let shown = middle.intersect(&at).size.height;
    let most = at.size.height.min(middle.size.height);
    assert!(
        shown >= most - px(1.),
        "{shown:?} of {id} at {at:?} in {middle:?}"
    );
}

fn scroll_card(ui: &mut Harness, by: Pixels) {
    ui.act(|window, cx| {
        let scroll = ScrollEvent {
            position: window.find("input-card-body").bounds().center(),
            delta: ScrollDelta::Pixels(point(px(0.), by)),
            ..Default::default()
        };
        window.dispatch_event(scroll.to_platform_input(), cx);
    });
    ui.settle();
}
