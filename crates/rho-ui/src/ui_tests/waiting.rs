//! A message that waits to go stays in view, and one that can't go keeps
//! its text: while reconnecting, behind a settings change, once the
//! connection is lost, and in a session that failed to open.

use super::*;

/// A message sent while the machine reconnects shows as waiting. It can be
/// taken back, a second one stays in the box, and it goes once the
/// connection is back.
#[cfg(unix)]
#[test]
fn a_message_sent_while_reconnecting_stays_in_view_until_it_goes() {
    use rho_ui_core::REDIAL_WAIT;

    let (_dir, remote, sshd, mut ui) =
        super::reconnect::open_old_on_box("waiting-reconnect", Script::default());
    sshd.unreachable();
    sshd.cut();
    ui.wait_until("reconnecting", |window, _, _| {
        is_visible(window, "link-notice")
    });
    ui.send("first");
    let row = ui.label("waiting").expect("the message in view");
    assert!(row.ends_with(": first"), "{row}");
    ui.send("second");
    assert_eq!(ui.composer_text(), "second", "only one waits");
    ui.wait_until("the box says why", |window, _, _| {
        is_visible(window, "composer-refusal")
    });
    shots(&mut ui, "reconnecting");
    let machines = ui.app.clone();
    ui.cx.update(|cx| {
        let machines = machines.read(cx).machine_list().clone();
        machines.update(cx, |_, cx| cx.notify());
    });
    ui.frame();
    ui.act(|window, _| {
        assert!(
            is_visible(window, "composer-refusal"),
            "news of a machine leaves it"
        );
    });
    ui.type_in("!");
    ui.wait_until("the changed message not refused", |window, _, _| {
        !is_visible(window, "composer-refusal")
    });

    ui.click("take-back-waiting");
    ui.wait_until("nothing waiting", |window, _, _| {
        !is_visible(window, "waiting") && !is_visible(window, "composer-refusal")
    });
    let back = ui.composer_text();
    assert!(back.contains("first") && back.contains("second"), "{back}");
    ui.act(|window, cx| window.press("enter", cx));
    assert!(ui.label("waiting").is_some(), "it waits again");
    assert_eq!(remote.prompts("old"), 0);
    sshd.reachable();
    ui.poll(
        WAIT,
        "the message to go",
        |ui| {
            ui.cx.advance_clock(REDIAL_WAIT);
            ui.frame();
            remote.prompts("old") == 1 && ui.label("waiting").is_none()
        },
        Harness::labels_seen,
    );
}

/// Opens saved session `old` of a daemon on this machine.
fn open_old(name: &'static str) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_session("the replayed history", |session| !session.is_replaying());
    ui
}

/// With the connection lost, Send is off while the text stays, and the
/// notice's own button brings the session back.
#[test]
fn a_lost_connection_turns_send_off_and_offers_reconnect() {
    let mut ui = open_old("waiting-lost");
    ui.fake().crash();
    ui.wait_until("the way back", |window, _, _| {
        is_usable(window, "link-reconnect")
    });
    ui.send("are you there?");
    ui.act(|window, _| {
        assert!(!is_usable(window, "composer-send"));
        assert!(!is_visible(window, "waiting"), "nothing will send it");
    });
    assert_eq!(ui.composer_text(), "are you there?");
    shots(&mut ui, "lost");
    ui.click("link-reconnect");
    ui.wait_until("following again", |window, _, _| {
        !is_visible(window, "link-notice") && is_usable(window, "composer-send")
    });
    assert_eq!(ui.composer_text(), "are you there?");
    assert_eq!(ui.fake().prompts("old"), 0);

    // A daemon the user stopped is started, as in the sidebar.
    ui.fake().stop();
    ui.wait_until("the stop", |window, _, _| {
        is_visible(window, "start-daemon-local")
    });
    ui.wait_for_label("link-reconnect", "Start");
}

/// A message whose answer was lost with its connection may have run: taken
/// back, it warns of that rather than reading as unsent.
#[cfg(unix)]
#[test]
fn a_message_that_may_have_run_says_so_when_taken_back() {
    let (_dir, remote, sshd, mut ui) =
        super::reconnect::open_old_on_box("waiting-unanswered", Script::default());
    remote.hold(Answers::Prompts);
    ui.send("deploy it");
    ui.wait_until("the prompt with the daemon", |_, _, _| {
        remote.waiting(Answers::Prompts) == 1
    });
    sshd.unreachable();
    sshd.cut();
    ui.wait_until("it waiting", |window, _, _| {
        is_visible(window, "take-back-waiting")
    });
    shots(&mut ui, "unanswered");
    ui.click("take-back-waiting");
    assert_eq!(ui.composer_text(), "deploy it");
    ui.wait_until("the warning", |window, _, _| {
        is_visible(window, "composer-refusal")
    });
}

