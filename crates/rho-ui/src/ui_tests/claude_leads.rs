//! A lead on Claude Code: picked in its draft, or what a machine set up
//! with Claude Code alone starts one on, and gone on from once Claude Code
//! lost its conversation. `runtimes.rs` and `setup_agents.rs` keep a lead on
//! a Rho that runs leads on its own loop alone.

use rho_ui_core::fake_daemon::{
    runtime_logins::AGENT_CODE, runtimes::LOST_PROMPT, ClaudeCode, FakeInstall, RuntimeMethods,
};
use rho_ui_core::{Runtime, RuntimeSignInState, LEAD_AGENT};

use super::agent_sign_in::{paste_code, wait_for_page, PICKER};
use super::configured::wait_gone;
use super::experimental::offer;
use super::onboarding::{next, unset};
use super::setup_agents::{open_in, wait_for_draft, wait_for_row, with_agents, Row};
use super::*;
use crate::session_settings::runtime_id;

const OPUS: &str = "model-claude-code/opus";

/// A Rho that runs a lead on Claude Code.
fn on_claude_code() -> Script {
    Script {
        runtimes: RuntimeMethods::ClaudeDelegates,
        ..Script::default()
    }
}

/// The app on `daemon`, whose leads have their folders in `rho_home`, with
/// `machines` for the rest.
fn open_at(name: &'static str, daemon: FakeDaemon, rho_home: &Path, machines: Machines) -> Harness {
    let machines = Machines {
        rho_home: Some(rho_home.to_path_buf()),
        ..machines
    };
    Harness::open_with(name, daemon.target(), Some(daemon), machines)
}

/// Another machine's daemon, and its socket.
fn machine_at(script: Script) -> (FakeDaemon, PathBuf) {
    let daemon = FakeDaemon::start(script);
    let DaemonTarget::Socket(socket) = daemon.target() else {
        panic!("a fake daemon listens on a socket");
    };
    (daemon, socket)
}

/// Clicks New lead and waits for its draft's session, with the project
/// window over it.
fn new_lead(ui: &mut Harness) {
    ui.wait_until("the sidebar", |window, _, _| is_visible(window, "new-lead"));
    ui.click("new-lead");
    ui.wait_until("the lead's draft", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            let draft = draft.read(cx);
            draft.kind() == Kind::Lead && draft.session_key().is_some()
        })
    });
}

/// Picks Claude Code's Opus for the lead's draft on screen, on `machine`.
fn pick_opus(ui: &mut Harness, machine: &MachineId) {
    close_project_window(ui);
    ui.click("config-panel");
    ui.wait_until("Claude Code's models", |window, _, _| {
        is_visible(window, "model-runtime-claude-code")
    });
    ui.act(|window, cx| window.input("opus", cx));
    ui.wait_until("Opus", |window, _, _| is_usable(window, OPUS));
    ui.click(OPUS);
    wait_for_draft(ui, machine, Runtime::ClaudeCode);
}

/// What the lead's draft on screen will run on.
fn draft_model(ui: &mut Harness) -> Option<ModelRef> {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let draft = app.read(cx).draft()?.read(cx);
        Some(draft.session()?.options()?.model().current().clone())
    })
}

