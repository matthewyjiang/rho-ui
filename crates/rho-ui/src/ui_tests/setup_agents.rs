//! First-run onboarding on a machine that already has an agent, such as
//! Claude Code: continuing with it, what its new sessions start on from
//! then on, and the way back to the setup when that isn't enough.

use std::path::Path;

use rho_ui_core::fake_daemon::{Answers, Antigravity, ClaudeCode, DevinOptions, FakeInstall};
use rho_ui_core::Runtime;

use super::experimental::offer;
use super::onboarding::{enter_key, next, onboarding, sign_in_with_key, unset, wait_for_models};
use super::*;

/// A rho no one has set up, on a machine with every agent.
pub(super) fn with_agents() -> Script {
    Script {
        claude_code: ClaudeCode::Installed,
        antigravity: Antigravity::Installed,
        devin: DevinOptions::Unseen,
        ..unset()
    }
}

/// Has rho open new sessions in `mode`: Bypass is its own default, where
/// the fake's is Auto.
pub(super) fn open_in(daemon: &FakeDaemon, mode: &str) {
    daemon.edit_agent_setting(
        "behavior.permission_mode",
        SettingValue::Text(mode.to_owned()),
    );
}

/// Whether a row of the provider step is the one picked.
#[derive(Clone, Copy)]
pub(super) enum Row {
    Picked,
    Unpicked,
}

/// Waits for row `id` of the provider step, as `row` says.
pub(super) fn wait_for_row(ui: &mut Harness, id: &str, row: Row) {
    let radio = format!("{id}-radio");
    let picked = matches!(row, Row::Picked);
    ui.wait_until("the row", |window, _, _| {
        window
            .try_find(radio.clone())
            .is_some_and(|radio| radio.checked() == Some(picked))
    });
}

/// Waits for the draft on screen to follow a session on `runtime`, on
/// `machine`.
pub(super) fn wait_for_draft(ui: &mut Harness, machine: &MachineId, runtime: Runtime) {
    ui.wait_until("the draft's session", |window, cx, app| {
        !is_visible(window, "onboarding")
            && app.draft().is_some_and(|draft| {
                let draft = draft.read(cx);
                draft.cwd().machine == *machine
                    && draft.session().is_some_and(|session| {
                        !session.is_replaying() && session.engine().runtime() == Some(runtime)
                    })
            })
    });
}

/// This machine and `workstation`, whose daemon is `remote`.
pub(super) fn with_workstation(remote: &FakeDaemon) -> Machines {
    let DaemonTarget::Socket(socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("workstation")];
    Machines {
        settings,
        remote_sockets: vec![("workstation".to_owned(), socket)],
        ..Machines::default()
    }
}