/// Stopped before the connection went, such a message comes back by
/// itself, with the warning, rather than wait to go again.
#[cfg(unix)]
#[test]
fn a_stopped_message_does_not_wait_for_the_connection() {
    let (_dir, remote, sshd, mut ui) =
        super::reconnect::open_old_on_box("waiting-stopped", Script::default());
    remote.hold(Answers::Prompts);
    ui.send("deploy it");
    ui.wait_until("the prompt with the daemon", |_, _, _| {
        remote.waiting(Answers::Prompts) == 1
    });
    ui.act(|window, cx| window.press("escape", cx));
    sshd.unreachable();
    sshd.cut();
    ui.wait_until("the warning", |window, _, _| {
        is_visible(window, "composer-refusal")
    });
    assert_eq!(ui.composer_text(), "deploy it");
    assert!(ui.label("waiting").is_none(), "nothing waits to go");
}

/// Sent again once reconnected, such a message may be refused as busy, as
/// when the daemon restarted and runs another turn: it comes back with
/// the warning rather than wait to go a second time.
#[cfg(unix)]
#[test]
fn a_message_that_may_have_run_is_not_queued_when_refused_as_busy() {
    use rho_ui_core::{fake_daemon::Pose, REDIAL_WAIT};

    let (_dir, remote, sshd, mut ui) =
        super::reconnect::open_old_on_box("waiting-unanswered-busy", Script::default());
    remote.hold(Answers::Prompts);
    ui.send("deploy it");
    ui.wait_until("the prompt with the daemon", |_, _, _| {
        remote.waiting(Answers::Prompts) == 1
    });
    sshd.unreachable();
    sshd.cut();
    ui.wait_until("it waiting", |window, _, _| {
        is_visible(window, "take-back-waiting")
    });
    remote.pose("old", Pose::Working);
    remote.release(Answers::Prompts);
    sshd.reachable();
    ui.poll(
        WAIT,
        "the message back",
        |ui| {
            ui.cx.advance_clock(REDIAL_WAIT);
            ui.frame();
            ui.composer_text() == "deploy it"
        },
        Harness::labels_seen,
    );
    assert!(ui.composer_refusal().is_some(), "it warns");
    assert_eq!(ui.session().held(), None);
}

/// A message sent behind a settings change the daemon is slow to answer
/// shows as waiting, and goes after it.
#[test]
fn a_message_behind_a_slow_settings_change_shows() {
    let mut ui = open_old("waiting-settings");
    ui.fake().hold(Answers::Configures);
    ui.click("config-panel");
    ui.click("config-reasoning-high");
    ui.wait_for_daemon("the change asked", |fake| {
        fake.waiting(Answers::Configures) == 1
    });
    ui.send("list files");
    ui.poll(
        WAIT,
        "the message in view",
        |ui| {
            ui.cx.advance_clock(Duration::from_millis(500));
            ui.frame();
            ui.label("waiting").is_some()
        },
        Harness::labels_seen,
    );
    assert_eq!(ui.fake().prompts("old"), 0);
    shots(&mut ui, "settings");
    ui.fake().release(Answers::Configures);
    ui.wait_until("it to go", |window, _, _| !is_visible(window, "waiting"));
    ui.wait_for_daemon("its turn", |fake| fake.prompts("old") == 1);
}

/// A session that failed to open offers Retry, and what was typed in it
/// stays through a Retry with no connection until one opens it.
#[test]
fn a_session_that_failed_to_open_keeps_its_text_until_retry_opens_it() {
    let mut ui = Harness::start("waiting-failed-open", Script::default());
    ui.fake().hold(Answers::Attaches);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_daemon("the attach waiting", |fake| {
        fake.waiting(Answers::Attaches) == 1
    });
    ui.type_in("a long message");
    let (target, deleted) = (ui.target.clone(), Rc::new(Cell::new(false)));
    let done = Rc::clone(&deleted);
    ui.cx.update(|cx| {
        cx.spawn(async move |_| {
            let (daemon, _events) = Daemon::connect(target).await.expect("a connection");
            let old = SessionId::from("old");
            daemon.delete_session(&old).await.expect("deleted");
            done.set(true);
        })
        .detach();
    });
    ui.wait_until("it gone", |_, _, _| deleted.get());
    ui.fake().release(Answers::Attaches);
    ui.wait_until("Retry", |window, _, _| is_usable(window, "attach-retry"));
    shots(&mut ui, "failed-open");

    ui.fake().save_session("old", "/work/old".as_ref(), "Back");
    ui.fake().crash();
    ui.wait_until("no connection", |window, _, _| {
        is_visible(window, "retry-local")
    });
    ui.click("attach-retry");
    assert_eq!(ui.composer_text(), "a long message");

    ui.click("retry-local");
    connected(&mut ui, &MachineId::local());
    ui.click("attach-retry");
    ui.wait_for_session("the session", |session| !session.is_replaying());
    assert_eq!(ui.composer_text(), "a long message");
}