/// A lead's draft offers Claude Code's models beside Rho's and no other
/// runtime's. The lead that the message starts, not only its draft's
/// session, runs there as Rho's lead agent, on the model picked, in a
/// folder of its own, reaching the projects picked, and starts its workers
/// there. It stays there: its own list picks no model of Rho's.
#[test]
fn a_lead_starts_on_the_claude_code_model_picked() {
    let rho_home = tempfile::tempdir().expect("a rho home");
    let code = tempfile::tempdir().expect("a projects folder");
    let project = code.path().join("parser");
    std::fs::create_dir(&project).expect("a project");
    let machines = Machines {
        projects: Projects::of([&project]),
        ..Machines::default()
    };
    let daemon = FakeDaemon::start(on_claude_code());
    let mut ui = open_at("claude-lead", daemon, rho_home.path(), machines);
    new_lead(&mut ui);
    let row = format!("project-local:{}", project.display());
    ui.click(row.leak());
    close_project_window(&mut ui);
    ui.click("config-panel");
    ui.wait_until("both runtimes", |window, _, _| {
        is_visible(window, "model-runtime-rho") && is_visible(window, "model-runtime-claude-code")
    });
    offer(&mut ui, Runtime::Devin);
    for other in ["antigravity", "devin"] {
        ui.act(|window, cx| window.input(other, cx));
        ui.settle();
        ui.act(|window, cx| {
            let heading = SharedString::from(format!("model-runtime-{other}"));
            assert!(!is_visible(window, heading), "{other} runs no lead");
            window.press("secondary-a", cx);
            window.press("backspace", cx);
        });
    }
    ui.wait_until("every model again", |window, _, _| {
        is_visible(window, "model-fake/small")
    });
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(&mut ui, "picker");
    ui.act(|window, cx| window.press("escape", cx));
    pick_opus(&mut ui, &MachineId::local());
    shots(&mut ui, "draft");

    ui.send("Fix the parser!");
    let opus = ModelRef::new("claude-code", "opus");
    ui.wait_for_session("the lead on Claude Code", |session| {
        session.agent() == Some(LEAD_AGENT)
            && session.engine().runtime() == Some(Runtime::ClaudeCode)
            && session.options().map(|now| now.model().current()) == Some(&opus)
            && !session.entries().is_empty()
    });
    let id = ui.session().id().to_string();
    let folder = platform::canonicalize(&rho_home.path().join("leads/fix-the-parser"))
        .expect("the lead's folder");
    assert_eq!(ui.fake().agent(&id).as_deref(), Some(LEAD_AGENT));
    assert_eq!(ui.fake().engine(&id), Some(Runtime::ClaudeCode));
    assert_eq!(ui.fake().cwd(&id), Some(folder));
    assert_eq!(ui.fake().added_dirs(&id), Some(vec![project]));
    let started = ui.session().started_session_defaults().cloned();
    assert_eq!(
        started.and_then(|started| started.runtime()),
        Some(Runtime::ClaudeCode)
    );

    for (starter, child, title, agent) in [
        (id.as_str(), "orch", "Plan the parser", "orchestrator"),
        ("orch", "worker", "Write the parser", "pr-worker"),
    ] {
        ui.fake()
            .start_session(starter, child, title, Started::Idle);
        ui.fake().run_on_claude(child);
        ui.fake().set_agent(child, agent);
    }
    let row = SharedString::from(format!("session-local-{id}"));
    ui.act(|window, cx| window.right_click(row.clone(), cx));
    click_menu_item(&mut ui, "Open Agents");
    ui.wait_for_panel();
    wait_for_jobs(&mut ui, "its tree", |window| {
        is_visible(window, "agents-item-local-orch")
    });
    shots(&mut ui, "tree");

    ui.click("config-panel");
    ui.wait_until("its runtimes", |window, _, _| {
        is_visible(window, "model-runtime-claude-code") && is_visible(window, "model-runtime-rho")
    });
    ui.act(|window, _| assert!(!is_visible(window, "model-fake/small")));
}

/// On a machine set up with Claude Code alone, whose Rho has no model, a new
/// lead starts on Claude Code: Rho would refuse it, with no picker to say
/// otherwise.
#[test]
fn a_lead_starts_on_the_agent_of_the_setup() {
    let local = MachineId::local();
    let rho_home = tempfile::tempdir().expect("a rho home");
    let daemon = FakeDaemon::start(Script {
        runtimes: RuntimeMethods::ClaudeDelegates,
        claude_code: ClaudeCode::Installed,
        ..unset()
    });
    open_in(&daemon, "bypass");
    let mut ui = open_at(
        "claude-lead-setup",
        daemon,
        rho_home.path(),
        Machines::default(),
    );
    next(&mut ui);
    wait_for_row(&mut ui, "onboarding-agent-claude-code", Row::Picked);
    next(&mut ui);
    wait_for_draft(&mut ui, &local, Runtime::ClaudeCode);
    close_project_window(&mut ui);

    new_lead(&mut ui);
    wait_for_draft(&mut ui, &local, Runtime::ClaudeCode);
    close_project_window(&mut ui);
    ui.send("Fix the parser!");
    ui.wait_for_session("the lead", |session| session.agent() == Some(LEAD_AGENT));
    assert_eq!(ui.session().engine().runtime(), Some(Runtime::ClaudeCode));
}

/// Opens the setup from a new lead's draft that Rho refuses for want of a
/// model, on a machine set up with `agent` alone, whose Rho runs agents on
/// Claude Code.
fn stuck_lead(daemon: FakeDaemon, agent: Runtime, rho_home: &Path) -> Harness {
    open_in(&daemon, "bypass");
    let mut ui = open_at("claude-lead-stuck", daemon, rho_home, Machines::default());
    next(&mut ui);
    let row = format!("onboarding-agent-{}", runtime_id(agent));
    ui.act(|window, cx| window.click(SharedString::from(row.clone()), cx));
    wait_for_row(&mut ui, &row, Row::Picked);
    next(&mut ui);
    wait_for_draft(&mut ui, &MachineId::local(), agent);
    close_project_window(&mut ui);
    ui.click("new-lead");
    close_project_window(&mut ui);
    ui.wait_until("the lead refused", |window, _, _| {
        is_visible(window, "draft-open-setup")
    });
    ui.click("draft-open-setup");
    ui.wait_until("the providers", |window, _, _| {
        is_visible(window, "onboarding-provider-0")
    });
    ui
}