/// Claude Code, found, is picked already: Continue lands in a new session
/// on it, with no provider. The next launch asks nothing, and its New
/// session starts there too, though rho's settings, which say that it has
/// no model, are still being read. Once a provider is signed in, one of
/// its models opens a session on rho's own loop, though rho has no model
/// of its own.
#[test]
fn this_machine_continues_with_claude_code() {
    let local = MachineId::local();
    let daemon = FakeDaemon::start(with_agents());
    open_in(&daemon, "bypass");
    let mut ui = Harness::open(
        "setup-agents",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    next(&mut ui);
    wait_for_row(&mut ui, "onboarding-agent-claude-code", Row::Picked);
    shots(&mut ui, "found");
    scale_window(&mut ui, 100, (480., 640.));
    shots(&mut ui, "narrow");
    scale_window(&mut ui, 100, (1200., 800.));
    // A provider is one click away, and so is the way back.
    ui.act(|window, cx| window.click("onboarding-provider-0", cx));
    wait_for_row(&mut ui, "onboarding-agent-claude-code", Row::Unpicked);
    shots(&mut ui, "provider");
    ui.act(|window, cx| window.click("onboarding-agent-claude-code", cx));
    next(&mut ui);
    wait_for_draft(&mut ui, &local, Runtime::ClaudeCode);
    shots(&mut ui, "session");

    let mut ui = ui.reopen("setup-agents-again");
    ui.choose_new("Session");
    wait_for_draft(&mut ui, &local, Runtime::ClaudeCode);
    close_project_window(&mut ui);

    ui.fake().sign_in_login();
    ui.fake().add_models("fake", &[("large", "Large")]);
    ui.click("config-panel");
    ui.wait_until("the model picker", |window, _, _| {
        is_visible(window, "model-runtime-claude-code")
    });
    ui.act(|window, cx| window.input("large", cx));
    ui.wait_until("the provider's model", |window, _, _| {
        is_visible(window, "model-fake/large")
    });
    ui.click("model-fake/large");
    wait_for_draft(&mut ui, &local, Runtime::Rho);
    let app = ui.app.clone();
    let (model, error) = ui.cx.update(|cx| {
        let draft = app.read(cx).draft().expect("the draft").read(cx);
        let options = draft.session().and_then(Session::options).cloned();
        (
            options.map(|options| options.model().current().clone()),
            draft.error().map(str::to_owned),
        )
    });
    assert_eq!(model, Some(ModelRef::new("fake", "large")));
    assert_eq!(error, None);
}

/// Where new sessions open in Auto, no agent can run them: each says so and
/// none is picked, nor can be. In Plan, Antigravity can be.
#[test]
fn an_agent_the_mode_rules_out_cannot_be_picked() {
    let daemon = FakeDaemon::start(with_agents());
    let mut ui = Harness::open(
        "setup-agents-mode",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    next(&mut ui);
    wait_for_row(&mut ui, "onboarding-agent-antigravity", Row::Unpicked);
    shots(&mut ui, "auto");
    ui.act(|window, cx| window.click("onboarding-agent-antigravity", cx));
    ui.act(|window, _| assert!(!is_usable(window, "onboarding-continue")));

    open_in(ui.fake(), "plan");
    ui.wait_until("Antigravity on offer", |window, _, _| {
        is_usable(window, "onboarding-agent-antigravity-radio")
    });
    shots(&mut ui, "plan");
    ui.act(|window, cx| window.click("onboarding-agent-antigravity", cx));
    next(&mut ui);
    wait_for_draft(&mut ui, &MachineId::local(), Runtime::Antigravity);
}

/// While a model list that failed is read again, the mode new sessions open
/// in still rules agents out, one there and one to install alike. A change of
/// it meanwhile outlasts the read.
#[test]
fn the_mode_rules_agents_out_while_models_are_read_again() {
    let daemon = FakeDaemon::start(with_agents());
    daemon.lose_claude_code(FakeInstall::Works);
    daemon.fail_model_lists(usize::MAX);
    let mut ui = Harness::open(
        "setup-agents-reading",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    next(&mut ui);
    sign_in_with_key(&mut ui, "sk-fake");
    ui.wait_until("the list failed", |window, _, _| {
        is_usable(window, "onboarding-retry")
    });
    ui.fake().hold(Answers::ModelLists);
    ui.click("onboarding-retry");
    ui.wait_for_daemon("the models asked for again", |fake| {
        fake.waiting(Answers::ModelLists) == 1
    });
    ui.wait_until("them being read", |window, _, _| {
        !is_visible(window, "onboarding-problem")
    });
    // The key, then the providers.
    ui.click("onboarding-back");
    ui.wait_until("the key", |window, _, _| {
        is_visible(window, "provider-form-key")
    });
    ui.click("onboarding-back");
    for agent in ["claude-code", "antigravity"] {
        let row = format!("onboarding-agent-{agent}");
        wait_for_row(&mut ui, &row, Row::Unpicked);
        ui.act(|window, cx| window.click(SharedString::from(row.clone()), cx));
        ui.act(|window, _| {
            assert!(!is_usable(
                window,
                SharedString::from(format!("{row}-radio"))
            ));
        });
        // The provider signed in to stays the one picked.
        wait_for_row(&mut ui, "onboarding-provider-0", Row::Picked);
    }

    open_in(ui.fake(), "plan");
    let antigravity = "onboarding-agent-antigravity-radio";
    ui.wait_until("Antigravity on offer", move |window, _, _| {
        is_usable(window, antigravity)
    });
    ui.fake().fail_model_lists(0);
    ui.fake().release(Answers::ModelLists);
    next(&mut ui);
    wait_for_models(&mut ui);
    ui.click("onboarding-back");
    wait_for_row(&mut ui, "onboarding-agent-antigravity", Row::Unpicked);
    ui.act(|window, _| assert!(is_usable(window, antigravity)));
}

/// A remote machine offers its own agents, not this one's, and the draft
/// that waits there opens on the one chosen, even when rho has yet to
/// refuse it a session on its own loop. This
/// machine, whose rho has a model, keeps starting sessions on rho.
#[test]
fn a_remote_machine_offers_its_own_agents() {
    let local = FakeDaemon::start(Script::default());
    keep(&local, &["s1", "old"]);
    let remote = FakeDaemon::start(Script {
        antigravity: Antigravity::Installed,
        ..unset()
    });
    keep(&remote, &["s1"]);
    open_in(&remote, "bypass");
    remote.hold(Answers::NewSessions);
    let machines = with_workstation(&remote);
    let mut ui = Harness::open_with("setup-agents-remote", local.target(), Some(local), machines);
    ui.click("session-workstation-s1");
    ui.choose_new("Session");
    wait_for_row(&mut ui, "onboarding-agent-antigravity", Row::Picked);
    ui.act(|window, _| assert!(!is_visible(window, "onboarding-agent-claude-code")));
    shots(&mut ui, "found");
    ui.wait_until("the draft's session asked for", |_, _, _| {
        remote.waiting(Answers::NewSessions) == 1
    });
    next(&mut ui);
    ui.wait_until("it asked for again", |_, _, _| {
        remote.waiting(Answers::NewSessions) == 2
    });
    remote.release(Answers::NewSessions);
    let workstation = MachineId::remote("workstation");
    wait_for_draft(&mut ui, &workstation, Runtime::Antigravity);

    ui.click("session-local-s1");
    ui.choose_new("Session");
    wait_for_draft(&mut ui, &MachineId::local(), Runtime::Rho);
}

/// With only an agent remembered, a lead, which runs on rho alone, fails
/// with rho's words and Open setup, which offers the providers alone and
/// closes with Back. So does a session once its agent is gone: its setup
/// reads the agents again, and finishing it opens the draft that waits,
/// its text kept.
#[test]
fn a_draft_that_cannot_open_opens_the_setup() {
    let local = MachineId::local();
    let home = tempfile::tempdir().expect("a rho home");
    let daemon = FakeDaemon::start(with_agents());
    open_in(&daemon, "bypass");
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with(
        "setup-agents-stuck",
        daemon.target(),
        Some(daemon),
        machines,
    );
    next(&mut ui);
    wait_for_row(&mut ui, "onboarding-agent-claude-code", Row::Picked);
    next(&mut ui);
    wait_for_draft(&mut ui, &local, Runtime::ClaudeCode);
    close_project_window(&mut ui);

    ui.choose_new("Lead");
    close_project_window(&mut ui);
    ui.wait_until("the lead refused", |window, _, _| {
        is_visible(window, "draft-open-setup")
    });
    shots(&mut ui, "lead");
    ui.click("draft-open-setup");
    ui.wait_until("the providers", |window, _, _| {
        is_visible(window, "onboarding-provider-0")
    });
    ui.act(|window, _| assert!(!is_visible(window, "onboarding-agent-claude-code")));
    ui.click("onboarding-back");
    ui.wait_until("the lead's draft again", |window, cx, app| {
        !onboarding(cx, app, &local) && is_visible(window, "draft-open-setup")
    });

    ui.fake()
        .install_claude_code(Path::new("/rho-ui-test/no-adapter"));
    ui.choose_new("Session");
    close_project_window(&mut ui);
    ui.wait_until("the session refused", |window, _, _| {
        is_visible(window, "draft-open-setup")
    });
    ui.type_in("Port the lexer.");
    shots(&mut ui, "gone");
    ui.click("draft-open-setup");
    wait_for_row(&mut ui, "onboarding-agent-antigravity", Row::Picked);
    ui.act(|window, _| assert!(!is_visible(window, "onboarding-agent-claude-code")));
    next(&mut ui);
    wait_for_draft(&mut ui, &local, Runtime::Antigravity);
    let app = ui.app.clone();
    let prompt = ui.cx.update(|cx| {
        let draft = app.read(cx).draft().expect("the draft");
        draft.read(cx).composer_prompt(cx)
    });
    assert_eq!(prompt.text(), "Port the lexer.");
}

/// A draft set to Supervised keeps that mode, so the setup opened once its
/// agent is gone rules out an agent that doesn't take it, whatever mode the
/// machine's new sessions open in.
#[test]
fn the_setup_of_a_failed_draft_goes_by_its_own_mode() {
    let daemon = FakeDaemon::start(with_agents());
    open_in(&daemon, "bypass");
    let mut ui = Harness::open(
        "setup-agents-own-mode",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    next(&mut ui);
    wait_for_row(&mut ui, "onboarding-agent-claude-code", Row::Picked);
    next(&mut ui);
    wait_for_draft(&mut ui, &MachineId::local(), Runtime::ClaudeCode);
    close_project_window(&mut ui);
    ui.click("config-mode");
    click_label(&mut ui, "Supervised");
    ui.wait_until("Supervised in use", |_, cx, app| {
        app.draft()
            .and_then(|draft| draft.read(cx).session().map(permission_mode))
            == Some(Some(PermissionMode::Supervised))
    });

    ui.fake()
        .install_claude_code(Path::new("/rho-ui-test/no-adapter"));
    ui.fake().restart();
    ui.wait_until("the session refused", |window, _, _| {
        is_visible(window, "draft-open-setup")
    });
    ui.click("draft-open-setup");
    wait_for_row(&mut ui, "onboarding-agent-antigravity", Row::Unpicked);
    shots(&mut ui, "ruled-out");
    ui.act(|window, _| {
        assert!(!is_usable(window, "onboarding-agent-antigravity-radio"));
    });
}

/// Bypass agreed to for Devin, which then doesn't open, goes no further: the
/// setup opened from the draft offers no agent that only Bypass allows, and
/// once a model is set up there, rho opens the draft in its own mode.
#[test]
fn bypass_agreed_for_devin_ends_with_it() {
    let local = MachineId::local();
    let script = Script {
        devin: DevinOptions::Unseen,
        ..unset()
    };
    let daemon = FakeDaemon::start(script);
    open_in(&daemon, "bypass");
    let mut ui = Harness::open(
        "setup-agents-bypass",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    offer(&mut ui, Runtime::Devin);
    next(&mut ui);
    // A preview is never picked already.
    wait_for_row(&mut ui, "onboarding-agent-devin", Row::Unpicked);
    ui.act(|window, cx| window.click("onboarding-agent-devin", cx));
    next(&mut ui);
    wait_for_draft(&mut ui, &local, Runtime::Devin);
    close_project_window(&mut ui);

    // A draft with a message is left as it is, for a new one.
    ui.type_in("Port the lexer.");
    open_in(ui.fake(), "auto");
    ui.choose_new("Session");
    close_project_window(&mut ui);
    ui.wait_until("the refusal", |window, _, _| {
        is_usable(window, "use-in-bypass")
    });
    let why = "could not open session: no Devin here";
    ui.fake().refuse_opens_on(Runtime::Devin, Some(why));
    ui.click("use-in-bypass");
    click_label(&mut ui, "Use in Bypass");
    ui.wait_until("the other refusal", |_, cx, app| {
        (app.draft()).is_some_and(|draft| draft.read(cx).error() == Some(why))
    });

    ui.click("draft-open-setup");
    wait_for_row(&mut ui, "onboarding-agent-devin", Row::Unpicked);
    ui.act(|window, _| assert!(!is_usable(window, "onboarding-agent-devin-radio")));
    ui.act(|window, cx| window.click("onboarding-provider-0", cx));
    next(&mut ui);
    click_label(&mut ui, "API key");
    ui.click("provider-form-key");
    ui.act(|window, cx| window.input("sk-fake", cx));
    ui.click("provider-form-save");
    ui.wait_until("the models", |window, _, _| {
        is_visible(window, "onboarding-model-0-radio")
    });
    next(&mut ui);
    ui.wait_until("the model saved", |window, _, _| {
        is_visible(window, "onboarding-model")
    });
    next(&mut ui);
    wait_for_draft(&mut ui, &local, Runtime::Rho);
    let app = ui.app.clone();
    let mode = ui.cx.update(|cx| {
        let draft = app.read(cx).draft().expect("the draft").read(cx);
        draft.session().and_then(permission_mode)
    });
    assert_eq!(mode, Some(PermissionMode::Auto));
}

/// In the setup opened from a failed draft, Back from a model list that
/// failed leads to the key saved, though its provider counts as signed in,
/// and another key finishes the setup: the draft opens.
#[test]
fn another_key_gets_past_a_failed_model_list() {
    let local = MachineId::local();
    let daemon = FakeDaemon::start(with_agents());
    daemon.fail_model_lists(usize::MAX);
    open_in(&daemon, "bypass");
    let mut ui = Harness::open(
        "setup-agents-models",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    next(&mut ui);
    wait_for_row(&mut ui, "onboarding-agent-claude-code", Row::Picked);
    next(&mut ui);
    wait_for_draft(&mut ui, &local, Runtime::ClaudeCode);
    close_project_window(&mut ui);
    ui.fake()
        .install_claude_code(Path::new("/rho-ui-test/no-adapter"));
    ui.fake().restart();
    ui.click("draft-open-setup");

    sign_in_with_key(&mut ui, "sk-old");
    ui.wait_until("the list failed", |window, _, _| {
        is_visible(window, "onboarding-problem")
    });
    shots(&mut ui, "failed");
    ui.click("onboarding-back");
    ui.fake().fail_model_lists(0);
    enter_key(&mut ui, "sk-new");
    wait_for_models(&mut ui);
    assert_eq!(ui.fake().api_key(KEY_AUTH).as_deref(), Some("sk-new"));
    next(&mut ui);
    ui.wait_until("the model saved", |window, _, _| {
        is_visible(window, "onboarding-model")
    });
    next(&mut ui);
    wait_for_draft(&mut ui, &local, Runtime::Rho);
}
