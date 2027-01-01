//! First-run onboarding on a machine that lacks Claude Code's adapter,
//! which its daemon can install (`session_settings/install.rs`,
//! `fake_daemon/runtimes.rs`).

use gpui_kit::{point, ScrollDelta};
use rho_ui_core::fake_daemon::{Answers, FakeInstall};
use rho_ui_core::Runtime;

use super::onboarding::{next, unset};
use super::runtime_install::DENIED;
use super::setup_agents::{open_in, wait_for_draft, wait_for_row, with_workstation, Row};
use super::*;

const CLAUDE: &str = "onboarding-agent-claude-code";

/// A rho no one has set up, on a machine without the adapter, which
/// `install` says comes of installing.
fn without_adapter(install: FakeInstall) -> FakeDaemon {
    let daemon = FakeDaemon::start(unset());
    daemon.lose_claude_code(install);
    open_in(&daemon, "bypass");
    daemon
}

fn open(name: &'static str, daemon: FakeDaemon) -> Harness {
    let mut ui = Harness::open(name, daemon.target(), Some(daemon), Projects::default());
    next(&mut ui);
    ui
}

fn wait_for_install(ui: &mut Harness) {
    ui.wait_until("the install under way", |window, _, _| {
        is_visible(window, "onboarding-continue") && !is_usable(window, "onboarding-continue")
    });
}

/// Claude Code, not installed, is the user's to pick. It installs once,
/// while a provider can be picked instead, and is an agent like any other
/// once there: still picked, it waits for Continue, which opens a session
/// on it.
#[test]
fn claude_code_installs_from_the_setup() {
    let daemon = without_adapter(FakeInstall::Works);
    daemon.hold(Answers::RuntimeInstalls);
    let mut ui = open("setup-install", daemon);
    wait_for_row(&mut ui, CLAUDE, Row::Unpicked);
    ui.act(|window, _| {
        assert!(!is_visible(window, "onboarding-agent-antigravity"));
        assert!(!is_usable(window, "onboarding-continue"));
    });
    shots(&mut ui, "missing");
    ui.click(CLAUDE);
    wait_for_row(&mut ui, CLAUDE, Row::Picked);
    shots(&mut ui, "picked");
    next(&mut ui);
    ui.wait_for_daemon("the install", |fake| {
        fake.waiting(Answers::RuntimeInstalls) == 1
    });
    wait_for_install(&mut ui);
    shots(&mut ui, "installing");
    ui.click("onboarding-provider-0");
    ui.wait_until("a provider to go on with", |window, _, _| {
        is_usable(window, "onboarding-continue")
    });
    ui.click(CLAUDE);
    wait_for_install(&mut ui);
    assert_eq!(ui.fake().waiting(Answers::RuntimeInstalls), 1);

    ui.fake().release(Answers::RuntimeInstalls);
    ui.wait_until("Claude Code to go on with", |window, _, _| {
        is_usable(window, "onboarding-continue")
    });
    wait_for_row(&mut ui, CLAUDE, Row::Picked);
    shots(&mut ui, "installed");
    next(&mut ui);
    wait_for_draft(&mut ui, &MachineId::local(), Runtime::ClaudeCode);
}

/// A failed install says why, with npm's output on request, and leaves the
/// step usable in the smallest window at the largest scale: it tries again
/// there. An adapter that installs where Node.js is missing says so and
/// can't be picked.
#[test]
fn a_failed_install_can_be_tried_again_from_the_setup() {
    let daemon = without_adapter(FakeInstall::Fails(DENIED.to_owned()));
    let mut ui = open("setup-install-failed", daemon);
    wait_for_row(&mut ui, CLAUDE, Row::Unpicked);
    ui.click(CLAUDE);
    next(&mut ui);
    ui.wait_until("why it failed", |window, _, _| {
        is_visible(window, "onboarding-problem") && is_usable(window, "onboarding-continue")
    });
    shots(&mut ui, "failed");
    scale_window(&mut ui, 100, (720., 480.));
    shots(&mut ui, "failed-narrow");
    ui.click("onboarding-install-output");
    ui.wait_until("npm's output", |window, _, _| {
        is_visible(window, "onboarding-install-printed")
    });
    shots(&mut ui, "failed-output");
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("the output closed", |window, _, _| {
        window.try_find("onboarding-install-printed").is_none()
    });

    scale_window(&mut ui, 175, (720., 480.));
    ui.wait_until("the row to pick", |window, _, _| is_visible(window, CLAUDE));
    ui.shot("failed-scaled");
    let down = ScrollDelta::Pixels(point(px(0.), px(-5000.)));
    ui.act(|window, cx| window.scroll(CLAUDE, down, cx));
    ui.wait_until("the button", |window, _, _| {
        is_usable(window, "onboarding-continue")
    });
    ui.shot("failed-scaled-end");
    ui.fake().lose_claude_code(FakeInstall::WithoutNode);
    next(&mut ui);
    scale_window(&mut ui, 100, (1200., 800.));
    ui.wait_until("Claude Code ruled out", |window, _, _| {
        is_visible(window, CLAUDE)
            && !is_usable(window, "onboarding-agent-claude-code-radio")
            && !is_usable(window, "onboarding-continue")
    });
    shots(&mut ui, "without-node");
}

/// A remote machine's install runs there, and one a model picker started
/// shows in its setup, as does why it failed; the setup tries it again.
#[test]
fn a_remote_machine_installs_its_own() {
    let local = FakeDaemon::start(Script::default());
    keep(&local, &["old"]);
    let remote = without_adapter(FakeInstall::Fails(DENIED.to_owned()));
    keep(&remote, &["s1"]);
    remote.hold(Answers::RuntimeInstalls);
    let machines = with_workstation(&remote);
    let mut ui = Harness::open_with(
        "setup-install-remote",
        local.target(),
        Some(local),
        machines,
    );
    ui.click("session-workstation-s1");
    ui.click("config-panel");
    ui.wait_until("Install in the picker", |window, _, _| {
        is_usable(window, "runtime-install-claude-code")
    });
    ui.click("runtime-install-claude-code");
    ui.wait_for_daemon("the install there", |_| {
        remote.waiting(Answers::RuntimeInstalls) == 1
    });
    ui.act(|window, cx| window.press("escape", cx));

    ui.choose_new("Session");
    wait_for_row(&mut ui, CLAUDE, Row::Unpicked);
    ui.click(CLAUDE);
    wait_for_install(&mut ui);
    shots(&mut ui, "installing");
    scale_window(&mut ui, 100, (720., 480.));
    remote.release(Answers::RuntimeInstalls);
    ui.wait_until("why it failed there", |window, _, _| {
        is_visible(window, "onboarding-problem") && is_usable(window, "onboarding-continue")
    });
    shots(&mut ui, "failed-narrow");
    remote.lose_claude_code(FakeInstall::Works);
    next(&mut ui);
    ui.wait_until("Claude Code to go on with", |window, _, _| {
        !is_visible(window, "onboarding-problem") && is_usable(window, "onboarding-continue")
    });
    wait_for_row(&mut ui, CLAUDE, Row::Picked);
    next(&mut ui);
    let workstation = MachineId::remote("workstation");
    wait_for_draft(&mut ui, &workstation, Runtime::ClaudeCode);
}
