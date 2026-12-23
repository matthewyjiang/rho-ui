//! A secret the agent asks the user for: the card's masked box, Give or
//! Save, and Decline. The fake daemon asks for one for the session's
//! commands on the prompt "session secret", and for an MCP server, which it
//! stores, on "secret", as rho before 3.16 does.

use gpui_kit::Role;
use rho_ui_core::fake_daemon::{SECRET_NAME, SECRET_SERVER, SESSION_SECRET_NAME};

use super::*;

/// The secret is typed masked. Enter sends it, and the box lets go of it
/// as it goes: a refused value is not left there to send again, and the
/// keyboard comes back to the box, so the next one the user types reaches
/// the daemon alone rather than the composer. Esc declines, rather than
/// stopping the turn, and the turn goes on. A request that closes
/// elsewhere while the user types takes the keyboard nowhere, so the rest
/// of the secret can't reach the composer and the agent.
#[test]
fn a_secret_is_typed_masked_saved_once_and_declined_with_esc() {
    let mut ui = Harness::start("secret", Script::default());
    new_session_with(&mut ui, "secret");
    // Where the secret goes, and why the agent asks, show above the box:
    // the agent may have written the server's config.
    ui.wait_until("the secret card", |window, _, _| {
        [
            "approval-detail",
            "question-reason",
            "secret-value",
            "secret-save",
        ]
        .into_iter()
        .all(|id| is_visible(window, id))
    });
    ui.click("secret-value");
    ui.act(|window, cx| window.input("refuse", cx));
    ui.act(|window, _| {
        let value = window.find("secret-value");
        assert_eq!(value.role(), Some(Role::PasswordInput), "{value:?}");
        assert_eq!(value.value(), None, "a masked box exposes no value");
    });
    ui.shot("masked");

    // The fake refuses "refuse": the request stays open, the box empty,
    // with the keyboard in it.
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the refusal", |window, _, _| {
        is_visible(window, "session-error")
    });
    assert_eq!(ui.session().inputs().len(), 1, "the request is still open");
    assert_eq!(ui.fake().asked_secret(SECRET_SERVER, SECRET_NAME), None);

    ui.act(|window, cx| window.input("ghp_new", cx));
    ui.click("secret-save");
    ui.wait_for_session("the turn going on", |session| {
        session.state() == &RunState::Idle && session.inputs().is_empty()
    });
    assert_eq!(
        ui.fake()
            .asked_secret(SECRET_SERVER, SECRET_NAME)
            .as_deref(),
        Some("ghp_new"),
        "only what was typed after the refusal"
    );
    assert_eq!(last_reply(&mut ui), "you gave the secret");
    ui.act(|window, cx| window.press("k->k", cx));
    assert_eq!(ui.composer_text(), "k", "saved, it gives the keyboard back");
    ui.act(|window, cx| window.press("backspace", cx));

    ui.send("secret");
    ui.wait_until("the secret card again", |window, _, _| {
        is_visible(window, "secret-value")
    });
    ui.click("secret-value");
    ui.act(|window, cx| {
        window.input("not this one", cx);
        window.press("escape", cx);
    });
    ui.wait_for_session("the declined turn", |session| {
        session.state() == &RunState::Idle && session.inputs().is_empty()
    });
    assert_eq!(last_reply(&mut ui), "you declined");
    ui.act(|window, cx| window.input("rest_of_it", cx));
    assert_eq!(ui.composer_text(), "", "the rest of the declined secret");
    ui.act(|window, cx| window.press("secondary-l", cx));

    ui.send("secret");
    ui.wait_until("the secret card a third time", |window, _, _| {
        is_visible(window, "secret-value")
    });
    ui.click("secret-value");
    ui.act(|window, cx| window.input("ghp_", cx));
    let id = ui.session().id().as_str().to_owned();
    ui.fake().decline_elsewhere(&id);
    ui.wait_until("the card gone, saying so", |window, _, _| {
        !is_visible(window, "secret-value") && is_visible(window, "session-error")
    });
    ui.act(|window, cx| window.input("rest_of_it", cx));
    ui.shot("closed-elsewhere");
    assert_eq!(
        ui.composer_text(),
        "",
        "the rest of the secret went nowhere"
    );
}

/// A secret for the session's commands says what gets it before the user
/// types. A value shorter than rho takes is not sent: it stays in the box,
/// and the card says why until the user types again. The next Enter gives
/// it, and the turn goes on; Decline turns down the next ask.
#[test]
fn a_session_secret_says_who_gets_it_and_refuses_a_short_value() {
    let mut ui = Harness::start("session-secret", Script::default());
    new_session_with(&mut ui, "session secret");
    ui.wait_until("the session secret card", |window, _, _| {
        ["approval-detail", "question-reason", "secret-value"]
            .into_iter()
            .all(|id| is_visible(window, id))
    });
    let request = ui.session().inputs()[0].clone();
    assert_eq!(request.title(), "Secret EXA_KEY for this session");
    assert_eq!(
        request.description(),
        Some(
            "Commands this session runs get it as $EXA_KEY until this turn ends; \
             the agent sees only the name"
        )
    );
    ui.act(|window, _| {
        assert_eq!(window.find("secret-save").label(), Some("Give"));
    });
    shots(&mut ui, "card");

    ui.click("secret-value");
    ui.act(|window, cx| {
        window.input("exa-123", cx);
        window.press("enter", cx);
    });
    ui.wait_until("the refusal", |window, _, _| {
        is_visible(window, "secret-refusal")
    });
    ui.act(|window, _| {
        let refusal = window.find("secret-refusal");
        assert_eq!(
            refusal.label(),
            Some("EXA_KEY must be at least 8 characters")
        );
    });
    shots(&mut ui, "refused");
    let id = ui.session().id().as_str().to_owned();
    assert_eq!(ui.session().inputs().len(), 1, "the request is still open");
    assert_eq!(ui.fake().session_secret(&id, SESSION_SECRET_NAME), None);

    ui.act(|window, cx| window.input("4567", cx));
    ui.wait_until("the refusal gone", |window, _, _| {
        !is_visible(window, "secret-refusal")
    });
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_session("the turn going on", |session| {
        session.state() == &RunState::Idle && session.inputs().is_empty()
    });
    assert_eq!(
        ui.fake()
            .session_secret(&id, SESSION_SECRET_NAME)
            .as_deref(),
        Some("exa-1234567"),
        "the value refused, with what was typed after it"
    );
    assert_eq!(last_reply(&mut ui), "you gave the secret");

    ui.send("session secret");
    ui.wait_until("the card again", |window, _, _| {
        is_visible(window, "approval-decline")
    });
    ui.click("approval-decline");
    ui.wait_for_session("the declined turn", |session| {
        session.state() == &RunState::Idle && session.inputs().is_empty()
    });
    assert_eq!(last_reply(&mut ui), "you declined");
}
