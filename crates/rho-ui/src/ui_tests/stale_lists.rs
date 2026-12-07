//! A daemon that refuses to list its sessions or their jobs, its
//! connection up: the sidebar says each list is stale until it answers.

use rho_ui_core::{fake_daemon::Script, JobFeed};

use super::{advance_until, is_visible, Harness};

/// Refused lists each show why in the sidebar's footer, the connection
/// staying up, and asking again every [`JobFeed::POLL`] clears both once
/// the daemon answers: the jobs, then the saved sessions, which a change
/// in the jobs lists again.
#[test]
fn refused_lists_show_stale_until_the_daemon_answers() {
    let script = Script {
        failed_session_lists: 1,
        failed_job_reads: 2,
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
