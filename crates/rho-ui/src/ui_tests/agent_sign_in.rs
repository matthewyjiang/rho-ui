//! Signing Claude Code or Antigravity in (`agent_sign_in.rs`,
//! `fake_daemon/runtime_logins.rs`): in first-run setup, from the model
//! picker, and from a turn that failed as its agent is signed out. The
//! fakes of the other suites sign no agent in, as an older rho.

use rho_ui_core::fake_daemon::runtime_logins::{AGENT_CODE, AGENT_LOGIN_COMMAND, AGENT_LOGIN_URL};
use rho_ui_core::fake_daemon::{Answers, Antigravity, ClaudeCode, DevinOptions};
use rho_ui_core::{Runtime, RuntimeSignInState};

use super::configured::wait_gone;
use super::onboarding::{next, unset};
use super::runtimes::draft_on_claude;
use super::setup_agents::{open_in, wait_for_draft, wait_for_row, with_workstation, Row};
use super::*;

const CLAUDE: &str = "onboarding-agent-claude-code";
const ANTIGRAVITY: &str = "onboarding-agent-antigravity";
pub(super) const PICKER: &str = "runtime-sign-in-claude-code";

/// A rho no one has set up, with both agents, which are as `claude_code`
/// and `antigravity` say.
fn unset_with(claude_code: RuntimeSignInState, antigravity: RuntimeSignInState) -> FakeDaemon {
    let daemon = FakeDaemon::start(Script {
        claude_code: ClaudeCode::Installed,
        antigravity: Antigravity::Installed,
        devin: DevinOptions::Missing,
        ..unset()
    });
    daemon.sign_in_agents(claude_code, antigravity);
    open_in(&daemon, "bypass");
    daemon
}

fn open(name: &'static str, daemon: FakeDaemon) -> Harness {
    Harness::open(name, daemon.target(), Some(daemon), Projects::default())
}

/// Waits for the sign-in's page to open.
pub(super) fn wait_for_page(ui: &mut Harness) {
    ui.wait_until("the sign-in's page", |window, _, _| {
        is_usable(window, "agent-sign-in-open")
            && is_visible(window, "agent-sign-in-command")
            && !is_usable(window, "agent-sign-in-send")
    });
    // The dialog fades in.
    ui.cx.advance_clock(Duration::from_secs(1));
}

/// Pastes `code` and presses Enter in its box.
pub(super) fn paste_code(ui: &mut Harness, code: &str) {
    ui.click("agent-sign-in-code");
    ui.act(|window, cx| window.input(code, cx));
    ui.act(|window, cx| window.press("enter", cx));
}

fn wait_for_login_to_stop(ui: &mut Harness, daemon: Option<&FakeDaemon>) {
    let started = |daemon: &FakeDaemon| daemon.agent_login_under_way();
    match daemon {
        Some(daemon) => ui.wait_until("the sign-in stopped", |_, _, _| !started(daemon)),
        None => ui.wait_for_daemon("the sign-in stopped", |fake| !started(fake)),
    }
}

/// Shoots the window in each theme, narrow and short too.
fn shoot_sizes(ui: &mut Harness, step: &str) {
    shots(ui, step);
    scale_window(ui, 100, (480., 640.));
    shots(ui, &format!("{step}-narrow"));
    scale_window(ui, 100, (720., 480.));
    shots(ui, &format!("{step}-small"));
    scale_window(ui, 100, (1200., 800.));
}

