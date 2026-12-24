//! The surfaces a session's `ui` tool shows, drawn and operated in the
//! transcript. The fake daemon's prompt "ui" shows a form its call waits
//! on, "widen" changes it, and "gallery" shows every component of the
//! basic catalog.

use gpui_kit::component::message_scroller::MessageScrollerState;
use rho_ui_core::{fake_daemon::surface::REFUSED_EVENT, surface::Target};
use serde_json::json;

use super::*;
use crate::surface_view::{element_id, Part};

/// The ID of what draws the component `component` of `surface`.
fn control(surface: &str, component: &str) -> SharedString {
    element_id(surface, Part::Control(&Target::new(component)))
}

/// Whether element `id` is drawn at all. A surface is one transcript row,
/// so a tall one is drawn whole while only part of it is in view.
fn is_drawn(window: &Window, id: &SharedString) -> bool {
    window.try_find(id.clone()).is_some()
}

/// Whether button `id` is drawn and can be pressed.
fn is_enabled(window: &Window, id: &SharedString) -> bool {
    window
        .try_find(id.clone())
        .is_some_and(|button| button.disabled() != Some(true))
}

/// Scrolls the transcript to its first row, so the top of a surface taller
/// than the window is in view.
fn scroll_to_top(ui: &mut Harness) {
    scroll(ui, |scroller, cx| {
        scroller.scroll_to_item(0, cx);
    });
}

/// Scrolls the transcript to its end, so the foot of a surface taller than
/// the window is in view.
fn scroll_to_end(ui: &mut Harness) {
    scroll(ui, MessageScrollerState::scroll_to_end);
}

/// Scrolls the transcript as `by` does.
fn scroll(
    ui: &mut Harness,
    by: impl FnOnce(&mut MessageScrollerState, &mut gpui_kit::Context<'_, MessageScrollerState>),
) {
    let app = ui.app.clone();
    let scroller = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).transcript().scroller().clone()
    });
    ui.cx.update(|cx| scroller.update(cx, by));
    ui.frame();
}

/// A waiting `ui` call's form draws under the call, its button disabled
/// until the form's check passes, and while a number field holds text
/// that is not a number, which stays out of the data model. What the user
/// types and picks reaches the session with the button's event. The form
/// stays in the transcript and reopens when its turn ends;
/// a later call changes it and lets it send again. It says so once the session
/// refuses an action from it.
#[test]
fn a_form_sends_once_until_the_turn_ends_or_the_form_changes() {
    let mut ui = Harness::start("surface-form", Script::default());
    let (name, deploy) = (control("deploy", "name"), control("deploy", "deploy"));
    new_session_with(&mut ui, "ui");
    ui.wait_until("the form", |window, _, _| {
        is_visible(window, name.clone()) && is_visible(window, deploy.clone())
    });
    ui.act(|window, _| {
        assert!(!is_enabled(window, &deploy), "the service has no name yet");
    });
    shots(&mut ui, "empty");

    ui.act(|window, cx| {
        window.click(name.clone(), cx);
        window.input("api", cx);
    });
    ui.wait_until("the check to pass", |window, _, _| {
        is_enabled(window, &deploy)
    });
    ui.act(|window, cx| window.click(control("deploy", "notify"), cx));
    let production = element_id("deploy", Part::Option(&Target::new("env"), 1));
    ui.act(|window, cx| window.click(production, cx));

    let (timeout, problem) = (
        control("deploy", "timeout"),
        element_id("deploy", Part::Problem(&Target::new("timeout"))),
    );
    // Kit's number input masks what it takes, so the text that is not
    // yet a number is a lone sign, in place of the "30" the form holds.
    // Its text is centred, so the click lands mid-text: move to the end
    // before deleting.
    ui.act(|window, cx| {
        window.click(timeout.clone(), cx);
        window.press("right", cx);
        window.press("right", cx);
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.input("-", cx);
    });
    ui.wait_until("the number field to refuse the text", |window, _, _| {
        // Cancel too: each event of this form sends its whole data model.
        is_visible(window, problem.clone())
            && !is_enabled(window, &deploy)
            && !is_enabled(window, &control("deploy", "cancel"))
    });
    shots(&mut ui, "not-a-number");
    ui.act(|window, cx| {
        window.press("backspace", cx);
        window.input("30", cx);
    });
    ui.wait_until("the number field to take the text", |window, _, _| {
        !is_drawn(window, &problem) && is_enabled(window, &deploy)
    });
    shots(&mut ui, "filled");

    ui.act(|window, cx| window.click(deploy.clone(), cx));
    let session = ui.session().id().clone();
    ui.wait_for_daemon("the action", |fake| {
        !fake.surface_actions(&session).is_empty()
    });
    let sent = ui.fake().surface_actions(&session).remove(0);
    assert_eq!(sent.surface, "deploy");
    assert_eq!(sent.action["action"]["name"], "deploy");
    assert_eq!(
        sent.action["action"]["context"],
        json!({"name": "api", "env": ["production"]})
    );
    let model = sent.data_model.expect("the form sends its data model");
    let model = &model["surfaces"]["deploy"];
    assert_eq!(
        (&model["notify"], &model["timeout"]),
        (&json!(false), &json!("30")),
        "the number field kept its text out of the model"
    );

    ui.wait_for_session("the turn to finish", |session| {
        session.state() == &RunState::Idle
    });
    assert_eq!(last_reply(&mut ui), "you sent deploy");
    // The turn's working folds; the form does not fold with it.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the working folded", |window, _, _| {
        !is_visible(window, "step-1") && is_visible(window, name.clone())
    });

    ui.act(|window, _| assert!(is_enabled(window, &deploy)));
    widen(&mut ui, &session);
    ui.wait_until("the answer receipt", |window, _, _| {
        window.find(deploy.clone()).label() == Some("Deploy, sent")
    });
    let cancel = control("deploy", "cancel");
    ui.act(|window, _| {
        assert!(!is_enabled(window, &deploy));
        assert!(!is_enabled(window, &cancel));
    });
    shots(&mut ui, "sent");
    refuse_answer(&mut ui, &session);
}

