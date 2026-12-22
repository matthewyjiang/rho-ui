//! What reaches the user while they are away from the window, on a lead
//! with an orchestrator and two workers: only the lead calls, for itself
//! and for a request under it.

use rho_ui_core::{fake_daemon::Pose, DaemonId};

use super::*;

const STEP: Duration = Duration::from_secs(1);

/// Lead "lead", over orchestrator "orch" and its workers "w1" and "w2",
/// and "stray", whose starter isn't listed, with the focus in another
/// window.
fn away_from_a_lead() -> (Harness, tempfile::TempDir) {
    let home = tempfile::tempdir().expect("a rho home");
    let folder = home.path().join("leads").join("lead");
    std::fs::create_dir_all(&folder).expect("the lead's folder");
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_lead("lead", &folder, "Ship the parser", &[]);
    daemon.start_session("lead", "orch", "Parser", Started::Idle);
    daemon.set_agent("orch", "orchestrator");
    daemon.start_session("orch", "w1", "Write the parser", Started::Idle);
    daemon.start_session("orch", "w2", "Test the parser", Started::Idle);
    let elsewhere = DaemonId::new("00000000-0000-4000-8000-000000000002").expect("a UUID");
    daemon.start_from(
        (&elsewhere, "gone"),
        "stray",
        "Fix the lexer",
        Started::Idle,
    );
    keep(&daemon, &["s1", "stray"]);
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("main-sessions", daemon.target(), Some(daemon), machines);
    ui.wait_until("the lead", |window, _, _| {
        is_visible(window, "session-local-lead")
    });
    ui.blur();
    (ui, home)
}

/// Runs a turn of session `id` from start to end, as its own row or
/// the lead's says.
fn run_a_turn(ui: &mut Harness, id: &str) {
    let busy = format!("session-local-{id}-busy");
    let working = |ui: &mut Harness| {
        ui.label(busy.clone()).is_some()
            || ui
                .label("session-local-lead-activity")
                .is_some_and(|says| says.contains("working"))
    };
    ui.fake().pose(id, Pose::Working);
    advance_until(ui, STEP, "its turn", working);
    ui.fake().finish(id);
    advance_until(ui, STEP, "its turn's end", |ui| !working(ui));
}

/// How many sessions the title counts, and each notification so far: its
/// title and the row a click on it opens. Once a burst's wait is over.
fn told(ui: &mut Harness) -> (usize, Vec<(String, String)>) {
    ui.cx.advance_clock(Duration::from_secs(2));
    ui.frame();
    let count = ui.cx.update(|cx| ui.app.read(cx).attention_count());
    let posted = ui.notifications.borrow();
    let posted = posted
        .iter()
        .map(|posted| (posted.title.to_string(), posted.tag.to_string()));
    (count, posted.collect())
}

/// A worker's or an orchestrator's finished turn is its starter's to read,
/// so it calls no one; the lead's own does, and so does that of a session
/// whose starter isn't listed, which is in the sidebar itself.
#[test]
fn only_a_main_sessions_finished_turn_calls() {
    let (mut ui, _home) = away_from_a_lead();
    run_a_turn(&mut ui, "w1");
    run_a_turn(&mut ui, "orch");
    assert_eq!(told(&mut ui), (0, vec![]), "its agents finished");
    run_a_turn(&mut ui, "lead");
    let lead = (
        "Ship the parser".to_owned(),
        "session-local-lead".to_owned(),
    );
    assert_eq!(told(&mut ui), (1, vec![lead.clone()]), "the lead finished");
    run_a_turn(&mut ui, "stray");
    let stray = ("Fix the lexer".to_owned(), "session-local-stray".to_owned());
    assert_eq!(told(&mut ui), (2, vec![lead, stray]), "the stray finished");
}

/// A request under a lead that only the user can answer calls once, as the
/// lead's, and a click opens the session that asks. A question its starter
/// holds waits until it passes to the user. The lead counts once, however
/// many of its sessions ask and though it is Done itself, and answering
/// them doesn't call it Done again. When it ends a turn as one of them
/// asks, one notification says so, and opens the one that asks.
#[test]
fn a_request_under_a_main_session_calls_as_that_session() {
    let (mut ui, _home) = away_from_a_lead();
    let needs = |ui: &mut Harness, says: &str| {
        advance_until(ui, STEP, says, |ui| {
            ui.label("session-local-lead-activity")
                .is_some_and(|label| label.starts_with(says))
        });
    };
    let call = |opens: &str| {
        let row = format!("session-local-{opens}");
        ("Ship the parser".to_owned(), row)
    };
    run_a_turn(&mut ui, "lead");
    let mut calls = vec![call("lead")];
    assert_eq!(told(&mut ui), (1, calls.clone()), "the lead is Done");

    ui.fake().pose("w1", Pose::AsksStarter("Which grammar?"));
    needs(&mut ui, "1 working");
    assert_eq!(told(&mut ui), (1, calls.clone()), "its starter's to answer");
    ui.fake().move_question("w1", None);
    needs(&mut ui, "1 needs you");
    calls.push(call("w1"));
    assert_eq!(told(&mut ui), (1, calls.clone()), "now the user's");

    ui.fake().pose("w2", Pose::Approval("cargo test"));
    needs(&mut ui, "2 need you");
    calls.push(call("w2"));
    assert_eq!(told(&mut ui), (1, calls.clone()), "a later request");

    ui.fake().finish("w1");
    needs(&mut ui, "1 needs you");
    ui.fake().finish("w2");
    advance_until(&mut ui, STEP, "nothing asked", |ui| {
        ui.label("session-local-lead-activity")
            .is_none_or(|label| !label.contains("need"))
    });
    assert_eq!(told(&mut ui), (1, calls.clone()), "still Done, and no news");

    // The test's clock stands still between the two, so both are in one
    // burst, the lead's Done first.
    ui.fake().pose("lead", Pose::Working);
    advance_until(&mut ui, STEP, "the lead's turn", |ui| {
        ui.label("session-local-lead-busy").is_some()
    });
    ui.fake().finish("lead");
    ui.wait_until("the lead's turn over", |window, _, _| {
        !is_visible(window, "session-local-lead-busy")
    });
    ui.fake().pose("w2", Pose::Approval("cargo test"));
    ui.wait_until("the approval asked", |window, _, _| {
        label_of(window, "session-local-lead-activity")
            .is_some_and(|label| label.starts_with("1 needs you"))
    });
    calls.push(call("w2"));
    assert_eq!(told(&mut ui), (1, calls), "one of the family");
    let app = ui.app.clone();
    ui.act(|window, cx| {
        app.update(cx, |app, cx| {
            app.notification_clicked("session-local-w2", window, cx);
        });
    });
    ui.wait_for_session("the worker that asks", |session| {
        session.id().as_str() == "w2" && session.waits_on_person()
    });
}
