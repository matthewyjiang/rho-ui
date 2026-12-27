//! What a lead's Agents tab says of sessions whose last turn ended.

use rho_ui_core::fake_daemon::Pose;

use super::*;

const WIDE: (f32, f32) = (1200., 1000.);

/// Turns that ended unseen under a lead: none calls the person with Done, in
/// the list, on the board or filtered. A stream whose pull requests all
/// merged says that sessions under it go on.
#[test]
fn a_leads_agents_never_call_with_done() {
    let home = tempfile::tempdir().expect("a rho home");
    let folder = home.path().join("leads").join("nsh");
    std::fs::create_dir_all(&folder).expect("the lead's folder");
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_lead("lead", &folder, "Bring NSH to the phone", &[]);
    let merged = [
        ("w-keys", 87, "Send the arrow keys"),
        ("w-paste", 88, "Paste into the shell"),
        ("w-colors", 89, "Match the terminal colors"),
        ("w-font", 90, "Bundle the terminal font"),
    ];
    let start = |starter, id, title| {
        daemon.start_session(starter, id, title, Started::Idle);
        daemon.pose(id, Pose::Working);
    };
    start("lead", "w-notes", "Compare terminal libraries");
    start("lead", "w-inset", "Keep the prompt above the keyboard");
    start("lead", "o-nsh", "NSH port milestone 1 for iPhone");
    daemon.set_agent("o-nsh", "orchestrator");
    for (id, _, title) in merged {
        start("o-nsh", id, title);
    }
    start("o-nsh", "w-scroll", "Scroll back through output");
    start("o-nsh", "w-battery", "Measure the battery use");
    for (id, number, title) in
        merged
            .into_iter()
            .chain([("w-inset", 91, "Keep the prompt above the keyboard")])
    {
        let mut link = linked_pr("github.com", number, title, PullRequestLinkOrigin::Agent);
        link.summary.as_mut().expect("a read link").state = PullRequestState::Merged;
        daemon.edit_pull_requests(&SessionId::from(id), |set| set.linked.push(link));
    }
    for id in ["w-notes", "w-inset", "o-nsh"]
        .into_iter()
        .chain(merged.map(|(id, ..)| id))
    {
        daemon.finish(id);
    }
    daemon.finish("w-battery");
    daemon.prompt_from_starter("w-battery", "background");
    keep(&daemon, &["s1"]);
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("agent-results", daemon.target(), Some(daemon), machines);
    ui.wait_until("the lead", |window, _, _| {
        is_visible(window, "session-local-lead")
    });
    ui.act(|window, cx| window.right_click("session-local-lead", cx));
    click_menu_item(&mut ui, "Open Agents");
    ui.wait_for_panel();
    scale_window(&mut ui, 100, WIDE);
    ui.wait_for_label("agents-item-local-w-battery-rollup", "Waiting");
    ui.wait_for_label("agents-item-local-w-scroll-rollup", "Working");
    ui.wait_for_label("agents-item-local-w-notes-rollup", "Idle");
    ui.wait_for_label("agents-item-local-w-inset-rollup", "#91 · Merged");
    ui.wait_for_label("agents-item-local-w-keys-rollup", "#87 · Merged");
    ui.wait_for_label(
        "agents-item-local-o-nsh-rollup",
        "4 of 4 merged · 6 agents · 2 in progress",
    );
    assert_eq!(
        ui.fake().seen("w-notes").seen_at_ms,
        None,
        "nobody opened the idle one"
    );
    shots_of(&mut ui, "list");

    ui.click("agents-layout");
    ui.wait_for_label("agents-finished", "Finished · 7");
    ui.wait_for_label("agents-item-local-w-notes-rollup", "Idle");
    ui.wait_for_label("agents-item-local-o-nsh-rollup", "6 agents · 2 in progress");
    shots_of(&mut ui, "board");

    ui.click("agents-layout");
    ui.click("agents-filter");
    click_menu_item(&mut ui, "Finished");
    ui.wait_for_label("agents-filter", "Filter agents (active)");
    ui.wait_for_label("agents-item-local-w-notes-rollup", "Idle");
    ui.wait_for_label("agents-item-local-w-inset-rollup", "#91 · Merged");
    ui.wait_for_label("agents-item-local-o-nsh-rollup", "6 agents · 2 in progress");
}

/// Shoots the tab as `step`, in a wide window and on a phone, where the
/// panel lies over the conversation once it is opened.
fn shots_of(ui: &mut Harness, step: &str) {
    shots(ui, &format!("{step}-wide"));
    scale_window(ui, 100, (390., 844.));
    ui.toggle_pane("toggle-right-panel");
    ui.wait_until("the panel", |window, _, _| {
        is_visible(window, "right-panel")
    });
    shots(ui, &format!("{step}-390"));
    ui.toggle_pane("toggle-right-panel");
    scale_window(ui, 100, WIDE);
}