/// Claude Code's row is there before its daemon says that it is signed out,
/// then offers to sign it in. The agent asks for an incomplete code again,
/// and a refused one ends the sign-in, to try again; Back stops it. Signed
/// in, the setup goes on to a session by itself. No code stays in its box,
/// and Antigravity is never asked.
#[test]
fn claude_code_signs_in_from_the_setup() {
    let daemon = unset_with(RuntimeSignInState::SignedOut, RuntimeSignInState::SignedOut);
    daemon.hold(Answers::AgentSignIns);
    let mut ui = open("agent-sign-in-setup", daemon);
    next(&mut ui);
    wait_for_row(&mut ui, CLAUDE, Row::Picked);
    ui.act(|window, _| assert!(!is_visible(window, "onboarding-anyway")));
    ui.fake().release(Answers::AgentSignIns);
    ui.wait_until("Continue anyway", |window, _, _| {
        is_usable(window, "onboarding-anyway")
    });
    shoot_sizes(&mut ui, "signed-out");

    ui.fake().hold(Answers::AgentLogins);
    next(&mut ui);
    ui.wait_until("the step", |window, _, _| {
        is_visible(window, "agent-sign-in-open") && !is_usable(window, "agent-sign-in-open")
    });
    ui.shot("starting");
    // Left and come back to while it starts, it starts another.
    ui.click("onboarding-back");
    wait_for_row(&mut ui, CLAUDE, Row::Picked);
    next(&mut ui);
    ui.fake().release(Answers::AgentLogins);
    wait_for_page(&mut ui);
    shoot_sizes(&mut ui, "sign-in");
    for (copy, text) in [
        ("agent-sign-in-copy-link", AGENT_LOGIN_URL),
        ("agent-sign-in-copy-command", AGENT_LOGIN_COMMAND),
    ] {
        ui.click(copy);
        let copied = (ui.cx).update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(copied.as_deref(), Some(text), "{copy}");
    }

    ui.fake().hold(Answers::AgentLoginCodes);
    paste_code(&mut ui, "incomplete");
    ui.wait_for_daemon("the code", |fake| {
        fake.waiting(Answers::AgentLoginCodes) == 1
    });
    ui.shot("checking");
    ui.fake().release(Answers::AgentLoginCodes);
    ui.wait_until("it asked for again", |window, _, _| {
        is_visible(window, "agent-sign-in-again") && !is_usable(window, "agent-sign-in-send")
    });
    shots(&mut ui, "incomplete");
    paste_code(&mut ui, "refused#code");
    ui.wait_until("why it failed", |window, _, _| {
        is_usable(window, "agent-sign-in-retry")
            && is_usable(window, "agent-sign-in-check")
            && !is_visible(window, "agent-sign-in-command")
    });
    shots(&mut ui, "refused");
    ui.click("agent-sign-in-retry");
    wait_for_page(&mut ui);

    ui.click("onboarding-back");
    wait_for_row(&mut ui, CLAUDE, Row::Picked);
    wait_for_login_to_stop(&mut ui, None);
    next(&mut ui);
    wait_for_page(&mut ui);
    paste_code(&mut ui, &format!(" {AGENT_CODE} "));
    wait_for_draft(&mut ui, &MachineId::local(), Runtime::ClaudeCode);
    assert_eq!(ui.fake().agent_sign_in_asks(Runtime::Antigravity), 0);
}

/// Continue anyway goes on though a sign-in may have expired. One stopped
/// can have emptied it, so its agent is asked about again.
#[test]
fn a_sign_in_that_may_have_expired_goes_on() {
    let daemon = unset_with(RuntimeSignInState::Expired, RuntimeSignInState::SignedIn);
    let mut ui = open("agent-sign-in-expired", daemon);
    next(&mut ui);
    ui.wait_until("Continue anyway", |window, _, _| {
        is_usable(window, "onboarding-anyway")
    });
    shots(&mut ui, "expired");
    next(&mut ui);
    wait_for_page(&mut ui);
    let asked = ui.fake().agent_sign_in_asks(Runtime::ClaudeCode);
    ui.click("onboarding-back");
    ui.wait_for_daemon("asked again", |fake| {
        fake.agent_sign_in_asks(Runtime::ClaudeCode) > asked
    });
    ui.click("onboarding-anyway");
    wait_for_draft(&mut ui, &MachineId::local(), Runtime::ClaudeCode);
}

