//! A message that waits to go stays in view, and one that can't go keeps
//! its text: while reconnecting, behind a settings change, once the
//! connection is lost, and in a session that failed to open.

use rho_ui_core::Prompt;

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
    ui.wait_until("reconnecting", |_, cx, app| {
        super::reconnect::is_down(app, cx)
    });
    ui.send("first");
    assert_eq!(ui.label("unread-0").as_deref(), Some("first"));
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

    ui.click("edit-unread-0");
    ui.wait_until("nothing waiting", |window, _, _| {
        !is_visible(window, "unread-0") && !is_visible(window, "composer-refusal")
    });
    let back = ui.composer_text();
    assert!(back.contains("first") && back.contains("second"), "{back}");
    ui.act(|window, cx| window.press("enter", cx));
    assert!(ui.label("unread-0").is_some(), "it waits again");
    assert_eq!(remote.prompts("old"), 0);
    sshd.reachable();
    ui.poll(
        WAIT,
        "the message to go",
        |ui| {
            ui.cx.advance_clock(REDIAL_WAIT);
            ui.frame();
            remote.prompts("old") == 1 && ui.label("unread-0").is_none()
        },
        Harness::labels_seen,
    );
}

/// Sends `text` with the message before it yet to be answered, unlike
/// [`Harness::send`], and checks that it leaves the box to wait.
fn send_behind(ui: &mut Harness, text: &str) {
    ui.type_in(text);
    ui.act(|window, cx| window.press("enter", cx));
    assert_eq!(ui.composer_text(), "", "it left the box");
    assert!(ui.session().held().is_some(), "it waits");
}

/// Messages sent before the daemon answered the last one wait together,
/// in view meanwhile, then steer the turn it began, as
/// they would have sent then. A side question can't wait, and stays.
#[test]
fn messages_behind_an_unanswered_one_join_its_turn_once_it_is_answered() {
    let mut ui = open_old("waiting-behind");
    ui.fake().hold(Answers::PromptAnswers);
    ui.send("list files");
    ui.wait_for_session("its turn", |session| session.state().is_busy());
    send_behind(&mut ui, "and sort them");
    send_behind(&mut ui, "by size");
    assert!(ui.label("unread-0").is_some(), "in view at once");
    ui.type_in("/side why?");
    ui.act(|window, cx| window.press("enter", cx));
    ui.act(|window, _| assert!(is_visible(window, "composer-refusal")));
    shots(&mut ui, "behind");
    assert_eq!(ui.fake().steers("old"), []);

    ui.fake().release(Answers::PromptAnswers);
    ui.wait_for_daemon("the steer", |fake| {
        fake.steers("old") == [Prompt::from("and sort them\nby size")]
    });
    assert_eq!(ui.fake().prompts("old"), 1);
    assert_eq!(ui.composer_text(), "/side why?");
}

/// The last message's turn can end before its answer comes. No later turn
/// ends for the message behind it, which goes as a prompt of its own.
#[test]
fn a_message_behind_one_whose_turn_already_ended_goes_as_a_prompt() {
    let mut ui = open_old("waiting-behind-ended");
    ui.fake().hold(Answers::PromptAnswers);
    ui.send("report");
    ui.wait_until("its turn's end", |_, cx, app| {
        app.active_session().is_some_and(|view| {
            let session = view.read(cx).session();
            session.ended_turn().is_some() && !session.state().is_busy()
        })
    });
    send_behind(&mut ui, "list files");
    ui.fake().release(Answers::PromptAnswers);
    ui.wait_for_daemon("the second prompt", |fake| fake.prompts("old") == 2);
}

/// A message the daemon refuses brings back the one behind it: both in the
/// order they were sent, above what was typed since.
#[test]
fn a_refused_message_brings_back_the_one_behind_it() {
    let mut ui = open_old("waiting-behind-refused");
    ui.fake().hold(Answers::Prompts);
    ui.send("fail");
    ui.wait_for_daemon("the prompt", |fake| fake.waiting(Answers::Prompts) == 1);
    ui.type_in("then this");
    ui.click("composer-send");
    assert_eq!(ui.composer_text(), "");
    assert_eq!(ui.session().held().map(Prompt::text), Some("then this"));
    ui.type_in("typed since");
    ui.fake().release(Answers::Prompts);
    ui.wait_until("the refusal", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| !view.read(cx).awaits_answer())
    });
    assert_eq!(ui.composer_text(), "fail\nthen this\n\ntyped since");
    assert_eq!(ui.session().held(), None);
}