/// A fresh call reopens the buttons, but the session can close the form.
fn refuse_answer(ui: &mut Harness, session: &SessionId) {
    ui.send("widen");
    let refuse = control("deploy", "stale");
    ui.wait_until("a fresh set of choices", |window, _, _| {
        is_enabled(window, &refuse)
    });
    ui.act(|window, cx| window.click(refuse.clone(), cx));
    ui.wait_for_daemon("the refused action", |fake| {
        fake.surface_actions(session).len() == 3
    });
    let names: Vec<_> = ui
        .fake()
        .surface_actions(session)
        .iter()
        .map(|sent| sent.action["action"]["name"].clone())
        .collect();
    assert_eq!(names, ["deploy", "deploy", REFUSED_EVENT]);
    // The line is the panel's last, which can sit below the window.
    let stale = element_id("deploy", Part::Stale);
    ui.wait_until("the form to say it is out of date", |window, _, _| {
        is_drawn(window, &stale)
    });
    let deploy = control("deploy", "deploy");
    ui.act(|window, _| {
        assert!(
            !is_enabled(window, &deploy),
            "a stale form takes no more actions"
        );
    });
    ui.shot("stale");
}

/// While a number field holds text that is not a number, a button whose
/// event reads what the user entered is disabled, and one whose event reads
/// none of it, as a form's Cancel, still sends it.
#[test]
fn a_button_that_sends_no_input_works_while_a_number_is_invalid() {
    let mut ui = Harness::start("surface-cancel", Script::default());
    let (submit, cancel) = (control("gallery", "primary"), control("gallery", "plain"));
    let number = control("gallery", "number");
    let problem = element_id("gallery", Part::Problem(&Target::new("number")));
    new_session_with(&mut ui, "gallery");
    ui.wait_until("the gallery", |window, _, _| is_drawn(window, &number));
    ui.wait_for_session("the turn to finish", |session| {
        session.state() == &RunState::Idle
    });
    // Past the turn's fold, so the clicks land where the form stays.
    ui.cx.advance_clock(Duration::from_secs(1));
    scroll_to_top(&mut ui);
    ui.act(|window, cx| {
        window.click(number.clone(), cx);
        window.press("right", cx);
        window.press("right", cx);
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.input("-", cx);
    });
    ui.wait_until("the number field to refuse the text", |window, _, _| {
        is_drawn(window, &problem) && !is_enabled(window, &submit)
    });
    ui.act(|window, _| assert!(is_enabled(window, &cancel)));

    scroll_to_end(&mut ui);
    ui.act(|window, cx| window.click(cancel.clone(), cx));
    let session = ui.session().id().clone();
    ui.wait_for_daemon("the action", |fake| {
        !fake.surface_actions(&session).is_empty()
    });
    let sent = ui.fake().surface_actions(&session).remove(0);
    assert_eq!(sent.action["action"]["name"], "plain");
    assert_eq!(sent.data_model, None);
}

