//! Messages that wait in the daemon's queue: listed for every client, kept
//! without one, and what a stop and a turn's end do with them.

use super::*;

fn open_session(ui: &mut Harness, row: &'static str) {
    ui.wait_until("saved sessions", |window, _, _| is_visible(window, row));
    ui.click(row);
    ui.wait_for_session("its history", |session| !session.is_replaying());
}

/// Sends `text` for after the turn, with the key that does.
fn queue(ui: &mut Harness, text: &str, row: &'static str) {
    ui.wait_for_answer();
    ui.type_in(text);
    ui.act(|window, cx| window.press("alt-enter", cx));
    ui.wait_until("it waits", |window, _, _| is_visible(window, row));
    assert_eq!(ui.composer_text(), "", "it left the box");
}

fn asks(ui: &mut Harness) {
    ui.wait_until("the turn's approval", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
}

fn user_messages(session: &Session) -> Vec<String> {
    let users = session.entries().iter().filter_map(|entry| match entry {
        Entry::User(message) => Some(message.text().to_owned()),
        _ => None,
    });
    users.collect()
}

/// Waiting messages outlast the app that sent them, another client's show
/// too, and one taken out to edit doesn't run.
#[test]
fn queued_messages_are_the_sessions_not_the_apps() {
    let mut ui = Harness::start("queue", Script::default());
    open_session(&mut ui, "session-local-s1");
    ui.send("list files");
    asks(&mut ui);
    queue(&mut ui, "then sort them", "unread-0");
    ui.send_from_elsewhere("s1", "and count them", Send::Prompt);
    ui.wait_until("the other client's", |window, _, _| {
        is_visible(window, "unread-1")
    });
    ui.type_in("typed since");
    shots(&mut ui, "waiting");
    scale_window(&mut ui, 100, (390., 844.));
    ui.settle();
    shots(&mut ui, "waiting-phone");
    scale_window(&mut ui, 100, (1200., 800.));
    ui.settle();
    ui.click("edit-unread-0");
    ui.wait_until("it in the box", |window, _, _| {
        !is_visible(window, "unread-1")
    });
    assert_eq!(ui.composer_text(), "then sort them\n\ntyped since");

    let mut ui = ui.reopen("queue-reopened");
    open_session(&mut ui, "session-local-s1");
    ui.wait_until("the other still waiting", |window, _, _| {
        is_visible(window, "unread-0")
    });
    ui.click("approval-allow-once");
    ui.wait_for_session("its turn", |session| {
        user_messages(session).last().map(String::as_str) == Some("and count them")
    });
    assert_eq!(ui.session().queue().messages, []);
    assert_eq!(ui.fake().prompts("s1"), 2);
}

/// Stop starts none of them: the first goes into the empty box, and the
/// rest wait for the next message, which runs before them.
#[test]
fn a_stop_gives_back_the_first_message_and_holds_the_rest() {
    let mut ui = Harness::start("queue-stop", Script::default());
    open_session(&mut ui, "session-local-s1");
    ui.send("list files");
    asks(&mut ui);
    queue(&mut ui, "one", "unread-0");
    queue(&mut ui, "two", "unread-1");
    queue(&mut ui, "three", "unread-2");
    ui.click("remove-unread-1");
    ui.wait_until("the second removed", |window, _, _| {
        !is_visible(window, "unread-2")
    });
    ui.click("composer-stop");
    ui.wait_until("the first in the box", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).composer_text(cx) == "one")
    });
    ui.wait_for_session("the other held", |session| {
        session.queue().held && session.queue().messages.len() == 1
    });
    shots(&mut ui, "held");
    ui.act(|window, cx| window.press("enter", cx));
    asks(&mut ui);
    ui.click("approval-allow-once");
    ui.wait_for_session("the other's turn", |session| {
        session.queue().messages.is_empty() && session.state().is_busy()
    });
    let sent = user_messages(&ui.session());
    assert_eq!(sent[sent.len() - 3..], ["list files", "one", "three"]);
}