/// On a remote machine, a sign-in done by hand in its terminal goes on once
/// Check again finds it, which until then says how it is.
#[test]
fn check_again_finds_a_sign_in_done_by_hand() {
    let local = FakeDaemon::start(Script::default());
    keep(&local, &["old"]);
    let remote = unset_with(RuntimeSignInState::SignedOut, RuntimeSignInState::SignedIn);
    keep(&remote, &["s1"]);
    let machines = with_workstation(&remote);
    let mut ui = Harness::open_with(
        "agent-sign-in-remote",
        local.target(),
        Some(local),
        machines,
    );
    ui.click("session-workstation-s1");
    ui.choose_new("Session");
    ui.wait_until("Continue anyway", |window, _, _| {
        is_usable(window, "onboarding-anyway")
    });
    next(&mut ui);
    wait_for_page(&mut ui);
    ui.click("agent-sign-in-check");
    ui.wait_until("how it is", |window, _, _| {
        is_visible(window, "agent-sign-in-checked")
    });
    shots(&mut ui, "checked");
    remote.set_agent_sign_in(Runtime::ClaudeCode, RuntimeSignInState::SignedIn);
    ui.click("agent-sign-in-check");
    let workstation = MachineId::remote("workstation");
    wait_for_draft(&mut ui, &workstation, Runtime::ClaudeCode);
    wait_for_login_to_stop(&mut ui, Some(&remote));
}

/// Antigravity is asked whether it is signed in once the user continues
/// with it, not as it is listed or picked, and says so in its row.
#[test]
fn antigravity_is_asked_once_the_user_continues() {
    let daemon = unset_with(RuntimeSignInState::Unknown, RuntimeSignInState::SignedOut);
    let mut ui = open("agent-sign-in-antigravity", daemon);
    next(&mut ui);
    wait_for_row(&mut ui, CLAUDE, Row::Picked);
    ui.wait_for_daemon("Claude Code asked", |fake| {
        fake.agent_sign_in_asks(Runtime::ClaudeCode) > 0
    });
    ui.click(ANTIGRAVITY);
    wait_for_row(&mut ui, ANTIGRAVITY, Row::Picked);
    assert_eq!(ui.fake().agent_sign_in_asks(Runtime::Antigravity), 0);
    ui.fake().hold(Answers::AgentSignIns);
    next(&mut ui);
    ui.wait_for_daemon("Antigravity asked", |fake| {
        fake.agent_sign_in_asks(Runtime::Antigravity) == 1
    });
    ui.wait_until("the check under way", |window, _, _| {
        !is_usable(window, "onboarding-continue")
    });
    ui.shot("asking");
    ui.fake().release(Answers::AgentSignIns);
    ui.wait_until("Continue anyway", |window, _, _| {
        is_usable(window, "onboarding-anyway")
    });
    shots(&mut ui, "signed-out");
}

/// A check that ends once the user has gone to a session elsewhere leaves
/// them there: the agent is only what the machine's next session starts on.
#[test]
fn a_check_that_ends_off_screen_opens_nothing() {
    let local = FakeDaemon::start(Script::default());
    keep(&local, &["old"]);
    let remote = unset_with(RuntimeSignInState::Unknown, RuntimeSignInState::SignedIn);
    keep(&remote, &["s1"]);
    let machines = with_workstation(&remote);
    let mut ui = Harness::open_with(
        "agent-sign-in-off-screen",
        local.target(),
        Some(local),
        machines,
    );
    ui.click("session-workstation-s1");
    ui.choose_new("Session");
    wait_for_row(&mut ui, CLAUDE, Row::Picked);
    ui.click(ANTIGRAVITY);
    remote.hold(Answers::AgentSignIns);
    next(&mut ui);
    ui.wait_until("Antigravity asked", |_, _, _| {
        remote.agent_sign_in_asks(Runtime::Antigravity) == 1
    });
    ui.click("session-local-old");
    ui.wait_until("the session", |_, _, app| app.active_session().is_some());
    let shown = ui.session().id().clone();
    remote.release(Answers::AgentSignIns);
    let workstation = MachineId::remote("workstation");
    ui.wait_until("the setup over", |_, cx, app| {
        !super::onboarding::onboarding(cx, app, &workstation)
    });
    ui.settle();
    assert_eq!(ui.session().id(), &shown);
}

/// Opens the panel of the draft or session shown, searched for Claude Code.
fn search_claude(ui: &mut Harness) {
    ui.click("config-panel");
    ui.wait_until("the panel", |window, _, _| {
        is_visible(window, "config-panel-content")
    });
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.input("claude code", cx);
    });
    ui.wait_until("Claude Code alone", |window, _, _| {
        is_visible(window, "model-runtime-claude-code") && !is_visible(window, "model-runtime-rho")
    });
}

