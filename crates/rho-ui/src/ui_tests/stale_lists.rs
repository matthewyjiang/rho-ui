//! A daemon that refuses to list its sessions or their jobs, its
//! connection up: the sidebar says each list is stale until it answers. And
//! one slow to list them while its jobs change.

use std::path::Path;

use rho_ui_core::{
    fake_daemon::{Answers, FakeDaemon, Pose, Script, Started},
    JobFeed,
};

use super::{advance_until, is_visible, keep, Harness, Machines};

/// Refused lists each show why in the sidebar's footer, the connection
/// staying up. The job feed asks again every [`JobFeed::POLL`]; once the
/// daemon answers it, its first jobs list the saved sessions again, and
/// both warnings clear.
#[test]
fn refused_lists_show_stale_until_the_daemon_answers() {
    let script = Script {
        failed_session_lists: 1,
        failed_job_reads: 1,
        ..Script::default()
    };
    let mut ui = Harness::start("stale-lists", script);
    ui.wait_until("both lists shown stale", |window, _, _| {
        is_visible(window, "sessions-error-local") && is_visible(window, "jobs-error-local")
    });
    ui.shot("stale");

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
