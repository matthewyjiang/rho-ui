//! What reaches the user while they are away from the window, on a lead
//! with an orchestrator and two workers: a turn's end they wait on, and a
//! request under the lead, as the lead's.

use rho_ui_core::{
    fake_daemon::{Pose, StreamPart},
    DaemonId, PromptedBy,
};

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

/// Starts a turn of session `id`, and waits for the sidebar to say so.
fn start_a_turn(ui: &mut Harness, id: &str) {
    ui.fake().pose(id, Pose::Working);
    advance_until(ui, STEP, "its turn", |ui| works(ui, id));
}

/// Ends the turn of session `id`, and waits for the sidebar to say so.
fn end_a_turn(ui: &mut Harness, id: &str) {
    ui.fake().finish(id);
    advance_until(ui, STEP, "its turn's end", |ui| !works(ui, id));
}

/// Runs a turn of session `id` from start to end.
fn run_a_turn(ui: &mut Harness, id: &str) {
    start_a_turn(ui, id);
    end_a_turn(ui, id);
}

/// Whether a turn of session `id` runs: as its own card says, or for one
/// under the lead, as the lead's says of them all.
fn works(ui: &mut Harness, id: &str) -> bool {
    let (row, says) = match id {
        "lead" => ("session-local-lead", "Working"),
        "stray" => ("session-local-stray", "Working"),
        _ => ("session-local-lead", "1 working"),
    };
    session_card::facts(ui, row).iter().any(|fact| fact == says)
}

/// How many sessions the title counts, and each notification so far: its
/// title and the row a click on it opens. Once a burst's wait is over.
pub(super) fn told(ui: &mut Harness) -> (usize, Vec<(String, String)>) {
    ui.cx.advance_clock(Duration::from_secs(2));
    ui.frame();
    let count = ui.cx.update(|cx| ui.app.read(cx).attention_count());
    let posted = ui.notifications.borrow();
    let posted = posted
        .iter()
        .map(|posted| (posted.title.to_string(), posted.tag.to_string()));
    (count, posted.collect())
}

/// From a daemon that doesn't say who is behind a turn, a worker's or an
/// orchestrator's finished turn is its starter's to read, so it calls no
/// one; the lead's own does, and so does that of a session whose starter
/// isn't listed, which is in the sidebar itself.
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

/// Once the daemon says who is behind each turn, a turn's end calls when
/// the user waits on it: a worker's they prompted, as its own, and not the
/// lead's that a report woke while a worker works or watches a pull
/// request, until it does neither. The lead's they prompted calls though a report wakes it at once.
#[test]
fn a_turn_calls_who_waits_on_it() {
    let (mut ui, _home) = away_from_a_lead();
    for id in ["lead", "w1"] {
        ui.fake().set_prompted_by(id, PromptedBy::Agent);
    }
    ui.fake().set_prompted_by("w2", PromptedBy::Person);
    let call = |title: &str, id: &str| (title.to_owned(), format!("session-local-{id}"));

    let watch = |ui: &mut Harness, watches: bool| {
        ui.fake().edit_pull_requests(&SessionId::from("w1"), |set| {
            set.linked[0].watched = watches;
        });
    };
    let knows = |ui: &mut Harness, watches: bool| {
        let w1 = SessionKey::local("w1");
        ui.wait_until("what w1 watches", |_, cx, app| {
            app.pull_requests().read(cx).watching().contains(&w1) == watches
        });
    };
    let pr = linked_pr("github.com", 307, "Fix", PullRequestLinkOrigin::Agent);
    ui.fake()
        .edit_pull_requests(&SessionId::from("w1"), |set| set.linked.push(pr));
    start_a_turn(&mut ui, "w1");
    // Learned from the lead's turn, though the window is unfocused.
    watch(&mut ui, true);
    run_a_turn(&mut ui, "lead");
    knows(&mut ui, true);
    assert_eq!(told(&mut ui), (0, vec![]), "w1 will wake the lead");
    end_a_turn(&mut ui, "w1");
    assert_eq!(told(&mut ui), (0, vec![]), "its pull request will wake w1");
    watch(&mut ui, false);
    run_a_turn(&mut ui, "w1");
    knows(&mut ui, false);
    let mut calls = vec![call("Ship the parser", "lead")];
    assert_eq!(told(&mut ui), (1, calls.clone()), "the lead's work is done");

    run_a_turn(&mut ui, "w2");
    calls.push(call("Test the parser", "w2"));
    assert_eq!(told(&mut ui), (1, calls.clone()), "the user prompted w2");

    // The test's clock stands still from the lead's end to its next turn.
    ui.fake().set_prompted_by("lead", PromptedBy::Person);
    start_a_turn(&mut ui, "lead");
    ui.fake().finish("lead");
    ui.wait_until("the lead's turn over", |window, _, _| {
        !says(window, "session-local-lead", "Working")
    });
    ui.fake().set_prompted_by("lead", PromptedBy::Agent);
    ui.fake().pose("lead", Pose::Working);
    ui.wait_until("a report's turn", |window, _, _| {
        says(window, "session-local-lead", "Working")
    });
    calls.push(call("Ship the parser", "lead"));
    assert_eq!(told(&mut ui), (1, calls), "the user prompted the lead");
}