/// A stuck lead's setup offers Claude Code and no other agent, and the lead
/// starts there once it is picked.
#[test]
fn a_stuck_leads_setup_offers_claude_code_alone() {
    let rho_home = tempfile::tempdir().expect("a rho home");
    let daemon = FakeDaemon::start(Script {
        runtimes: RuntimeMethods::ClaudeDelegates,
        ..with_agents()
    });
    let mut ui = stuck_lead(daemon, Runtime::Antigravity, rho_home.path());
    offer(&mut ui, Runtime::Devin);
    wait_for_row(&mut ui, "onboarding-agent-claude-code", Row::Picked);
    ui.act(|window, _| {
        for other in ["onboarding-agent-antigravity", "onboarding-agent-devin"] {
            assert!(!is_visible(window, other), "{other} runs no lead");
        }
    });
    next(&mut ui);
    wait_for_draft(&mut ui, &MachineId::local(), Runtime::ClaudeCode);
    let app = ui.app.clone();
    let kind = (ui.cx).update(|cx| app.read(cx).draft().map(|draft| draft.read(cx).kind()));
    assert_eq!(kind, Some(Kind::Lead));
}

/// The user's own lead that can't run on Claude Code starts on Rho whatever
/// the machine was set up with, and its setup offers no agent.
#[test]
fn a_lead_of_the_users_own_keeps_to_rho_after_the_setup() {
    let rho_home = tempfile::tempdir().expect("a rho home");
    let daemon = FakeDaemon::start(Script {
        runtimes: RuntimeMethods::ClaudeDelegates,
        ..with_agents()
    });
    daemon.keep_leads_on_rho();
    let mut ui = stuck_lead(daemon, Runtime::ClaudeCode, rho_home.path());
    ui.act(|window, _| assert!(!is_visible(window, "onboarding-agent-claude-code")));
}

/// A lead's draft on Claude Code moved to another machine stays on it, on
/// its model, where that machine's Rho runs leads there, and else goes back
/// to Rho and says why.
#[test]
fn a_moved_lead_goes_back_to_rho_where_claude_code_runs_none() {
    let rho_home = tempfile::tempdir().expect("a rho home");
    let (_newer, newer) = machine_at(on_claude_code());
    let (_older, older) = machine_at(Script::default());
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("newer"), RemoteMachine::new("older")];
    let machines = Machines {
        settings,
        remote_sockets: vec![("newer".to_owned(), newer), ("older".to_owned(), older)],
        ..Machines::default()
    };
    let daemon = FakeDaemon::start(on_claude_code());
    let mut ui = open_at("claude-lead-moved", daemon, rho_home.path(), machines);
    new_lead(&mut ui);
    pick_opus(&mut ui, &MachineId::local());

    ui.click("project-machine");
    click_menu_item(&mut ui, "newer");
    wait_for_draft(&mut ui, &MachineId::remote("newer"), Runtime::ClaudeCode);
    ui.wait_until("still on Opus", |window, _, _| {
        label_of(window, "config-panel").is_some_and(|label| label.contains("Opus"))
    });
    let opus = Some(ModelRef::new("claude-code", "opus"));
    assert_eq!(draft_model(&mut ui), opus);

    ui.click("project-machine");
    click_menu_item(&mut ui, "older");
    wait_for_draft(&mut ui, &MachineId::remote("older"), Runtime::Rho);
    ui.wait_until("why", |window, _, _| {
        is_visible(window, "draft-error-notice")
    });
    shots(&mut ui, "older");
}

/// A lead's draft installs Claude Code's adapter where it is missing, and
/// then opens there.
#[test]
fn a_leads_draft_installs_the_adapter() {
    let rho_home = tempfile::tempdir().expect("a rho home");
    let daemon = FakeDaemon::start(on_claude_code());
    daemon.lose_claude_code(FakeInstall::Works);
    let mut ui = open_at(
        "claude-lead-install",
        daemon,
        rho_home.path(),
        Machines::default(),
    );
    new_lead(&mut ui);
    close_project_window(&mut ui);
    ui.click("config-panel");
    ui.wait_until("Install", |window, _, _| {
        is_usable(window, "runtime-install-claude-code")
    });
    ui.click("runtime-install-claude-code");
    ui.wait_until("Opus on offer", |window, _, _| is_usable(window, OPUS));
    ui.click(OPUS);
    wait_for_draft(&mut ui, &MachineId::local(), Runtime::ClaudeCode);
}

