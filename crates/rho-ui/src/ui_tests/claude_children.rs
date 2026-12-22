//! What sessions on Claude Code start, on a daemon that lets them, as rho
//! 3.30 does (`RuntimeMethods::ClaudeDelegates`): an orchestrator among a
//! lead's agents, and what Child Sessions offers and keeps.

use rho_ui_core::{fake_daemon::RuntimeMethods, ReasoningLevel, Runtime, StartedReasoning};

use super::runtimes::{draft_on_claude, open_started_tab};
use super::*;

/// A daemon whose sessions on Claude Code start sessions.
fn delegating() -> Script {
    Script {
        runtimes: RuntimeMethods::ClaudeDelegates,
        ..Script::default()
    }
}

/// `model` of rho's own loop for the sessions a session starts, in `mode`.
fn on_rho(mode: StartedMode, model: &str) -> StartedSessionDefaults {
    StartedSessionDefaults::new(mode, Some(ModelRef::new("fake", model)))
}

/// Opens the menu of the child sessions' mode, and returns what it lists
/// once it is open.
fn mode_choices(ui: &mut Harness) -> Vec<String> {
    ui.click("config-started-mode");
    ui.wait_until("the mode menu", |window, _, _| {
        !menu_labels(window).is_empty()
    });
    ui.cx
        .update_window(ui.window, |_, window, _| menu_labels(window))
        .expect("window is open")
}

/// [`shots`], once the panel has risen into place and its menu has gone.
fn settled_shots(ui: &mut Harness, step: &str) {
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(ui, step);
}

/// In a lead's agents, an orchestrator on Claude Code is one before it has
/// workers, while a plain Claude Code session the lead started is a worker.
#[test]
fn an_orchestrator_on_claude_code_is_one_before_it_has_workers() {
    let home = tempfile::tempdir().expect("a rho home");
    let folder = home.path().join("leads").join("lead");
    std::fs::create_dir_all(&folder).expect("the lead's folder");
    let daemon = FakeDaemon::start(delegating());
    daemon.save_lead("lead", &folder, "Ship the parser", &[]);
    for (starter, id, title, agent) in [
        ("lead", "orch", "Plan the lexer", Some("orchestrator")),
        ("lead", "plain", "Check the grammar", None),
        ("lead", "busy", "Plan the parser", Some("orchestrator")),
        ("busy", "worker", "Write the parser", Some("pr-worker")),
    ] {
        daemon.start_session(starter, id, title, Started::Idle);
        daemon.run_on_claude(id);
        if let Some(agent) = agent {
            daemon.set_agent(id, agent);
        }
    }
    keep(&daemon, &["s1"]);
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("claude-tree", daemon.target(), Some(daemon), machines);
    ui.wait_until("the lead", |window, _, _| {
        is_visible(window, "session-local-lead")
    });
    ui.act(|window, cx| window.right_click("session-local-lead", cx));
    click_menu_item(&mut ui, "Open Agents");
    ui.wait_for_panel();
    ui.wait_for_label("agents-item-local-orch-rollup", "No workers yet · Idle");
    ui.wait_for_label("agents-item-local-plain-rollup", "Idle");
    shots(&mut ui, "agents");
}

