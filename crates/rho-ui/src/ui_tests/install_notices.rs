//! Installing Claude Code's adapter beside a message that it is missing: a
//! failed turn's card, a draft whose session was refused, and the note in
//! the settings of the sessions a session starts
//! (`session_settings/install_notice.rs`). The model picker's own Install
//! is `runtime_install.rs`'s.

use rho_ui_core::fake_daemon::{
    runtimes::{CLAUDE_INSTALL, CLAUDE_NEEDS_NODE},
    Answers, FakeInstall,
};
use rho_ui_core::Runtime;

use super::runtime_install::DENIED;
use super::runtimes::draft_on_claude;
use super::setup_agents::with_workstation;
use super::*;

/// Shoots `step` in each theme, and in a window 390 px wide.
fn shoot_sizes(ui: &mut Harness, step: &str) {
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(ui, step);
    scale_window(ui, 100, (390., 844.));
    shots(ui, &format!("{step}-narrow"));
    scale_window(ui, 100, (1200., 800.));
}

/// Waits for `button` to show an install under way.
fn wait_for_install(ui: &mut Harness, button: &'static str) {
    ui.wait_until("the install under way", |window, _, _| {
        is_visible(window, button) && !is_usable(window, button)
    });
}

/// A turn that failed without the adapter installs it from its card, by
/// keyboard: a failure says why, with the command and npm's output, and can
/// be tried again. Once it worked, the turn waits for Retry.
#[test]
fn a_failed_turn_installs_and_waits_for_retry() {
    let mut ui = Harness::start("install-turn", Script::default());
    draft_on_claude(&mut ui, "default");
    ui.fake()
        .lose_claude_code(FakeInstall::Fails(DENIED.to_owned()));
    ui.send("Port the lexer.");
    ui.wait_until("Install beside Retry", |window, _, _| {
        is_usable(window, "turn-install") && is_usable(window, "turn-retry")
    });
    shoot_sizes(&mut ui, "missing");
    let id = ui.session().id().to_string();
    let prompts = ui.fake().prompts(&id);

    ui.act(|window, cx| window.click("turn-install", cx));
    ui.wait_until("why it failed", |window, _, _| {
        is_visible(window, "turn-install-failed") && is_usable(window, "turn-install")
    });
    ui.click("turn-install-copy");
    let copied = ui
        .cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(CLAUDE_INSTALL));
    shoot_sizes(&mut ui, "failed");
    ui.click("turn-install-output");
    ui.wait_until("npm's output", |window, _, _| {
        is_visible(window, "turn-install-printed")
    });
    ui.act(|window, cx| window.press("escape", cx));

    ui.fake().lose_claude_code(FakeInstall::Works);
    ui.fake().hold(Answers::RuntimeInstalls);
    // Back from the composer, over Retry, Details and Copy command.
    for _ in 0..8 {
        ui.act(|window, cx| {
            if window.find("turn-install").focused() != Some(true) {
                window.press("shift-tab", cx);
            }
        });
        ui.frame();
    }
    ui.act(|window, _| assert_eq!(window.find("turn-install").focused(), Some(true)));
    ui.act(|window, cx| window.press("enter", cx));
    wait_for_install(&mut ui, "turn-install");
    shoot_sizes(&mut ui, "installing");
    ui.fake().release(Answers::RuntimeInstalls);
    ui.wait_until("Retry alone", |window, _, _| {
        !is_visible(window, "turn-install") && is_usable(window, "turn-retry")
    });
    ui.act(|window, cx| window.input("typed next", cx));
    ui.frame();
    assert_eq!(ui.fake().prompts(&id), prompts, "nothing retries by itself");
    assert_eq!(ui.composer_text(), "typed next", "it has the keyboard");
    shoot_sizes(&mut ui, "installed");
    ui.click("turn-retry");
    ui.wait_for_session("the turn, retried", |session| {
        matches!(session.state(), RunState::Idle)
    });
}

