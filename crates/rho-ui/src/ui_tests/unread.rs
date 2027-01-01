//! Messages the conversation doesn't have yet: at its end from the moment
//! they are sent, and where they were once it has them.

use rho_ui_core::{fake_daemon::StreamPart, Origin};

use super::*;

const LONG: &str = "Wait for the tests before you push, and keep the old API: other crates \
                    still call it, and they move over one release later.\n\n\
                    1. Run `cargo test`\n2. Push";

fn open_session(ui: &mut Harness) {
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("its history", |session| !session.is_replaying());
}

/// Where the messages that read `text` are drawn in this frame, on their way
/// or in the conversation.
pub(super) fn places(ui: &mut Harness, text: &str) -> Vec<Bounds<Pixels>> {
    let session = ui.session();
    let mut ids: Vec<String> = (session.entries().iter().enumerate())
        .filter(|(_, entry)| matches!(entry, Entry::User(message) if message.text() == text))
        .map(|(ix, _)| ui.entry_id("user", ix).to_string())
        .collect();
    ids.push("going-text".to_owned());
    ids.extend((0..4).map(|n| format!("unread-{n}-text")));
    ui.cx
        .update_window(ui.window, |_, window, _| {
            let found = ids.into_iter().filter_map(|id| {
                let text_id = SharedString::from(id.clone());
                let shown = window.try_find(text_id)?;
                let row = SharedString::from(id.trim_end_matches("-text").to_owned());
                let on_its_way = id.ends_with("-text");
                let reads = !on_its_way || label_of(window, row).as_deref() == Some(text);
                reads.then(|| shown.bounds())
            });
            found.collect()
        })
        .expect("window is open")
}

/// Draws frames until the conversation has `text`, and a while longer: in
/// each, the message is drawn once, and at `place` if that is given.
fn joins(ui: &mut Harness, text: &str, place: Option<Bounds<Pixels>>) {
    let mut after = 0;
    ui.poll(
        WAIT,
        "the message in the conversation",
        |ui| {
            ui.frame();
            let now = places(ui, text);
            assert_eq!(now.len(), 1, "{text:?} went or doubled: {now:?}");
            assert_eq!(now[0], place.unwrap_or(now[0]), "{text:?} moved");
            let has = user_texts(&ui.session()).iter().any(|said| said == text);
            if has {
                after += 1;
                ui.cx.advance_clock(Duration::from_millis(100));
            }
            after > 10
        },
        Harness::labels_seen,
    );
}

fn user_texts(session: &Session) -> Vec<String> {
    let users = session.entries().iter().filter_map(|entry| match entry {
        Entry::User(message) => Some(message.text().to_owned()),
        _ => None,
    });
    users.collect()
}