/// A lead whose conversation Claude Code lost goes on as a new lead in the
/// same folder, where its brief is, in the same mode, which isn't the one
/// Rho opens sessions in, with the same projects, though one is none of the
/// user's: through a move to a machine
/// whose Rho runs no lead there, a quit there with the message
/// unsent, the move back, and a start the daemon refuses, which removes no
/// folder, even an empty one. New lead
/// doesn't go on from it.
#[test]
fn a_lost_lead_starts_fresh_in_its_folder() {
    let rho_home = tempfile::tempdir().expect("a rho home");
    let code = tempfile::tempdir().expect("a projects folder");
    let folder = rho_home.path().join("leads/release");
    let projects = ["cli", "docs"].map(|name| code.path().join(name));
    for dir in projects.iter().chain([&folder]) {
        std::fs::create_dir_all(dir).expect("a folder");
    }
    let daemon = FakeDaemon::start(on_claude_code());
    daemon.save_lead("lead", &folder, "Coordinate the release", &projects);
    daemon.run_on_claude("lead");
    daemon.set_agent("lead", LEAD_AGENT);
    let (_workstation, there) = machine_at(Script::default());
    let workstation = MachineId::remote("workstation");
    let machines = || {
        let mut settings = Settings::default();
        settings.machines = vec![RemoteMachine::new("workstation")];
        Machines {
            projects: Projects::of([&projects[0]]),
            rho_home: Some(rho_home.path().to_path_buf()),
            settings,
            remote_sockets: vec![("workstation".to_owned(), there.clone())],
            ..Machines::default()
        }
    };
    let mut ui = open_at("claude-lead-lost", daemon, rho_home.path(), machines());
    ui.wait_until("the lead", |window, _, _| {
        is_visible(window, "session-local-lead")
    });
    let lose = |ui: &mut Harness| {
        ui.click("session-local-lead");
        ui.wait_until("Start fresh", |window, _, _| {
            is_usable(window, "start-fresh")
        });
    };
    let continued = |ui: &mut Harness| {
        let app = ui.app.clone();
        ui.cx.update(|cx| {
            let draft = app.read(cx).draft().expect("the lead's draft").read(cx);
            assert_eq!(draft.kind(), Kind::Lead);
            draft.continued_folder().map(Path::to_path_buf)
        })
    };
    ui.click("session-local-lead");
    ui.wait_for_session("the lead, loaded", |session| {
        session.id().as_str() == "lead" && !session.is_replaying()
    });
    ui.click("config-mode");
    click_label(&mut ui, "Supervised");
    ui.wait_for_session("Supervised", |session| {
        permission_mode(session) == Some(PermissionMode::Supervised)
    });
    ui.send(LOST_PROMPT);
    lose(&mut ui);
    shots(&mut ui, "lost");
    ui.click("start-fresh");
    wait_for_draft(&mut ui, &MachineId::local(), Runtime::ClaudeCode);
    assert_eq!(continued(&mut ui), Some(folder.clone()));
    ui.click("new-lead");
    ui.wait_until("another draft", |_, cx, app| {
        app.draft()
            .is_some_and(|draft| draft.read(cx).continued_folder().is_none())
    });
    close_project_window(&mut ui);

    lose(&mut ui);
    ui.click("start-fresh");
    wait_for_draft(&mut ui, &MachineId::local(), Runtime::ClaudeCode);
    ui.type_in("Go on from the brief");
    shots(&mut ui, "fresh");
    ui.click("project-machine");
    click_menu_item(&mut ui, "workstation");
    wait_for_draft(&mut ui, &workstation, Runtime::Rho);
    assert_eq!(continued(&mut ui), None, "the folder is on this machine");
    let mut ui = ui.reopen_on("claude-lead-lost-again", machines());
    click_label(&mut ui, "Go on from the brief");
    wait_for_draft(&mut ui, &workstation, Runtime::Rho);
    ui.click("project-machine");
    click_menu_item(&mut ui, "local");
    wait_for_draft(&mut ui, &MachineId::local(), Runtime::ClaudeCode);

    ui.fake()
        .refuse_opens_on(Runtime::ClaudeCode, Some("Claude Code is out"));
    ui.click("composer-send");
    ui.wait_until("the refusal", |window, _, _| {
        is_visible(window, "draft-error-notice") && is_usable(window, "composer-send")
    });
    assert!(folder.is_dir(), "a refused start leaves the folder");
    ui.fake().refuse_opens_on(Runtime::ClaudeCode, None);
    ui.click("composer-send");
    ui.wait_for_session("the new lead", |session| {
        session.id().as_str() != "lead" && session.agent() == Some(LEAD_AGENT)
    });
    let id = ui.session().id().to_string();
    assert_eq!(ui.fake().engine(&id), Some(Runtime::ClaudeCode));
    assert_eq!(ui.fake().cwd(&id), Some(folder));
    assert_eq!(ui.fake().added_dirs(&id), Some(projects.to_vec()));
    assert_eq!(
        permission_mode(&ui.session()),
        Some(PermissionMode::Supervised)
    );
}

