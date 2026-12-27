//! The order of the active leads, on a fake daemon's two leads with their
//! orchestrators and workers: only a lead's own turns, and a question
//! under it that waits on the person, move it.

use rho_ui_core::fake_daemon::Pose;

use super::*;

/// Lead A, over orchestrator `o-a`, its worker `w-a`, and worker `s-a` it
/// started itself; then lead B, the newer, over worker `w-b`.
fn open() -> (Harness, tempfile::TempDir) {
    let home = tempfile::tempdir().expect("a rho home");
    let daemon = FakeDaemon::start(Script::default());
    let lead = |id: &str, title: &str| {
        let folder = home.path().join("leads").join(id);
        std::fs::create_dir_all(&folder).expect("the lead's folder");
        daemon.save_lead(id, &folder, title, &[]);
    };
    let started = |parent: &str, id: &str, title: &str, agent: &str| {
        daemon.start_session(parent, id, title, Started::Idle);
        daemon.set_agent(id, agent);
    };
    lead("lead-a", "Ship the sidebar");
    started("lead-a", "o-a", "Lead cards", "orchestrator");
    started("o-a", "w-a", "Draw the cards", "pr-worker");
    started("lead-a", "s-a", "Fix the fold", "pr-worker");
    lead("lead-b", "Ship the picker");
    started("lead-b", "w-b", "Group the models", "pr-worker");
    keep(&daemon, &["s1"]);
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("lead-order", daemon.target(), Some(daemon), machines);
    ui.wait_until("both leads", |window, _, _| {
        is_visible(window, "session-local-lead-a") && is_visible(window, "session-local-lead-b")
    });
    (ui, home)
}

/// Whether lead `upper`'s row is above lead `lower`'s.
fn above(ui: &mut Harness, upper: &str, lower: &str) -> bool {
    let mut top = |id: &str| ui.bounds_of(format!("session-local-{id}")).top();
    top(upper) < top(lower)
}

/// What runs and ends under a lead, and what rho marks Done there, leaves
/// it where it is, the newest lead on top: the lead reads its sessions'
/// results itself. Its own turn's end moves it up, its next turn doesn't
/// sink it, and a question under another lead that waits on the person
/// moves that one up.
#[test]
fn only_a_leads_own_turns_and_questions_move_it() {
    let (mut ui, _home) = open();
    let step = Duration::from_secs(1);
    assert!(above(&mut ui, "lead-b", "lead-a"), "the newer lead first");

    // A worker under lead A's orchestrator works and reports, then one lead
    // A started itself; rho marks the orchestrator Done.
    let working = |ui: &mut Harness| {
        ui.label("session-local-lead-a-status")
            .is_some_and(|label| label == "Working")
    };
    for worker in ["w-a", "s-a"] {
        ui.fake().pose(worker, Pose::Working);
        advance_until(&mut ui, step, "the worker at work", working);
        ui.fake().finish(worker);
        advance_until(&mut ui, step, "the worker's report", |ui| !working(ui));
    }
    ui.fake().set_mark("o-a", &NewSessionMark::Done);
    // A new title on the lead lets us wait for the next list.
    ui.fake().retitle("lead-a", "Ship the sidebar, reported");
    ui.fake().pose("w-b", Pose::Working);
    ui.fake().say_sessions_changed();
    advance_until(&mut ui, step, "the list after the reports", |ui| {
        ui.label("session-local-lead-a-title").as_deref() == Some("Ship the sidebar, reported")
    });
    ui.shot("after-reports");
    assert!(above(&mut ui, "lead-b", "lead-a"), "lead A stays put");

    // Lead A's own turn: it moves up, Done, once that ends.
    ui.fake().pose("lead-a", Pose::Working);
    advance_until(&mut ui, step, "lead A at work", |ui| {
        ui.label("session-local-lead-a-status").as_deref() == Some("Working")
    });
    ui.fake().finish("lead-a");
    advance_until(&mut ui, step, "lead A over lead B", |ui| {
        above(ui, "lead-a", "lead-b")
    });

    // Its next turn doesn't sink it: the list dates its last one newest.
    ui.fake().retitle("lead-a", "Ship the sidebar, done");
    ui.fake().say_sessions_changed();
    advance_until(&mut ui, step, "the list after its turn", |ui| {
        ui.label("session-local-lead-a-title").as_deref() == Some("Ship the sidebar, done")
    });
    ui.fake().retitle("lead-a", "Ship the sidebar, again");
    ui.fake().pose("lead-a", Pose::Working);
    advance_until(&mut ui, step, "lead A at work again", |ui| {
        ui.label("session-local-lead-a-title").as_deref() == Some("Ship the sidebar, again")
            && ui.label("session-local-lead-a-status").as_deref() == Some("Working")
    });
    assert!(above(&mut ui, "lead-a", "lead-b"), "lead A stays on top");

    // A question under lead B that waits on the person moves it back up.
    ui.fake().pose("w-b", Pose::Question("Group by provider?"));
    advance_until(&mut ui, step, "lead B over lead A", |ui| {
        above(ui, "lead-b", "lead-a")
    });
    ui.shot("question");
}
