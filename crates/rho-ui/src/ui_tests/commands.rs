//! The session's commands, which only a prompt runs: while a turn runs,
//! one stays in the composer, which says so.

use rho_ui_core::fake_daemon::Script;
use rho_ui_core::Entry;

use super::*;

/// Presses Enter with the composer as it is.
fn enter(ui: &mut Harness) {
    ui.act(|window, cx| window.press("enter", cx));
}

/// Steered or queued, a command would reach the agent as text. A listed
/// one stays in the composer, as a phone's keyboard may write it too, with
/// a warning that goes with the turn or the text, and runs once sent after
/// the turn. One sent as the daemon begins a turn of its own comes back.
/// A `/word` the session doesn't list steers as any text does.
#[test]
fn a_command_waits_in_the_composer_for_the_turn_to_end() {
    let mut ui = Harness::start("command-mid-turn", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("its commands", |session| !session.commands().is_empty());

    ui.send("/compact busy");
    ui.wait_until("the command back", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).composer_text(cx) == "/compact busy")
    });
    ui.wait_for_session("the daemon's own turn over", |session| {
        let told = |entry: &Entry| matches!(entry, Entry::Agent(m) if m.text() == "Back to you.");
        !session.state().is_busy() && session.entries().iter().any(told)
    });
    assert_eq!(
        ui.composer_text(),
        "/compact busy",
        "it doesn't go by itself"
    );
    ui.act(|window, cx| window.press("secondary-a", cx));
    ui.type_in("flaky");
    enter(&mut ui);
    ui.wait_for_session("a turn", |session| session.state().is_busy());
    ui.send("/word");
    ui.wait_for_session("the steer read, which ends the turn", |session| {
        let read = |entry: &Entry| matches!(entry, Entry::Agent(m) if m.text() == "steered: /word");
        !session.state().is_busy() && session.entries().iter().any(read)
    });

    ui.send("flaky");
    ui.wait_for_session("a turn that runs on", |session| session.state().is_busy());

    ui.send("/Compact keep\nthe names ");
    ui.wait_until("the warning", |window, _, _| {
        is_visible(window, "composer-refusal")
    });
    shots(&mut ui, "warning");
    assert_eq!(ui.composer_text(), "/Compact keep\nthe names ");

    ui.act(|window, cx| window.press("secondary-a", cx));
    ui.type_in("later");
    ui.wait_until("no warning for other text", |window, _, _| {
        !is_visible(window, "composer-refusal")
    });
    ui.act(|window, cx| window.press("secondary-a", cx));

    // The session lists this one only once the send has read its commands.
    let reads = ui.fake().command_reads();
    ui.type_in("/");
    ui.wait_for_daemon("the read", |fake| fake.command_reads() > reads);
    ui.fake().write_template("ship");
    ui.type_in("prompt:ship it");
    enter(&mut ui);
    ui.wait_until("the warning for a new command", |window, _, _| {
        is_visible(window, "composer-refusal")
    });
    assert_eq!(ui.composer_refusal(), None, "no other refusal");
    assert_eq!(ui.composer_text(), "/prompt:ship it");

    ui.act(|window, cx| window.press("secondary-a", cx));
    ui.send("/compact");
    ui.wait_until("the warning again, no menu over it", |window, _, _| {
        is_visible(window, "composer-refusal") && !is_visible(window, "completion-compact")
    });
    let id = ui.session().id().clone();
    ui.fake().finish_retry(&id);
    ui.wait_until("the turn over, and its warning", |window, cx, app| {
        app.active_session()
            .is_some_and(|view| !view.read(cx).session().state().is_busy())
            && !is_visible(window, "composer-refusal")
    });
    assert_eq!(ui.composer_text(), "/compact");
    let prompts = ui.fake().prompts("s1");
    enter(&mut ui);
    ui.wait_for_daemon("the command", |fake| fake.prompts("s1") == prompts + 1);
    assert_eq!(ui.composer_text(), "");
    assert_eq!(ui.fake().steers("s1").len(), 1, "no command steered");
}