/// The picker asks about Claude Code alone as it opens, and offers its
/// sign-in over models that stay to be picked. Closing the dialog stops the
/// sign-in; once signed in, the picker offers it no more.
#[test]
fn the_picker_signs_claude_code_in() {
    let daemon = FakeDaemon::start(Script::default());
    daemon.sign_in_agents(RuntimeSignInState::SignedOut, RuntimeSignInState::SignedOut);
    keep(&daemon, &["old"]);
    let mut ui = open("agent-sign-in-picker", daemon);
    ui.open_draft();
    assert_eq!(ui.fake().agent_sign_in_asks(Runtime::ClaudeCode), 0);
    search_claude(&mut ui);
    ui.wait_until("the offer", |window, _, _| {
        is_usable(window, PICKER) && is_usable(window, "model-claude-code/opus")
    });
    assert_eq!(ui.fake().agent_sign_in_asks(Runtime::Antigravity), 0);
    ui.cx.advance_clock(Duration::from_millis(200));
    shoot_sizes(&mut ui, "offer");
    ui.click(PICKER);
    wait_for_page(&mut ui);
    shoot_sizes(&mut ui, "dialog");
    // Escape in the box goes to the dialog.
    ui.act(|window, cx| window.press("escape", cx));
    wait_gone(&mut ui, "agent-sign-in");
    wait_for_login_to_stop(&mut ui, None);

    search_claude(&mut ui);
    ui.click(PICKER);
    wait_for_page(&mut ui);
    paste_code(&mut ui, AGENT_CODE);
    wait_gone(&mut ui, "agent-sign-in");
    search_claude(&mut ui);
    ui.wait_until("the models alone", |window, _, _| {
        is_usable(window, "model-claude-code/opus") && !is_visible(window, PICKER)
    });
}

/// The dialog goes with its connection, whether its sign-in runs or has
/// failed, and leaves the way back to Rho in reach. The rest of a code
/// half typed there goes on in no message. It works again after.
#[test]
fn the_dialog_closes_as_rho_stops() {
    let daemon = FakeDaemon::start(Script::default());
    daemon.sign_in_agents(RuntimeSignInState::SignedOut, RuntimeSignInState::SignedOut);
    keep(&daemon, &["old"]);
    let mut ui = open("agent-sign-in-stopped", daemon);
    // GPUI tells of a focus that moves only in the active window.
    ui.act(|window, _| window.activate_window());
    ui.open_draft();
    let app = ui.app.clone();
    let has_message = |ui: &mut Harness| {
        ui.cx.update(|cx| {
            let draft = app.read(cx).draft().expect("a draft");
            draft.read(cx).has_message(cx)
        })
    };
    for fails_first in [false, true] {
        search_claude(&mut ui);
        ui.wait_until("the offer", |window, _, _| is_usable(window, PICKER));
        ui.click(PICKER);
        wait_for_page(&mut ui);
        if fails_first {
            paste_code(&mut ui, "refused#code");
            ui.wait_until("why it failed", |window, _, _| {
                is_usable(window, "agent-sign-in-retry")
            });
        } else {
            ui.click("agent-sign-in-code");
            ui.act(|window, cx| window.input("half", cx));
        }
        ui.fake().stop();
        wait_gone(&mut ui, "agent-sign-in");
        if !fails_first {
            ui.act(|window, cx| {
                let draft = app.read(cx).draft().expect("a draft");
                window.focus(&draft.read(cx).composer_focus_handle(cx), cx);
            });
            ui.act(|window, cx| window.press("k->k", cx));
            assert!(!has_message(&mut ui), "the rest of the code");
            ui.act(|window, cx| window.press("secondary-l", cx));
            ui.act(|window, cx| window.press("k->k", cx));
            assert!(has_message(&mut ui), "the message box, asked for");
        }
        ui.wait_until("Start", |window, _, _| {
            is_usable(window, "start-daemon-local")
        });
        ui.click("start-daemon-local");
        ui.wait_until("Rho back", |_, cx, app| {
            matches!(
                app.machine_status(&MachineId::local(), cx),
                Some(MachineStatus::Ready { .. })
            )
        });
    }
}