/// Sends the prompt "widen", whose call raises the form's replicas to 20
/// and names the service's example `web`: the form moves under it, its
/// controls changed. The form's middle replica, sent with Deploy, is about
/// 10 of 1 to 20; of the old 1 to 10, it was about 5.
fn widen(ui: &mut Harness, session: &SessionId) {
    let (name, deploy) = (control("deploy", "name"), control("deploy", "deploy"));
    let replicas = control("deploy", "replicas");
    ui.send("widen");
    ui.wait_until("the widened form", |window, _, _| {
        window
            .try_find(name.clone())
            .is_some_and(|name| name.placeholder() == Some("web"))
            && is_visible(window, replicas.clone())
    });
    ui.act(|window, cx| window.click(replicas.clone(), cx));
    ui.act(|window, cx| window.click(deploy.clone(), cx));
    ui.wait_for_daemon("the second action", |fake| {
        fake.surface_actions(session).len() == 2
    });
    let sent = ui.fake().surface_actions(session).remove(1);
    let model = sent.data_model.expect("the form sends its data model");
    let slid = model["surfaces"]["deploy"]["replicas"].as_f64();
    assert!(
        slid.is_some_and(|replicas| (10.0..=11.0).contains(&replicas)),
        "{slid:?}"
    );
}

/// Every component of the basic catalog draws, in tabs that switch. A
/// session the daemon detached as fallen behind carries on from its
/// cursor in the same view, and across a restart, after its saved turn:
/// the tab picked and the turn unfolded stay, and the surface is drawn
/// once.
#[test]
fn the_gallery_draws_and_survives_falling_behind_and_restarts() {
    let mut ui = Harness::start("surface-gallery", Script::default());
    new_session_with(&mut ui, "gallery");
    let short = control("gallery", "short");
    let inputs = [
        short.clone(),
        control("gallery", "secret"),
        control("gallery", "agree"),
        element_id("gallery", Part::Option(&Target::new("one"), 1)),
        element_id("gallery", Part::Option(&Target::new("many"), 1)),
        // A toggle group does not register itself; its chips do.
        element_id("gallery", Part::Option(&Target::new("chips"), 0)),
        element_id("gallery", Part::SliderValue(&Target::new("volume"))),
        control("gallery", "primary"),
        control("gallery", "modal"),
    ];
    ui.wait_until("the gallery", |window, _, _| is_drawn(window, &short));
    // Each input is drawn with the surface; `find` names one that is not,
    // with every element that is.
    ui.act(|window, _| {
        for id in inputs {
            let _found = window.find(id);
        }
    });
    ui.wait_for_session("the turn to finish", |session| {
        session.state() == &RunState::Idle
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "inputs");

    ui.act(|window, cx| window.click(control("gallery", "modal"), cx));
    let modal = element_id("gallery", Part::Modal(&Target::new("modal")));
    ui.wait_until("the modal", |window, _, _| {
        is_visible(window, modal.clone())
    });
    // Past the dialog's fade in, so the shot shows it whole.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("modal");
    ui.act(|window, cx| window.press("escape", cx));
    // Past its fade out, so the clicks below reach the transcript.
    ui.cx.advance_clock(Duration::from_secs(1));

    scroll_to_top(&mut ui);
    ui.act(|window, cx| window.within(control("gallery", "tabs")).click(1usize, cx));
    let picture = control("gallery", "picture");
    ui.wait_until("the media tab", |window, _, _| {
        is_drawn(window, &picture) && !is_drawn(window, &short)
    });
    shots(&mut ui, "media");

    ui.toggle_turn("worked-0");
    // The `ui` call, a step of its own.
    ui.wait_until("the turn's working", |window, _, _| {
        is_visible(window, "step-1")
    });
    let app = ui.app.clone();
    let view = ui
        .cx
        .update(|cx| app.read(cx).active_session().expect("a session is open"));
    let session = ui.session().id().clone();
    ui.fake().fall_behind(&session);
    ui.wait_for_daemon("the session attached again", |fake| {
        fake.attaches(session.as_str()) == 2
    });
    ui.wait_for_session("the session caught up", |session| !session.is_replaying());
    ui.frame();
    let same = ui
        .cx
        .update(|cx| app.read(cx).active_session() == Some(view.clone()));
    assert!(same, "the same view follows the session");
    let panel = element_id("gallery", Part::Panel);
    ui.act(|window, _| {
        assert!(is_drawn(window, &picture), "the media tab stays picked");
        assert!(!is_drawn(window, &short));
        assert!(is_visible(window, "step-1"), "the turn stays unfolded");
        assert_eq!(window.find_all(panel.clone()).len(), 1);
    });
    ui.shot("caught-up");

    ui.fake().restart();
    ui.wait_for_daemon("the session resumed after its turn", |fake| {
        fake.resumes(session.as_str()) == 1
    });
    ui.wait_for_session("the session caught up", |session| !session.is_replaying());
    ui.frame();
    ui.act(|window, _| {
        assert!(is_drawn(window, &picture), "the media tab stays picked");
        assert!(is_visible(window, "step-1"), "the turn stays unfolded");
        assert_eq!(window.find_all(panel.clone()).len(), 1);
    });
}
