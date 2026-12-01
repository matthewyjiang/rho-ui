//! A secret an MCP server reads, which the agent asks the user for: the
//! card's masked box, Save, and Decline. The fake daemon asks for one on the
//! prompt "secret" and stores the value it gets, as rho does.

use gpui_kit::Role;
use rho_ui_core::fake_daemon::{SECRET_NAME, SECRET_SERVER};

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