/// While another client signs the agent in, none starts here. Retry asks how
/// the agent is first: one still signed out gets a sign-in, and one signed
/// in there meanwhile needs none.
#[test]
fn a_sign_in_elsewhere_is_waited_for() {
    let daemon = unset_with(RuntimeSignInState::SignedOut, RuntimeSignInState::SignedOut);
    let mut ui = open("agent-sign-in-elsewhere", daemon);
    next(&mut ui);
    ui.wait_until("Continue anyway", |window, _, _| {
        is_usable(window, "onboarding-anyway")
    });
    let busy = |ui: &mut Harness| {
        ui.fake().agent_login_elsewhere(Runtime::ClaudeCode);
        next(ui);
        ui.wait_until("the other sign-in", |window, _, _| {
            is_usable(window, "agent-sign-in-retry")
        });
    };
    busy(&mut ui);
    shots(&mut ui, "busy");
    ui.fake()
        .end_agent_login_elsewhere(Runtime::ClaudeCode, RuntimeSignInState::SignedOut);
    ui.click("agent-sign-in-retry");
    wait_for_page(&mut ui);
    ui.click("onboarding-back");
    wait_for_row(&mut ui, CLAUDE, Row::Picked);
    wait_for_login_to_stop(&mut ui, None);

    busy(&mut ui);
    ui.fake()
        .end_agent_login_elsewhere(Runtime::ClaudeCode, RuntimeSignInState::SignedIn);
    ui.click("agent-sign-in-retry");
    wait_for_draft(&mut ui, &MachineId::local(), Runtime::ClaudeCode);
}

/// A turn that failed as its agent is signed out offers the sign-in beside
/// Retry, which then works in the same session.
#[test]
fn a_turn_signed_out_signs_in_and_goes_again() {
    let daemon = FakeDaemon::start(Script::default());
    daemon.sign_in_agents(RuntimeSignInState::SignedOut, RuntimeSignInState::SignedOut);
    let mut ui = open("agent-sign-in-turn", daemon);
    ui.act(|window, _| window.activate_window());
    draft_on_claude(&mut ui, "default");
    ui.send("hello");
    ui.wait_until("the way on", |window, _, _| {
        is_usable(window, "turn-sign-in") && is_usable(window, "turn-retry")
    });
    let failed = ui.session().id().clone();
    shoot_sizes(&mut ui, "failed");
    scale_window(&mut ui, 150, (480., 640.));
    shots(&mut ui, "failed-large");
    scale_window(&mut ui, 100, (1200., 800.));
    ui.act(|window, _| {
        assert_eq!(
            label_of(window, "turn-error").as_deref(),
            Some("Claude Code isn't signed in.")
        );
    });
    ui.click("turn-output");
    ui.wait_until("the command", |window, _, _| {
        label_of(window, "turn-printed").as_deref()
            == Some(rho_ui_core::fake_daemon::runtime_logins::AGENT_SIGNED_OUT)
    });
    ui.act(|window, _| {
        assert_eq!(
            window.find("turn-printed").role(),
            Some(gpui_kit::Role::Label)
        );
    });
    shots(&mut ui, "details");
    ui.act(|window, cx| window.press("escape", cx));
    // Its agent can say it is signed in while its service refuses it: only
    // a sign-in takes the offer away.
    ui.fake()
        .set_agent_sign_in(Runtime::ClaudeCode, RuntimeSignInState::SignedIn);
    search_claude(&mut ui);
    ui.wait_until("the picker's check", |window, _, _| {
        !is_visible(window, PICKER)
    });
    ui.act(|window, cx| window.press("escape", cx));
    wait_gone(&mut ui, "config-panel-content");
    ui.click("turn-sign-in");
    wait_for_page(&mut ui);
    paste_code(&mut ui, AGENT_CODE);
    wait_gone(&mut ui, "agent-sign-in");
    ui.wait_until("Retry alone", |window, _, _| {
        !is_visible(window, "turn-sign-in")
            && label_of(window, "turn-error")
                .is_some_and(|label| label.ends_with("It is signed in now."))
            && is_usable(window, "turn-retry")
    });
    shots(&mut ui, "signed-in");
    // Its code went with Sign in, so the message box takes what is typed.
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let view = app.read(cx).active_session().expect("a session");
        window.focus(&view.read(cx).composer_focus_handle(cx), cx);
    });
    ui.act(|window, cx| window.press("k->k", cx));
    assert_eq!(ui.composer_text(), "k");
    ui.click("turn-retry");
    // The scripted turn runs as far as its approval.
    ui.wait_for_session("the turn under way", |session| {
        session.state() == &RunState::NeedsAction
    });
    assert_eq!(ui.session().id(), &failed);
}