/// Send now hands off the running shell, not the rest of its step. The
/// message must stay staged exactly once until the agent reads it.
#[test]
fn send_now_moves_a_shell_without_resending_the_message() {
    let mut ui = Harness::start("send-now", Script::default());
    open_session(&mut ui, "session-local-s1");
    ui.send("stream");
    ui.wait_for_session("the running turn", |session| {
        session.running_turn().is_some()
    });
    ui.send("Wait for the tests");
    ui.wait_for_label("waits-for-0", "Sends after this step");
    ui.act(|window, _| assert!(!is_visible(window, "send-now-0")));
    ui.fake().start_shell("s1");
    ui.wait_until("a command to move", |window, _, _| {
        is_usable(window, "send-now-0")
    });
    for (layout, size) in [("wide", (1200., 800.)), ("narrow", (390., 844.))] {
        scale_window(&mut ui, 100, size);
        shots(&mut ui, layout);
    }
    let line = ui.bounds_of("waits-for-0");
    let button = ui.bounds_of("send-now-0");
    assert!(button.size.height >= px(44.) && button.bottom() > line.bottom());
    history::tap_at(
        &mut ui,
        gpui_kit::point(button.center().x, button.bottom() - px(1.)),
    );
    ui.wait_for_session("only the other tools remain", |session| {
        matches!(&session.queue().messages[..], [message] if message.steer && !message.can_send_now)
    });
    ui.wait_until("the action gone", |window, _, _| {
        !is_visible(window, "send-now-0")
    });
    ui.wait_for_label("waits-for-0", "Sends after this step");
    assert_eq!(ui.bounds_of("waits-for-0").size.height, line.size.height);
    assert_eq!(
        ui.fake().steers("s1"),
        [rho_ui_core::Prompt::from("Wait for the tests")]
    );
}

/// Messages the turn has yet to read outlast the app too. A stop then gives
/// them all back, over what was typed since, and holds the rest.
#[test]
fn unread_steers_come_back_after_a_reopen_and_a_stop() {
    let mut ui = Harness::start("queue-steers", Script::default());
    open_session(&mut ui, "session-local-s1");
    ui.send("stream");
    ui.wait_for_session("its turn", |session| session.running_turn().is_some());
    ui.wait_for_answer();
    ui.type_in("Wait for the tests");
    ui.wait_for_label("composer-send", "Send after this step");
    let at = ui.bounds_of("composer-send").center();
    ui.click("composer-send");
    ui.wait_until("the first", |window, _, _| {
        is_visible(window, "edit-unread-0")
    });
    // The second click of a double-click lands on Stop.
    second_click(&mut ui, at);
    ui.wait_for_answer();
    ui.type_in("then sort them");
    let alt = gpui_kit::Modifiers {
        alt: true,
        ..Default::default()
    };
    ui.act(|window, cx| {
        use gpui_kit::InputEvent as _;
        let held = gpui_kit::ModifiersChangedEvent {
            modifiers: alt,
            ..Default::default()
        };
        window.dispatch_event(held.to_platform_input(), cx);
    });
    ui.wait_for_label("composer-queue", "Send when done");
    ui.act(|window, cx| window.click_with_modifiers("composer-queue", alt, cx));
    ui.wait_for_session("the turn still running with both messages", |session| {
        session.state().is_busy() && session.queue().messages.len() == 2
    });
    ui.send("Wait for the review");
    ui.wait_until("all three", |window, _, _| {
        is_visible(window, "edit-unread-2")
    });
    ui.wait_for_answer();

    let mut ui = ui.reopen("queue-steers-reopened");
    open_session(&mut ui, "session-local-s1");
    ui.wait_until("all three still there", |window, _, _| {
        is_visible(window, "edit-unread-2")
    });
    shots(&mut ui, "waiting");
    ui.type_in("typed since");
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("both in the box", |_, cx, app| {
        app.active_session().is_some_and(|view| {
            view.read(cx).composer_text(cx)
                == "Wait for the tests\nWait for the review\n\ntyped since"
        })
    });
    ui.wait_for_session("the other held", |session| {
        let queue = session.queue();
        let texts: Vec<_> = (queue.messages.iter())
            .map(|message| message.text.as_str())
            .collect();
        queue.held && texts == ["then sort them"]
    });
    shots(&mut ui, "stopped");
}

