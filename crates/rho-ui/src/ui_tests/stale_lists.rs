//! A daemon that refuses to list its sessions or their jobs, its
//! connection up: the sidebar says each list is stale until it answers. And
//! one slow to list them while its jobs change.

use std::path::Path;

use rho_ui_core::{
    fake_daemon::{Answers, FakeDaemon, Pose, Script, Started},
    JobFeed,
};

use super::{advance_until, is_visible, keep, restore, Harness, Machines};

/// Whether element `id` is in sight.
fn shows(ui: &mut Harness, id: &'static str) -> bool {
    ui.cx
        .update_window(ui.window, |_, window, _| is_visible(window, id))
        .expect("window is open")
}

/// Lists the daemon goes on refusing each show why in the sidebar's footer,
/// the connection staying up, and the warnings clear once it answers. The
/// job feed asks again every [`JobFeed::POLL`]; the sessions are listed
/// again as the jobs change.
#[test]
fn refused_lists_show_stale_until_the_daemon_answers() {
    let script = Script {
        failed_session_lists: usize::MAX,
        failed_job_reads: 1,
        ..Script::default()
    };
    let mut ui = Harness::start("stale-lists", script);
    ui.wait_until("the jobs shown stale", |window, _, _| {
        is_visible(window, "jobs-error-local")
    });
    advance_until(&mut ui, JobFeed::POLL, "the sessions shown stale", |ui| {
        shows(ui, "sessions-error-local")
    });
    ui.shot("stale");

    ui.fake().fail_session_lists(0);
    ui.fake().start_session("s1", "next", "Next", Started::Idle);
    advance_until(&mut ui, JobFeed::POLL, "both lists current", |ui| {
        ui.cx
            .update_window(ui.window, |_, window, _| {
                !is_visible(window, "sessions-error-local")
                    && !is_visible(window, "jobs-error-local")
                    && is_visible(window, "session-local-s1")
            })
            .expect("window is open")
    });
    assert_eq!(ui.fake().hellos(), 1, "the connection stayed up");
    ui.shot("current");
}

/// A session list refused once is read again without a word: at launch the
/// last session still reopens, and later the rows stay as they are.
#[test]
fn a_session_list_refused_once_is_read_again_quietly() {
    let (local, remote) = (restore::machine(), restore::machine());
    let state = restore::saved(&local, &remote);
    remote.fail_session_lists(1);
    let mut ui = restore::launch(&local, &remote, &state);
    advance_until(&mut ui, JobFeed::POLL, "the last session reopened", |ui| {
        assert!(!shows(ui, "sessions-error-box"), "no error");
        let app = ui.app.clone();
        ui.cx.update(|cx| app.read(cx).active_session().is_some())
    });

    remote.fail_session_lists(1);
    remote.save_session("later", Path::new("/w/later"), "Later");
    // Its job has the sessions listed again.
    remote.start_session("old", "child", "Child", Started::Idle);
    advance_until(&mut ui, JobFeed::POLL, "the list read again", |ui| {
        assert!(!shows(ui, "sessions-error-box"), "no error");
        assert!(shows(ui, "session-box-old"), "the row stays");
        let app = ui.app.clone();
        ui.cx.update(|cx| {
            let listed = app.read(cx).listed_sessions(cx);
            listed.iter().any(|(key, _)| key.id.as_str() == "later")
        })
    });
}

/// A list read page by page lands though the jobs change before every
/// page: a lead at rest, which only that list has, holds the workers its
/// orchestrator started, rather than each standing on its own. A change
/// the read came too late for shows once it is read again.
#[test]
fn a_list_lands_while_the_jobs_keep_changing() {
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_lead("lead", Path::new("/w/lead"), "Ship the parser", &[]);
    daemon.start_session("lead", "orch", "Parser", Started::Idle);
    daemon.save_session("plain", Path::new("/w/plain"), "Plain");
    let workers: Vec<String> = (1..=6).map(|n| format!("w{n}")).collect();
    for worker in &workers {
        daemon.start_session("orch", worker, worker, Started::Idle);
    }
    keep(&daemon, &["lead", "plain"]);
    daemon.hold(Answers::SessionLists);
    let mut ui = Harness::open_with(
        "busy-lists",
        daemon.target(),
        Some(daemon),
        Machines::default(),
    );
    ui.wait_until("the jobs followed", |window, _, _| {
        is_visible(window, "new-session")
    });

    // Each round a worker's turn starts or ends, then one page is answered.
    let listed = |ui: &mut Harness| ui.label("session-local-lead").is_some();
    let mut title = String::new();
    let turns = workers.iter().flat_map(|id| [(id, true), (id, false)]);
    for (worker, starts) in turns {
        advance_until(&mut ui, JobFeed::POLL, "a page asked", |ui| {
            ui.fake().waiting(Answers::SessionLists) > 0
        });
        title = format!("Plain, {worker} working: {starts}");
        ui.fake().retitle("plain", &title);
        if starts {
            ui.fake().pose(worker, Pose::Working);
        } else {
            ui.fake().finish(worker);
        }
        let busy = format!("session-local-{worker}-busy");
        advance_until(&mut ui, JobFeed::POLL, "the worker's turn", |ui| {
            ui.label(busy.clone()).is_some() == starts
        });
        let asked = ui.fake().detailed_lists();
        ui.fake().release(Answers::SessionLists);
        ui.fake().hold(Answers::SessionLists);
        advance_until(&mut ui, JobFeed::POLL, "the next page asked", |ui| {
            ui.fake().detailed_lists() > asked
        });
        if listed(&mut ui) {
            break;
        }
    }
    ui.shot("busy");
    assert!(
        listed(&mut ui),
        "the list landed while workers' turns came and went"
    );
    assert_eq!(ui.label("session-local-w1"), None, "under its lead");

    ui.fake().release(Answers::SessionLists);
    ui.wait_for_label("session-local-plain", &title);
}
