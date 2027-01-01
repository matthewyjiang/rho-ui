//! A session whose last turn failed says so wherever it is listed: its
//! row, the rail, and for a lead's worker the lead's card and Agents tab.

use rho_ui_core::fake_daemon::{Pose, StreamPart};

use super::*;

const STEP: Duration = Duration::from_secs(1);

/// A failed worker says Failed in its lead's card and Agents tab, over what
/// its pull request says, until its next turn: opening it, which clears a
/// plain session's Failed, doesn't. The lead's row doesn't say it: the lead
/// prompted that turn, and handles it.
#[test]
fn a_failed_turn_shows_until_it_is_dealt_with() {
    let home = tempfile::tempdir().expect("a rho home");
    let folder = home.path().join("leads").join("release");
    std::fs::create_dir_all(&folder).expect("the lead's folder");
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_lead("lead", &folder, "Coordinate the release", &[]);
    for (id, title) in [
        ("w-fail", "Write the changelog"),
        ("w-pr", "Fix the installer"),
        ("w-run", "Test the installer"),
    ] {
        daemon.start_session("lead", id, title, Started::Idle);
        daemon.set_agent(id, "pr-worker");
    }
    let pr = linked_pr("github.com", 307, "Fix", PullRequestLinkOrigin::Agent);
    daemon.edit_pull_requests(&SessionId::from("w-pr"), |set| set.linked.push(pr));
    keep(&daemon, &["s1", "old"]);
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("failed-turns", daemon.target(), Some(daemon), machines);
    ui.wait_until("the lead", |window, _, _| {
        is_visible(window, "session-local-lead")
    });
    ui.act(|window, cx| window.right_click("session-local-lead", cx));
    click_menu_item(&mut ui, "Open Agents");
    ui.wait_for_panel();
    let sessions = ["w-fail", "w-pr", "w-run", "s1"];
    for id in sessions {
        ui.fake().pose(id, Pose::Working);
    }
    let has = |ui: &mut Harness, fact: &str| {
        let facts = session_card::facts(ui, "session-local-lead");
        facts.iter().any(|says| says == fact)
    };
    advance_until(&mut ui, STEP, "the turns", |ui| has(ui, "3 working"));
    ui.blur();
    for id in ["w-fail", "w-pr", "s1"] {
        ui.fake().stream(&SessionId::from(id), StreamPart::Failed);
    }
    advance_until(&mut ui, STEP, "the failures in the lead's card", |ui| {
        has(ui, "1 working") && has(ui, "2 failed") && has(ui, "0 of 1 merged")
    });
    ui.wait_for_label("session-local-lead-status", "Working");
    let rollup = |ui: &mut Harness, id: &str| ui.label(format!("agents-item-local-{id}-rollup"));
    assert_eq!(rollup(&mut ui, "w-fail").as_deref(), Some("Failed"));
    assert_eq!(
        rollup(&mut ui, "w-pr").as_deref(),
        Some("#307, checks passing · Failed")
    );
    ui.wait_for_label("session-local-s1-status", "Failed");
    shots(&mut ui, "failed");

    // Only the main session calls, as failed.
    ui.cx.advance_clock(Duration::from_secs(2));
    ui.frame();
    let posted: Vec<_> = (ui.notifications.borrow().iter())
        .map(|posted| (posted.tag.to_string(), posted.body.to_string()))
        .collect();
    let failed = ("session-local-s1".to_owned(), "Failed".to_owned());
    assert_eq!(posted, [failed]);

    ui.click("agents-show-board");
    ui.wait_until("the board", |window, _, _| {
        is_visible(window, "agents-board")
    });
    shots(&mut ui, "board");
    ui.toggle_pane("toggle-sidebar");
    ui.wait_for_label("rail-failed", "3 sessions failed");
    shots(&mut ui, "rail");

    // Seeing a session takes it off the rail, and off its own row in the
    // sidebar, but a worker's stays in the lead's.
    ui.see_from_elsewhere("w-fail");
    ui.wait_for_label("rail-failed", "2 sessions failed");
    ui.toggle_pane("toggle-sidebar");
    ui.click("session-local-s1");
    ui.wait_for_daemon("s1 seen", |fake| fake.seen("s1").seen_at_ms.is_some());
    ui.wait_until("its row without Failed", |window, _, _| {
        is_visible(window, "session-local-s1") && !says(window, "session-local-s1", "Failed")
    });
    assert!(has(&mut ui, "2 failed"));
    for id in ["w-fail", "w-pr"] {
        ui.fake().pose(id, Pose::Working);
    }
    advance_until(&mut ui, STEP, "the next turns", |ui| {
        has(ui, "3 working") && !has(ui, "2 failed")
    });
}