/// A steer the turn completed without reading is still sent, by a Rho that
/// keeps none.
#[test]
fn a_steer_a_completed_turn_never_read_runs_after_it() {
    let mut ui = Harness::start_before_kept_steers(
        "queue-steer",
        Script {
            tui_job: TuiJob::Running,
            ..Script::default()
        },
        &[],
    );
    open_session(&mut ui, "session-local-tui-1");
    ui.wait_for_session("its turn", |session| session.running_turn().is_some());
    ui.send("wait");
    ui.wait_until("the steer", |window, _, _| {
        is_visible(window, "edit-unread-0")
    });
    ui.fake().finish(TUI_SESSION);
    ui.wait_for_daemon("its own turn", |fake| fake.prompts(TUI_SESSION) == 1);
    assert_eq!(ui.composer_text(), "");
}

/// A message sent behind a model switch waits here only until the turn
/// ends: the queue's next turn may run before the switch, and leaves it
/// neither held up nor the app's alone.
#[test]
fn a_message_behind_a_switch_joins_the_queue_at_the_turns_end() {
    let mut ui = Harness::start("queue-switch", Script::default());
    ui.fake().add_models("fake", &[FIVE_LEVELS]);
    open_session(&mut ui, "session-local-s1");
    ui.send("list files");
    asks(&mut ui);
    queue(&mut ui, "one", "unread-0");
    ui.click("config-panel");
    ui.wait_until("the model", |window, _, _| {
        is_usable(window, "model-fake/five-levels")
    });
    ui.click("model-fake/five-levels");
    confirm_switch(&mut ui);
    ui.wait_until("the switch waiting", |window, _, _| {
        is_usable(window, "config-queued")
    });
    queue(&mut ui, "two", "unread-0");
    ui.fake().hold(Answers::Configures);
    ui.click("approval-allow-once");
    ui.wait_for_session("it queued behind the first", |session| {
        let waiting: Vec<_> = (session.queue().messages.iter())
            .map(|message| message.text.as_str())
            .collect();
        session.state().is_busy() && waiting == ["two"]
    });
    ui.fake().release(Answers::Configures);
}

/// Rho would run a steer the turn never read next, before a model switch that
/// still waits here for the turn's end. So the app keeps that one, and sends
/// it once the switch is made.
#[test]
fn an_unread_steer_does_not_overtake_a_switch() {
    let mut ui = Harness::start("queue-steer-switch", Script::default());
    ui.fake().add_models("fake", &[FIVE_LEVELS]);
    open_session(&mut ui, "session-local-s1");
    ui.send("stream");
    ui.wait_for_session("its turn", |session| session.running_turn().is_some());
    ui.click("config-panel");
    ui.wait_until("the model", |window, _, _| {
        is_usable(window, "model-fake/five-levels")
    });
    ui.click("model-fake/five-levels");
    confirm_switch(&mut ui);
    ui.wait_until("the switch waiting", |window, _, _| {
        is_usable(window, "config-queued")
    });
    ui.send("Wait for the tests");
    ui.wait_until("the steer", |window, _, _| {
        is_visible(window, "edit-unread-0")
    });
    ui.fake().hold(Answers::Configures);
    let done = rho_ui_core::fake_daemon::StreamPart::Done("Sorted.");
    ui.fake().stream(&SessionId::from("s1"), done);
    ui.wait_for_daemon("the switch", |fake| fake.waiting(Answers::Configures) == 1);
    assert_eq!(ui.fake().prompts("s1"), 1, "the steer waits for it");
    ui.fake().release(Answers::Configures);
    ui.wait_for_daemon("the steer's turn", |fake| fake.prompts("s1") == 2);
}