/// A draft refused without the adapter keeps its message, unsent, through
/// an install that leaves Node.js missing and one that works, which each
/// ask for its session again. A daemon that installs nothing offers none.
#[test]
fn a_refused_draft_installs_and_keeps_its_message() {
    let home = tempfile::tempdir().expect("a rho home");
    let daemon = FakeDaemon::start(Script::default());
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("install-draft", daemon.target(), Some(daemon), machines);
    draft_on_claude(&mut ui, "default");
    ui.type_in("Port the lexer.");
    ui.fake()
        .install_claude_code(Path::new("/rho-ui-test/no-adapter"));
    let lists = ui.fake().runtime_lists();
    ui.click("draft-no-project");
    ui.wait_until("the older daemon's refusal", |window, _, _| {
        is_visible(window, "draft-error-notice")
    });
    ui.wait_for_daemon("the check for an install", |fake| {
        fake.runtime_lists() > lists
    });
    ui.settle();
    ui.act(|window, _| assert!(!is_visible(window, "draft-install")));
    shoot_sizes(&mut ui, "older-daemon");

    ui.fake().lose_claude_code(FakeInstall::WithoutNode);
    ui.click("composer-send");
    ui.wait_until("Install", |window, _, _| is_usable(window, "draft-install"));
    shoot_sizes(&mut ui, "missing");
    ui.click("draft-install");
    ui.wait_until("what is still missing", |window, cx, app| {
        !is_visible(window, "draft-install")
            && app
                .draft()
                .and_then(|draft| draft.read(cx).error())
                .is_some_and(|why| why.ends_with(CLAUDE_NEEDS_NODE))
    });
    shoot_sizes(&mut ui, "needs-node");

    ui.fake().lose_claude_code(FakeInstall::Works);
    ui.click("composer-send");
    ui.wait_until("Install again", |window, _, _| {
        is_usable(window, "draft-install")
    });
    ui.fake().hold(Answers::RuntimeInstalls);
    ui.click("draft-install");
    wait_for_install(&mut ui, "draft-install");
    shoot_sizes(&mut ui, "installing");
    ui.fake().release(Answers::RuntimeInstalls);
    ui.wait_until("its session on Claude Code", |window, cx, app| {
        !is_visible(window, "draft-error-notice")
            && app.draft().is_some_and(|draft| {
                let draft = draft.read(cx);
                draft.composer_prompt(cx).text() == "Port the lexer."
                    && !draft.waits_to_send()
                    && draft.session().is_some_and(|session| {
                        !session.is_replaying()
                            && session.engine().runtime() == Some(Runtime::ClaudeCode)
                    })
            })
    });
    shoot_sizes(&mut ui, "installed");
    ui.click("composer-send");
    ui.wait_for_session("the message, sent", |session| {
        matches!(session.state(), RunState::Idle) && session.entries().len() > 1
    });
}

/// The note that the sessions a session starts can't run installs on the
/// session's machine, and goes once that worked. What the installer printed
/// opens over the panel, which stays open under it.
#[test]
fn the_child_sessions_note_installs_on_the_sessions_machine() {
    let local = FakeDaemon::start(Script::default());
    keep(&local, &["old"]);
    let remote = FakeDaemon::start(Script::default());
    keep(&remote, &["s1"]);
    remote.save_started_runtime(&SessionId::from("s1"), Runtime::ClaudeCode);
    remote.lose_claude_code(FakeInstall::Fails(DENIED.to_owned()));
    let machines = with_workstation(&remote);
    let mut ui = Harness::open_with("install-child", local.target(), Some(local), machines);
    ui.click("session-workstation-s1");
    ui.wait_until("the session settings, open to change", |window, _, _| {
        is_usable(window, "config-panel")
    });
    ui.click("config-panel");
    ui.click("config-scope-started");
    ui.wait_until("Install under the note", |window, _, _| {
        is_visible(window, "config-started-unavailable")
            && is_usable(window, "config-started-install")
    });
    let says = ui.label("config-started-install").unwrap_or_default();
    assert!(says.contains("workstation"), "it says where: {says}");
    shoot_sizes(&mut ui, "missing");
    ui.click("config-started-install");
    ui.wait_until("npm's output, on request", |window, _, _| {
        is_usable(window, "config-started-install-output")
    });
    shoot_sizes(&mut ui, "failed");
    ui.click("config-started-install-output");
    ui.wait_until("npm's output over the panel", |window, _, _| {
        is_visible(window, "config-started-install-printed")
    });
    ui.click("config-started-install-printed");
    ui.frame();
    ui.act(|window, _| assert!(is_visible(window, "config-panel-content")));
    shoot_sizes(&mut ui, "details");
    ui.act(|window, cx| window.press("escape", cx));

    remote.lose_claude_code(FakeInstall::Works);
    remote.hold(Answers::RuntimeInstalls);
    ui.click("config-started-install");
    wait_for_install(&mut ui, "config-started-install");
    ui.wait_for_daemon("the install there", |_| {
        remote.waiting(Answers::RuntimeInstalls) == 1
    });
    shoot_sizes(&mut ui, "installing");
    remote.release(Answers::RuntimeInstalls);
    ui.wait_until("the note gone, the panel open", |window, _, _| {
        is_visible(window, "config-started-mode")
            && !is_visible(window, "config-started-unavailable")
            && !is_visible(window, "config-started-install")
    });
    shoot_sizes(&mut ui, "installed");
}
