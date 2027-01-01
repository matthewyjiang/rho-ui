//! A session's ended background work, as the daemon keeps it: what ended
//! while the app wasn't following the session shows once it attaches.

use rho_ui_core::fake_daemon::{AWAY_PROCESS, LOST_PROCESS};

use super::*;

/// A session whose background work started and ended while the app
/// followed nothing shows that work once it attaches, newest first: a
/// process that ran as the daemon stopped as ended, how unknown. A daemon
/// that no longer keeps older ended work says so under the list, in the
/// panel's Background tab, which the ⋯ menu
/// offers while the session has ended work, nothing running.
#[test]
fn work_that_ended_while_away_shows_once_the_session_attaches() {
    let mut ui = Harness::start("ended-away", Script::default());
    let s1 = SessionId::from("s1");
    ui.fake().ended_while_away(&s1, 3);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("s1 attached", |session| {
        session.id() == &s1 && !session.is_replaying()
    });

    let session = ui.session();
    let ended: Vec<_> = session
        .ended_background()
        .iter()
        .map(|work| (work.title(), work.status(), work.exit_code()))
        .collect();
    assert_eq!(
        ended,
        [
            (AWAY_PROCESS, BackgroundStatus::Completed, Some(0)),
            (LOST_PROCESS, BackgroundStatus::Ended, None)
        ],
        "the daemon's ended work, in the order it ended"
    );
    assert_eq!(session.ended_background_dropped(), 3);

    // With nothing running, the ⋯ menu still offers Background work, with
    // no count, and it opens the ended work in the panel.
    ui.toggle_panel_key();
    ui.click("session-menu");
    ui.wait_until("the ⋯ menu", |window, _, _| {
        !menu_labels(window).is_empty()
    });
    ui.shot("menu");
    ui.act(|window, _| {
        let labels = menu_labels(window);
        assert!(labels.contains(&"Background work".to_owned()), "{labels:?}");
    });
    click_menu_item(&mut ui, "Background work");
    ui.wait_until("finished work", |window, _, _| {
        is_visible(window, "panel-finished")
    });
    ui.click("panel-finished");
    ui.wait_until("the panel's ended work", |window, _, _| {
        is_visible(window, "panel-ended-1") && is_visible(window, "panel-ended-dropped")
    });
    ui.shot("panel");
}

/// Finishing another job changes the expanded row's index, not the log the
/// user is reading. A failure the agent has not received stays above the fold.
#[test]
fn an_unseen_failure_does_not_replace_the_open_process() {
    let mut ui = Harness::start("background-failed", Script::default());
    ui.open_draft();
    for (index, prompt) in ["background", "service"].into_iter().enumerate() {
        ui.send(prompt);
        ui.wait_for_session("the job", |session| {
            session.state() == &RunState::Idle && session.background().len() == index + 1
        });
    }
    let session = ui.session().id().clone();
    ui.act(|window, _| window.activate_window());
    ui.click_into_panel("background-1");
    ui.wait_until("the service log", |window, _, _| {
        is_visible(window, "process-output")
    });
    ui.fake().finish_background_held(&session, 1);
    ui.wait_for_label("panel-failed-0-error", "Exited 1");
    ui.click("process-command-copy");
    assert_eq!(
        ui.cx
            .update(|cx| cx.read_from_clipboard())
            .and_then(|item| item.text())
            .as_deref(),
        Some("npm run dev")
    );
    assert_eq!(ui.session().ended_background()[0].exit_code(), Some(1));
    ui.shot("unseen");
}