/// A message shows before Rho answers, and stays where it is as it joins the
/// conversation: a prompt, a steer the agent reads after some work, whose
/// steps stay open, and on a phone too, whether Rho keeps the steer or the
/// app does. A queued one shows all along.
#[test]
fn a_message_joins_the_conversation_where_it_showed() {
    type Start = fn(&'static str, Script, &[&str]) -> Harness;
    let runs: [(&str, (f32, f32), Start); 2] = [
        ("unread", (1200., 800.), Harness::start_with),
        (
            "unread-phone",
            (390., 844.),
            Harness::start_before_kept_steers,
        ),
    ];
    for (name, size, start) in runs {
        let mut ui = start(name, Script::default(), &["s1", "old"]);
        open_session(&mut ui);
        scale_window(&mut ui, 100, size);
        ui.settle();
        ui.fake().hold(Answers::Prompts);
        ui.send("stream");
        let start = places(&mut ui, "stream");
        assert_eq!(start.len(), 1, "it shows at once");
        ui.halfway();
        let moving = places(&mut ui, "stream")[0];
        assert!(moving.left() > start[0].left() && moving.top() < start[0].top());
        ui.fake().release(Answers::Prompts);
        ui.wait_for_session("the echo", |s| {
            user_texts(s).iter().any(|said| said == "stream")
        });
        assert_eq!(
            places(&mut ui, "stream"),
            [moving],
            "the echo must not restart the flight"
        );
        ui.settle();
        assert!(places(&mut ui, "stream")[0].top() < moving.top());

        let id = SessionId::from("s1");
        ui.fake()
            .stream(&id, StreamPart::Reply("I'll read the parser first."));
        ui.fake().stream(&id, StreamPart::Read);
        ui.settle();
        ui.send(LONG);
        ui.type_in("Then open a pull request.");
        ui.act(|window, cx| window.press("alt-enter", cx));
        ui.wait_until("both waiting", |window, _, _| {
            is_visible(window, "edit-unread-0") && is_visible(window, "edit-unread-1")
        });
        ui.settle();
        shots(&mut ui, "waiting");
        let place = places(&mut ui, LONG);
        ui.fake().read_steer("s1", LONG);
        joins(&mut ui, LONG, Some(place[0]));
        shots(&mut ui, "read");

        // What the turn says last comes above it.
        ui.fake().stream(&id, StreamPart::Done("The API stays."));
        joins(&mut ui, "Then open a pull request.", None);
    }
}

/// A steer read while what was said with another session covers the
/// transcript leaves the steps above it, that session's line among them, and
/// itself where they were. So does the next message to a session.
#[test]
fn a_steer_read_under_a_conversation_moves_nothing() {
    let mut ui = Harness::start("unread-covered", Script::default());
    open_session(&mut ui);
    ui.cx.update(|cx| cx.set_reduce_motion(true));
    ui.send("stream");
    let at_send = places(&mut ui, "stream");
    ui.wait_for_session("its turn", |session| session.running_turn().is_some());
    ui.settle();
    assert_eq!(
        places(&mut ui, "stream"),
        at_send,
        "reduced motion lands at once"
    );
    ui.cx.update(|cx| cx.set_reduce_motion(false));
    let id = SessionId::from("s1");
    for part in [
        StreamPart::Reply("I'll ask about the parser."),
        StreamPart::Read,
        StreamPart::Tell(("w1", "Port the parser"), "Is the old API gone?"),
    ] {
        ui.fake().stream(&id, part);
    }
    ui.wait_for_session("the message", |session| session.entries().len() == 4);
    ui.send(LONG);
    ui.type_in("Then open a pull request.");
    ui.act(|window, cx| window.press("alt-enter", cx));
    ui.wait_until("both waiting", |window, _, _| {
        is_visible(window, "edit-unread-0") && is_visible(window, "edit-unread-1")
    });
    ui.settle();
    let (step, line) = (ui.entry_id("step", 2), ui.entry_id("messaged", 3));
    let stand = |ui: &mut Harness| {
        ui.settle();
        let steer = places(ui, LONG);
        (
            steer,
            ui.bounds_of(step.clone()),
            ui.bounds_of(line.clone()),
        )
    };
    let before = stand(&mut ui);
    assert_eq!(before.0.len(), 1);

    let opens: &'static str = line.to_string().leak();
    ui.click(opens);
    ui.wait_until("the conversation", |window, _, _| {
        is_usable(window, "messages-close")
    });
    ui.fake().read_steer("s1", LONG);
    ui.wait_for_session("the steer read", |session| {
        user_texts(session).iter().any(|said| said == LONG)
    });
    ui.settle();
    assert_eq!(ui.label("live-line"), None, "the live line is under it");
    shots(&mut ui, "over");
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("the transcript", |window, _, _| {
        window.try_find("messages").is_none() && is_visible(window, "edit-unread-0")
    });
    assert_eq!(stand(&mut ui), before);

    let tell = StreamPart::Tell(("w2", "Write the guide"), "The API stays.");
    ui.fake().stream(&id, tell);
    ui.wait_for_session("the next message", |session| {
        matches!(session.entries().last(), Some(Entry::Tool(tool)) if tool.sent().is_some())
    });
    assert_eq!(stand(&mut ui), before);
    shots(&mut ui, "told");
}

/// A session whose turn runs while a message of another session's waits.
fn waits_for_loaders(name: &'static str) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    open_session(&mut ui);
    ui.send("stream");
    ui.wait_for_session("its turn", |session| session.running_turn().is_some());
    ui.send_from_elsewhere("s1", "and count them", Send::Prompt);
    ui.wait_for_session("it queued", |session| session.queue().messages.len() == 1);
    let origin = Origin::Session {
        id: SessionId::from("old"),
        on: None,
        title: Some("Loader".to_owned()),
    };
    ui.fake().queued_by("s1", &origin);
    ui
}

/// Another session's queued message says who it is from, and shows once as
/// its turn starts.
#[test]
fn a_queued_message_from_a_session_shows_once() {
    let mut ui = waits_for_loaders("unread-from");
    ui.wait_until("who it is from", |window, _, _| {
        label_of(window, "waits-for-0").as_deref() == Some("From Loader · Sends when done")
    });
    shots(&mut ui, "waiting");
    let id = SessionId::from("s1");
    ui.fake().stream(&id, StreamPart::Done("Sorted."));
    ui.wait_for_session("its message", |session| {
        user_texts(session).last().map(String::as_str) == Some("and count them")
    });
    ui.settle();
    ui.act(|window, _| {
        assert!(!is_visible(window, "going"), "it shows a second time");
        assert!(!is_visible(window, "unread-0"), "it still waits");
    });
}

/// In the composer, another session's message would go out as the person's.
#[test]
fn another_sessions_message_can_only_be_removed() {
    let mut ui = waits_for_loaders("unread-theirs");
    ui.wait_until("who it is from", |window, _, _| {
        label_of(window, "waits-for-0").is_some_and(|label| label.starts_with("From Loader"))
    });
    ui.act(|window, _| assert!(!is_visible(window, "edit-unread-0"), "it can be edited"));
    ui.click("remove-unread-0");
    ui.wait_for_session("it gone", |session| session.queue().messages.is_empty());
    assert_eq!(ui.composer_text(), "");
}

/// Removed, a steer is gone rather than back in the box.
#[test]
fn a_removed_steer_is_gone() {
    let mut ui = Harness::start("unread-remove", Script::default());
    open_session(&mut ui);
    ui.send("stream");
    ui.wait_for_session("its turn", |session| session.running_turn().is_some());
    ui.send("wait");
    ui.wait_until("the steer", |window, _, _| {
        is_visible(window, "remove-unread-0")
    });
    ui.click("remove-unread-0");
    ui.wait_for_session("it gone", |session| session.queue().messages.is_empty());
    assert_eq!(ui.composer_text(), "");
    assert!(ui.label("unread-0").is_none());
}

/// A tall prompt sent from another client must enter below the previous
/// message, not through it, even when it pushes the transcript up.
#[test]
fn a_remote_prompt_clears_the_message_above() {
    use rho_ui_core::fake_daemon::Delivered;
    let (mut ui, id) = super::bot::open_chat("incoming-prompt");
    let earlier: Vec<_> = (0..12).map(|_| Delivered::Prompt("Any news?")).collect();
    ui.fake().deliver_messages(&id, &earlier, "");
    ui.wait_for_session("previous messages", |s| {
        s.entries().len() >= earlier.len() && !s.state().is_busy()
    });
    ui.settle();
    let next = ui.session().entries().len();
    ui.fake().start_messages(
        &id,
        &[
            Delivered::Prompt(&LONG.repeat(2)),
            Delivered::Prompt("And then?"),
        ],
    );
    ui.wait_for_session("incoming messages", |s| s.entries().len() > next + 1);
    let message = ui.entry_id("user", next);
    ui.cx.advance_clock(Duration::from_millis(50));
    ui.shot("entering");
    let above = ui.bounds_of("user-11");
    let last = ui.entry_id("user", next + 1);
    let below = ui.bounds_of(last);
    let entering = ui.bounds_of(message.clone());
    assert!(
        above.bottom() <= entering.top(),
        "{above:?} and {entering:?} overlap"
    );
    assert!(
        entering.bottom() <= below.top(),
        "{entering:?} and {below:?} overlap"
    );
    ui.settle();
    assert!(ui.bounds_of(message).top() < entering.top());
}