/// Child Sessions on a Claude Code session lists rho's models under Rho and
/// names the config's beside Default, and either runtime's can be picked.
/// The reasoning levels are the picked model's, and the modes are those of
/// the runtime the child sessions run on.
#[test]
fn a_claude_code_session_chooses_what_its_child_sessions_run_on() {
    let mut ui = Harness::start("claude-children", delegating());
    ui.fake().run_on_claude("old");
    ui.fake().add_models("fake", &[FIVE_LEVELS]);
    let started = |session: &Session| session.started_session_defaults().cloned();
    open_started_tab(&mut ui);
    ui.wait_until("rho's models, and the config's", |window, _, _| {
        is_usable(window, "model-fake/large")
            && label_of(window, "model-started-default").as_deref() == Some("Default · Small")
    });
    ui.act(|window, _| {
        assert!(is_usable(window, "config-started-reasoning-high"));
        assert!(
            !is_visible(window, "config-started-reasoning-max"),
            "Small's levels"
        );
    });
    settled_shots(&mut ui, "default");

    ui.click("model-fake/five-levels");
    ui.wait_for_session("one of rho's models", |session| {
        started(session) == Some(on_rho(StartedMode::Default, FIVE_LEVELS.0))
    });
    ui.click("config-started-reasoning-max");
    ui.wait_for_session("a level it takes", |session| {
        started(session).map(|started| started.reasoning())
            == Some(StartedReasoning::Chosen(ReasoningLevel::Max))
    });
    let modes = mode_choices(&mut ui);
    assert_eq!(
        modes,
        [
            "Default",
            "Plan",
            "Supervised",
            "Allow edits",
            "Auto",
            "Bypass"
        ],
        "rho's modes, not the session's own"
    );
    click_menu_item(&mut ui, "Allow edits");
    ui.wait_for_session("a mode Claude Code doesn't take", |session| {
        started_mode(session) == Some(StartedMode::Chosen(PermissionMode::AllowEdits))
    });
    settled_shots(&mut ui, "rho");

    ui.act(|window, cx| window.input("opus", cx));
    ui.wait_until("Opus found", |window, _, _| {
        is_usable(window, "model-claude-code/opus") && !is_visible(window, "model-fake/large")
    });
    ui.click("model-claude-code/opus");
    ui.wait_for_session("one of Claude Code's", |session| {
        started(session).is_some_and(|started| {
            started.runtime() == Some(Runtime::ClaudeCode)
                && started.model() == Some(&ModelRef::new("claude-code", "opus"))
        })
    });
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
    });
    assert_eq!(
        mode_choices(&mut ui),
        ["Default", "Plan", "Supervised", "Bypass"]
    );
    click_menu_item(&mut ui, "Supervised");
    ui.wait_for_session("a mode Claude Code takes", |session| {
        started_mode(session) == Some(StartedMode::Chosen(PermissionMode::Supervised))
    });
    settled_shots(&mut ui, "claude");
}

/// On a session on rho's loop too, the modes are those of the runtime its
/// child sessions run on.
#[test]
fn child_sessions_on_claude_code_are_offered_its_modes() {
    let mut ui = Harness::start("claude-child-modes", Script::default());
    ui.fake()
        .save_started_runtime(&SessionId::from("old"), Runtime::ClaudeCode);
    open_started_tab(&mut ui);
    assert_eq!(
        mode_choices(&mut ui),
        ["Default", "Plan", "Supervised", "Bypass"]
    );
}

/// A draft on Claude Code comes back after a restart with what was chosen
/// for its child sessions, and the session its message starts has it.
#[test]
fn a_draft_on_claude_code_keeps_its_child_sessions_choice() {
    let mut ui = Harness::start("claude-draft", delegating());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    draft_on_claude(&mut ui, "sonnet");
    ui.click("config-panel");
    ui.wait_until("the switch", |window, _, _| {
        is_visible(window, "config-scope-started")
    });
    ui.click("config-scope-started");
    ui.click("config-started-mode");
    click_menu_item(&mut ui, "Plan");
    ui.act(|window, cx| window.input("large", cx));
    ui.wait_until("Large found", |window, _, _| {
        is_usable(window, "model-fake/large") && !is_visible(window, "model-fake/small")
    });
    ui.click("model-fake/large");
    let chosen = on_rho(StartedMode::Chosen(PermissionMode::Plan), "large");
    let in_draft = |chosen: StartedSessionDefaults| {
        move |_: &Window, cx: &App, app: &RhoApp| {
            app.draft().is_some_and(|draft| {
                let session = draft.read(cx).session();
                session.is_some_and(|session| {
                    session.engine().runtime() == Some(Runtime::ClaudeCode)
                        && session.started_session_defaults() == Some(&chosen)
                })
            })
        }
    };
    ui.wait_until("the choice in the draft", in_draft(chosen.clone()));
    ui.act(|window, cx| window.press("escape", cx));
    ui.settle();
    ui.type_in("list files");

    let mut ui = ui.reopen("claude-draft-back");
    click_label(&mut ui, "list files");
    ui.wait_until("the choice back", in_draft(chosen.clone()));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_session("the session with it", |session| {
        session.engine().runtime() == Some(Runtime::ClaudeCode)
            && session.started_session_defaults() == Some(&chosen)
    });
}