/// With the link dropped before the last message is confirmed, the one
/// behind it waits too, and goes once, after the daemon says that it had
/// the first.
#[cfg(unix)]
#[test]
fn nothing_goes_twice_when_the_link_drops_with_a_message_behind() {
    use rho_ui_core::REDIAL_WAIT;

    let (_dir, remote, sshd, mut ui) =
        super::reconnect::open_old_on_box("waiting-behind-dropped", Script::default());
    remote.hold(Answers::PromptAnswers);
    ui.send("list files");
    ui.wait_for_session("its turn", |session| session.state().is_busy());
    send_behind(&mut ui, "and sort them");
    sshd.unreachable();
    sshd.cut();
    ui.wait_until("the link down", |_, cx, app| {
        super::reconnect::is_down(app, cx)
    });
    ui.settle();
    assert_eq!(
        super::unread::places(&mut ui, "list files").len(),
        1,
        "it shows once"
    );
    assert!(ui.session().held().is_some(), "the second waits behind it");
    remote.release(Answers::PromptAnswers);
    assert_eq!(remote.steers("old"), []);
    sshd.reachable();
    ui.poll(
        WAIT,
        "the second to go",
        |ui| {
            ui.cx.advance_clock(REDIAL_WAIT);
            ui.frame();
            !remote.steers("old").is_empty()
        },
        Harness::labels_seen,
    );
    assert_eq!(remote.steers("old"), [Prompt::from("and sort them")]);
    assert_eq!(remote.prompts("old"), 1);
    assert_eq!(ui.composer_text(), "");
    assert_eq!(
        super::unread::places(&mut ui, "list files").len(),
        1,
        "it shows once"
    );
}

/// A message rho has not answered shows once as its link stalls, though the
/// request is still open.
#[cfg(unix)]
#[test]
fn an_unanswered_message_shows_once_as_its_link_stalls() {
    let (_dir, remote, sshd, mut ui) =
        super::reconnect::open_old_on_box("waiting-stalled", Script::default());
    remote.hold(Answers::Prompts);
    ui.send("list files");
    sshd.unreachable();
    sshd.seem_stalled();
    ui.wait_until("the stall", |_, cx, app| super::reconnect::is_down(app, cx));
    ui.settle();
    assert_eq!(super::unread::places(&mut ui, "list files").len(), 1);
}