/// The user's turn calls as it ends, Done or Failed, though Rho doesn't
/// count the lead as settled while a session it started works. It calls too
/// if the next turn follows before the lead settles.
#[test]
fn a_turn_calls_though_its_session_is_not_settled() {
    let (mut ui, _home) = away_from_a_lead();
    ui.fake().set_prompted_by("orch", PromptedBy::Agent);
    ui.fake().set_prompted_by("lead", PromptedBy::Person);
    let call = (
        "Ship the parser".to_owned(),
        "session-local-lead".to_owned(),
    );
    let ends = |ui: &mut Harness, status: &str| {
        advance_until(ui, STEP, status, |ui| {
            ui.label("session-local-lead-status").as_deref() == Some(status)
        });
    };
    start_a_turn(&mut ui, "orch");

    start_a_turn(&mut ui, "lead");
    ui.fake().finish("lead");
    ends(&mut ui, "Done");
    let mut calls = vec![call.clone()];
    assert_eq!(told(&mut ui), (1, calls.clone()), "Done");

    start_a_turn(&mut ui, "lead");
    let lead = SessionId::from("lead");
    ui.fake().stream(&lead, StreamPart::Failed);
    ends(&mut ui, "Failed");
    calls.push(call.clone());
    assert_eq!(told(&mut ui), (1, calls.clone()), "Failed");

    // The test's clock stands still from the turn's end to the next.
    start_a_turn(&mut ui, "lead");
    ui.fake().finish("lead");
    ui.wait_until("the turn's end", |window, _, _| {
        says(window, "session-local-lead", "Done")
    });
    ui.fake().set_prompted_by("lead", PromptedBy::Agent);
    ui.fake().pose("lead", Pose::Working);
    ui.wait_until("the next turn", |window, _, _| {
        says(window, "session-local-lead", "Working")
    });
    calls.push(call);
    assert_eq!(told(&mut ui).1, calls, "overtaken");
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
            ui.label("session-local-lead-status")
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
    advance_until(&mut ui, STEP, "w1 at work", |ui| works(ui, "w1"));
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
        ui.label("session-local-lead-status")
            .is_none_or(|label| !label.contains("need"))
    });
    assert_eq!(told(&mut ui), (1, calls.clone()), "still Done, and no news");

    // The test's clock stands still between the two, so both are in one
    // burst, the lead's Done first.
    ui.fake().pose("lead", Pose::Working);
    advance_until(&mut ui, STEP, "the lead's turn", |ui| {
        ui.label("session-local-lead-status").as_deref() == Some("Working")
    });
    ui.fake().finish("lead");
    ui.wait_until("the lead's turn over", |window, _, _| {
        !says(window, "session-local-lead", "Working")
    });
    ui.fake().pose("w2", Pose::Approval("cargo test"));
    ui.wait_until("the approval asked", |window, _, _| {
        label_of(window, "session-local-lead-status")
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