/// Browsing runtimes must not renew an Antigravity login or present an
/// unknown account as signed out, even on its own page.
#[test]
fn runtimes_waits_for_a_choice_before_asking_antigravity() {
    let daemon = FakeDaemon::start(Script {
        antigravity: Antigravity::Installed,
        ..Script::default()
    });
    daemon.sign_in_agents(RuntimeSignInState::SignedOut, RuntimeSignInState::SignedIn);
    let mut ui = open("runtime-settings", daemon);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Models");
    ui.click("open-runtimes");
    ui.wait_for_label("runtime-status-claude-code", "Signed out");
    ui.wait_for_label("runtime-status-antigravity", "Installed");
    ui.wait_for_label("runtime-open-antigravity", "Configure…");
    ui.click("runtime-open-antigravity");
    ui.wait_for_label("runtime-login-antigravity", "Sign in…");
    assert_eq!(ui.fake().agent_sign_in_asks(Runtime::Antigravity), 0);
    ui.click("settings-back");
    ui.click("runtime-choose-models");
    ui.wait_until("Rho's default model", |window, _, _| {
        is_visible(window, "setting-model")
    });
}

/// A confirmation must not sign out a different account, even if a terminal
/// replaced the sign-in while the dialog was open.
#[test]
fn runtime_sign_out_requires_the_account_shown_at_confirmation() {
    let daemon = FakeDaemon::start(Script::default());
    daemon.sign_in_agents(RuntimeSignInState::SignedIn, RuntimeSignInState::Unknown);
    daemon.claude_account("ada@example.test");
    let mut ui = open("runtime-account", daemon);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Runtimes");
    ui.wait_for_label("runtime-status-claude-code", "Signed in");
    ui.click("runtime-open-claude-code");
    let sign_out = "runtime-logout-claude-code";
    ui.wait_for_label(sign_out, "Sign out…");
    ui.click(sign_out);
    ui.settle();
    ui.click("confirm-cancel");
    ui.settle();
    ui.click(sign_out);
    ui.settle();
    ui.fake().claude_account("grace@example.test");
    ui.click("confirm-ok");
    let refresh = "runtime-account-refresh-claude-code";
    ui.wait_for_label(refresh, "Refresh");
    ui.click(refresh);
    ui.wait_for_label(sign_out, "Sign out…");
    ui.click(sign_out);
    ui.settle();
    // The same change can reach the app before the dialog closes.
    ui.fake().claude_account("ada@example.test");
    let app = ui.app.clone();
    ui.act(|_, cx| {
        let auths = app.read(cx).auths().clone();
        auths.update(cx, |auths, cx| {
            auths.check_afresh(&MachineId::local(), Runtime::ClaudeCode, cx);
        });
    });
    ui.wait_until("the account changed under the dialog", |_, cx, app| {
        matches!(app.auths().read(cx).agent_status(&MachineId::local(), Runtime::ClaudeCode),
            Some(crate::auths::agents::Status::Account {label, ..}) if label == "ada@example.test")
    });
    ui.click("confirm-ok");
    ui.wait_for_label(refresh, "Refresh");
    ui.click(refresh);
    ui.wait_for_label(sign_out, "Sign out…");
    ui.click(sign_out);
    ui.settle();
    ui.click("confirm-ok");
    ui.wait_for_label("runtime-login-claude-code", "Sign in…");
    ui.click("settings-back");
    ui.wait_for_label("runtime-status-claude-code", "Signed out");
}
