//! A lead another lead started, on a fake daemon: a main session of its
//! own, in the sidebar and wherever main sessions count.

use rho_ui_core::fake_daemon::Pose;

use super::*;

/// The second lead, which the first started, has its own row and all that
/// is under it. The first's Agents tab keeps one row for it, which
/// opens it as a lead, with nothing above it to go back to.
#[test]
fn a_lead_another_lead_started_is_a_main_session() {
    let home = tempfile::tempdir().expect("a rho home");
    let folder = home.path().join("leads").join("first");
    std::fs::create_dir_all(&folder).expect("the lead's folder");
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_lead("first", &folder, "Ship the parser", &[]);
    for (starter, id, title, agent) in [
        ("first", "w1", "Write the parser", "pr-worker"),
        ("first", "second", "Ship the lexer", "lead"),
        ("second", "orch", "Plan the lexer", "orchestrator"),
        ("orch", "w2", "Write the lexer", "pr-worker"),
    ] {
        daemon.start_session(starter, id, title, Started::Idle);
        daemon.set_agent(id, agent);
    }
    daemon.pose("w1", Pose::Working);
    daemon.pose("w2", Pose::Approval("cargo test"));
    keep(&daemon, &["s1"]);
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("started-lead", daemon.target(), Some(daemon), machines);
    ui.wait_until("both leads", |window, _, _| {
        is_visible(window, "session-local-first") && is_visible(window, "session-local-second")
    });
    ui.wait_for_label("session-local-first-status", "Working");
    ui.wait_for_label("session-local-second-status", "1 needs you");
    let count = ui.cx.update(|cx| ui.app.read(cx).attention_count());
    assert_eq!(count, 1, "the title counts the second lead alone");

    ui.act(|window, cx| window.right_click("session-local-first", cx));
    click_menu_item(&mut ui, "Open Agents");
    ui.wait_for_panel();
    ui.wait_until("the first lead's agents", |window, _, _| {
        is_visible(window, "agents-item-local-w1") && is_visible(window, "agents-item-local-second")
    });
    ui.act(|window, _| {
        for id in ["agents-needs-you", "agents-item-local-orch"] {
            assert!(!is_visible(window, id), "{id} is the second lead's");
        }
    });
    assert_eq!(
        ui.label("agents-item-local-second-rollup").as_deref(),
        Some("2 agents · 1 needs you")
    );
    shots(&mut ui, "sidebar");

    // What the second lead itself waits for, the first's Agents does say.
    assert_eq!(ui.label("panel-tab-agents").as_deref(), Some("Agents"));
    ui.fake().pose("second", Pose::Question("Ship both?"));
    ui.fake().say_sessions_changed();
    ui.wait_for_label("panel-tab-agents", "Agents, needs you");
    ui.wait_until("the second lead's question", |window, _, _| {
        is_visible(window, "agents-ask-local-second-0-question")
    });

    ui.click("agents-item-local-second");
    ui.wait_for_session("the second lead", |session| {
        session.id().as_str() == "second"
    });
    ui.wait_until("a lead's tabs", |window, _, _| {
        is_visible(window, "panel-tab-brief") && is_visible(window, "agents-item-local-orch")
    });
    ui.act(|window, _| assert!(!is_visible(window, "title-back"), "nothing above a lead"));
}