/// The last message can be answered while its link still counts as
/// stalled. The one behind it then waits for the link too: a steer has no
/// key, so one lost with the link could not go again without the risk of
/// going twice.
#[cfg(unix)]
#[test]
fn a_message_behind_one_answered_during_a_stall_goes_once() {
    use rho_ui_core::REDIAL_WAIT;

    let (_dir, remote, sshd, mut ui) =
        super::reconnect::open_old_on_box("waiting-behind-stalled", Script::default());
    remote.hold(Answers::PromptAnswers);
    ui.send("list files");
    ui.wait_until("its turn's question", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    send_behind(&mut ui, "and sort them");
    sshd.unreachable();
    sshd.seem_stalled();
    ui.wait_until("the stall", |_, cx, app| super::reconnect::is_down(app, cx));
    remote.release(Answers::PromptAnswers);
    // Held behind the first, it could be removed too.
    ui.wait_until("the second waiting for the link", |window, _, _| {
        is_visible(window, "edit-unread-0") && !is_visible(window, "remove-unread-0")
    });
    assert!(ui.session().held().is_none(), "the first was answered");

    sshd.cut();
    sshd.reachable();
    ui.poll(
        WAIT,
        "the second queued for the turn",
        |ui| {
            ui.cx.advance_clock(REDIAL_WAIT);
            ui.frame();
            ui.session().queue().messages.len() == 1
        },
        Harness::labels_seen,
    );
    assert_eq!(remote.steers("old"), []);
    ui.click("approval-allow-once");
    ui.wait_for_daemon("the second's turn", |_| remote.prompts("old") == 2);
    ui.wait_for_session("it in the transcript", |session| {
        sent(session, "and sort them") == 1
    });
    assert_eq!(sent(&ui.session(), "list files"), 1);
    assert_eq!(ui.composer_text(), "");
}

/// Waits until the app knows that the link is down and offers back the
/// message whose answer went with it. The button alone says neither: the
/// message behind that one has the same button while the link is up.
#[cfg(unix)]
fn wait_until_unanswered(ui: &mut Harness) {
    ui.wait_until("the unanswered message back", |window, cx, app| {
        super::reconnect::is_down(app, cx) && is_visible(window, "edit-unread-0")
    });
}

/// How many times the transcript has the message `text`.
#[cfg(unix)]
fn sent(session: &Session, text: &str) -> usize {
    (session.entries().iter())
        .filter(|entry| matches!(entry, Entry::User(user) if user.text() == text))
        .count()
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
        assert!(!is_visible(window, "unread-0"), "nothing will send it");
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
    send_behind(&mut ui, "then tell me");
    sshd.unreachable();
    sshd.cut();
    wait_until_unanswered(&mut ui);
    shots(&mut ui, "unanswered");
    ui.click("edit-unread-0");
    assert_eq!(ui.composer_text(), "deploy it\nthen tell me");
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
    send_behind(&mut ui, "then tell me");
    ui.act(|window, cx| window.press("escape", cx));
    assert_eq!(ui.composer_text(), "then tell me", "the stop returns it");
    sshd.unreachable();
    sshd.cut();
    ui.wait_until("the warning", |window, _, _| {
        is_visible(window, "composer-refusal")
    });
    assert_eq!(ui.composer_text(), "deploy it\n\nthen tell me");
    assert!(ui.label("unread-0").is_none(), "nothing waits to go");
}

/// Sent again once reconnected, such a message may be refused as busy, as
/// when the daemon restarted and runs another turn: it comes back with
/// the warning rather than wait to go a second time, as this daemon is from
/// before Rho kept such messages. The message sent behind it comes back
/// after it, above what was typed since.
#[cfg(unix)]
#[test]
fn neither_a_message_that_may_have_run_nor_the_one_behind_it_goes_by_itself() {
    use rho_ui_core::{fake_daemon::Pose, REDIAL_WAIT};

    let (_dir, remote, sshd, mut ui) =
        super::reconnect::open_old_on_box("waiting-unanswered-busy", Script::default());
    remote.keep_no_queue();
    remote.hold(Answers::Prompts);
    ui.send("deploy it");
    ui.wait_until("the prompt with the daemon", |_, _, _| {
        remote.waiting(Answers::Prompts) == 1
    });
    send_behind(&mut ui, "then tell me");
    ui.type_in("typed since");
    sshd.unreachable();
    sshd.cut();
    wait_until_unanswered(&mut ui);
    remote.pose("old", Pose::Working);
    remote.release(Answers::Prompts);
    sshd.reachable();
    ui.poll(
        WAIT,
        "the message back",
        |ui| {
            ui.cx.advance_clock(REDIAL_WAIT);
            ui.frame();
            ui.composer_text() == "deploy it\nthen tell me\n\ntyped since"
        },
        Harness::labels_seen,
    );
    assert!(ui.composer_refusal().is_some(), "it warns");
    assert_eq!(ui.session().held(), None);
    assert_eq!(remote.prompts("old"), 0);
    assert_eq!(remote.steers("old"), []);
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
            ui.label("unread-0").is_some()
        },
        Harness::labels_seen,
    );
    assert_eq!(ui.fake().prompts("old"), 0);
    shots(&mut ui, "settings");
    ui.fake().release(Answers::Configures);
    ui.wait_until("it to go", |window, _, _| !is_visible(window, "unread-0"));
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
