//! The session's commands read again from their files: as the composer
//! begins a command, and before a send that names one the list lacks.

use gpui_kit::test::TestWindowExt as _;
use rho_ui_core::fake_daemon::{CommandRefresh, Script};
use rho_ui_core::{Entry, Runtime};

use super::{is_visible, Harness};

/// Opens saved session `s1` and waits for its commands.
fn open_session(name: &'static str, script: Script) -> Harness {
    let mut ui = Harness::start(name, script);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("its commands", |session| !session.commands().is_empty());
    ui
}

/// Waits for the session to show the user message `text`.
fn wait_for_message(ui: &mut Harness, text: &str) {
    ui.wait_for_session("the message", |session| {
        session
            .entries()
            .iter()
            .any(|entry| matches!(entry, Entry::User(sent) if sent.text() == text))
    });
}

/// A template written after the session opened is offered once a command
/// begins, also after a send emptied the composer. A send naming one the
/// list lacks waits for a read: it goes once the session lists it, and is
/// refused, as typed, when it doesn't.
#[test]
fn templates_written_while_a_session_is_open_are_offered_and_run() {
    let mut ui = open_session("command-refresh", Script::default());
    ui.fake().write_template("ship");
    ui.type_in("/");
    ui.wait_until("the new template", |window, _, _| {
        is_visible(window, "completion-prompt:ship")
    });
    ui.shot("offered");

    // Written after that read: the list lacks it until the send reads it.
    ui.fake().write_template("deploy");
    let reads = ui.fake().command_reads();
    ui.type_in("prompt:deploy now");
    ui.act(|window, cx| window.press("enter", cx));
    wait_for_message(&mut ui, "/prompt:deploy now");
    assert!(ui.fake().command_reads() > reads, "the send read the list");
    assert!(ui.session().lists_command("prompt:deploy"));
    assert_eq!(ui.fake().prompts("s1"), 1);

    ui.fake().write_template("release");
    ui.type_in("/");
    ui.wait_until("the template written since the send", |window, _, _| {
        is_visible(window, "completion-prompt:release")
    });
    ui.type_in("prompt:nope");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the refusal", |window, _, _| {
        is_visible(window, "composer-refusal")
    });
    ui.shot("unknown");
    assert_eq!(ui.composer_text(), "/prompt:nope", "the message stays");
    assert_eq!(ui.fake().prompts("s1"), 1, "nothing more was sent");
}

/// A read that fails says why, and the message stays unsent.
#[test]
fn a_failed_read_of_the_commands_shows_why() {
    let script = Script {
        command_refresh: CommandRefresh::Failing,
        ..Script::default()
    };
    let mut ui = open_session("command-refresh-failed", script);
    ui.send("/prompt:ship");
    ui.wait_until("why the send stopped", |window, _, _| {
        is_visible(window, "composer-refusal")
    });
    ui.shot("failed");
    assert_eq!(ui.composer_text(), "/prompt:ship");
    assert_eq!(ui.fake().prompts("s1"), 0);
}

/// A daemon from before the read keeps the session's list, and a command
/// it lacks goes as typed, for the daemon to run.
#[test]
fn an_older_daemon_keeps_the_list_and_sends_as_typed() {
    let script = Script {
        command_refresh: CommandRefresh::Missing,
        ..Script::default()
    };
    let mut ui = open_session("command-refresh-older", script);
    ui.type_in("/");
    ui.wait_for_daemon("the read", |fake| fake.command_reads() == 1);
    ui.frame();
    ui.act(|window, _| {
        assert!(
            is_visible(window, "completion-prompt:review"),
            "the list stays"
        );
    });
    ui.type_in("prompt:ship");
    ui.act(|window, cx| window.press("enter", cx));
    wait_for_message(&mut ui, "/prompt:ship");
    assert_eq!(ui.fake().command_reads(), 1, "it is asked once");
}

/// rho lists no commands of an agent on another runtime, so a session on
/// one sends a namespaced command as typed, for its agent to run.
#[test]
fn a_session_on_another_runtime_sends_its_commands_as_typed() {
    let mut ui = Harness::start("command-refresh-claude", Script::default());
    ui.fake().run_on_claude("s1");
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("Claude Code", |session| {
        session.engine().external() == Some(Runtime::ClaudeCode)
    });
    ui.send("/myplugin:review");
    wait_for_message(&mut ui, "/myplugin:review");
    assert_eq!(ui.fake().command_reads(), 0);
}