/// Where Claude Code is signed out, a lead's draft offers its sign-in, and so
/// does the lead once a turn fails for it. Both go on after it as they were:
/// the draft with its project, and the lead in its session and folder.
#[test]
fn a_lead_signs_claude_code_in() {
    let rho_home = tempfile::tempdir().expect("a rho home");
    let code = tempfile::tempdir().expect("a projects folder");
    let project = code.path().join("parser");
    std::fs::create_dir(&project).expect("a project");
    let machines = Machines {
        projects: Projects::of([&project]),
        ..Machines::default()
    };
    let daemon = FakeDaemon::start(on_claude_code());
    daemon.sign_in_agents(RuntimeSignInState::SignedOut, RuntimeSignInState::SignedOut);
    let mut ui = open_at("claude-lead-sign-in", daemon, rho_home.path(), machines);
    new_lead(&mut ui);
    let row = format!("project-local:{}", project.display());
    ui.click(row.leak());
    close_project_window(&mut ui);
    ui.click("config-panel");
    ui.wait_until("the draft's offer", |window, _, _| {
        is_usable(window, PICKER)
    });
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(&mut ui, "draft");
    ui.click(PICKER);
    wait_for_page(&mut ui);
    paste_code(&mut ui, AGENT_CODE);
    wait_gone(&mut ui, "agent-sign-in");
    pick_opus(&mut ui, &MachineId::local());

    ui.fake()
        .set_agent_sign_in(Runtime::ClaudeCode, RuntimeSignInState::SignedOut);
    ui.send("Fix the parser!");
    ui.wait_until("the lead's offer", |window, _, _| {
        is_usable(window, "turn-sign-in")
    });
    shots(&mut ui, "failed");
    let failed = ui.session().id().clone();
    ui.click("turn-sign-in");
    wait_for_page(&mut ui);
    paste_code(&mut ui, AGENT_CODE);
    wait_gone(&mut ui, "agent-sign-in");
    ui.click("turn-retry");
    // The scripted turn runs as far as its approval.
    ui.wait_for_session("the turn under way", |session| {
        session.state() == &RunState::NeedsAction
    });
    let session = ui.session();
    assert_eq!(session.id(), &failed);
    assert_eq!(session.agent(), Some(LEAD_AGENT));
    let id = failed.to_string();
    let folder = platform::canonicalize(&rho_home.path().join("leads/fix-the-parser"))
        .expect("the lead's folder");
    assert_eq!(ui.fake().engine(&id), Some(Runtime::ClaudeCode));
    assert_eq!(ui.fake().cwd(&id), Some(folder));
    assert_eq!(ui.fake().added_dirs(&id), Some(vec![project]));
}

/// Child Sessions set back to Default in a lead's draft on Claude Code stays
/// Default in the lead sent, which Rho opens with Claude Code chosen.
#[test]
fn a_lead_starts_with_its_drafts_choice_for_child_sessions() {
    let rho_home = tempfile::tempdir().expect("a rho home");
    let daemon = FakeDaemon::start(on_claude_code());
    let mut ui = open_at(
        "claude-lead-children",
        daemon,
        rho_home.path(),
        Machines::default(),
    );
    new_lead(&mut ui);
    pick_opus(&mut ui, &MachineId::local());
    ui.click("config-panel");
    ui.click("config-scope-started");
    ui.wait_until("Default", |window, _, _| {
        is_usable(window, "model-started-default")
    });
    ui.click("model-started-default");
    ui.act(|window, cx| window.press("escape", cx));
    ui.send("Fix the parser!");
    ui.wait_for_session("the lead, its choice Default", |session| {
        session.agent() == Some(LEAD_AGENT)
            && session.started_session_defaults() == Some(&StartedSessionDefaults::default())
    });
}
