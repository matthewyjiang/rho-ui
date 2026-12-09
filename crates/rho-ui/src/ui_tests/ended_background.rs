//! A session's ended background work, as the daemon keeps it: what ended
//! while the app wasn't following the session shows once it attaches.

use rho_ui_core::fake_daemon::{AWAY_PROCESS, LOST_PROCESS};

use super::*;

/// A session whose background work started and ended while the app
/// followed nothing shows that work once it attaches, newest first: a
/// process that ran as the daemon stopped as ended, how unknown. A daemon
/// that no longer keeps older ended work says so under the list, in the
/// title bar's ended work and the panel's Background tab.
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

    ui.click("background-history-button");
    ui.act(|window, _| {
        assert!(
            is_visible(window, "background-ended-0") && is_visible(window, "background-ended-1"),
            "both processes are in the ended work"
        );
        assert!(
            is_visible(window, "background-ended-dropped"),
            "the list says older ended work isn't kept"
        );
    });
    ui.shot("history");
    ui.act(|window, cx| window.press("escape", cx));

    // Work the model has had the result of leaves Background work out of
    // the ⋯ menu; a workflow brings it back, and the panel's tab shows the
    // ended work too.
    ui.click("session-menu");
    ui.wait_until("the ⋯ menu", |window, _, _| {
        !menu_labels(window).is_empty()
    });
    ui.act(|window, _| {
        let labels = menu_labels(window);
        assert!(
            !labels
                .iter()
                .any(|label| label.starts_with("Background work")),
            "{labels:?}"
        );
    });
    ui.act(|window, cx| window.press("escape", cx));
    ui.fake().start_workflow(&s1);
    ui.wait_until("the workflow", |window, _, _| {
        is_visible(window, "background-0")
    });
    ui.toggle_panel_key();
    open_from_menu(&mut ui, "Background work · 1 running");
    ui.wait_until("the panel's ended work", |window, _, _| {
        is_visible(window, "panel-ended-1") && is_visible(window, "panel-ended-dropped")
    });
    ui.shot("panel");
}
