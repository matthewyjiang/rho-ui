//! What a session and others said to each other: the line of a turn's
//! messages, the list of whom they went to, and the conversation it opens.

use rho_ui_core::{
    fake_daemon::{Delivered, Pose, Started, REPORTED},
    Entry,
};

use super::*;

const SIZES: [((f32, f32), &str); 2] = [((1200., 800.), "wide"), ((390., 844.), "phone")];

const SCROLL: (&str, &str) = ("w1", "Fix laggy session scrolling");
const MENU: (&str, &str) = ("w2", "Close the menu on Escape");
const DOCS: (&str, &str) = ("w3", "Describe leads in the guide");

const ASK: &str = "**Task:** scrolling a long session drops frames on the phone.\n\n\
    1. Measure it first, on a session of 2,000 messages.\n\
    2. Fix the cause, not the symptom.\n\n\
    Report before you open a pull request.";

fn at_each_size(ui: &mut Harness, step: &str) {
    for (size, name) in SIZES {
        scale_window(ui, 100, size);
        ui.settle();
        ui.shot(&format!("{step}-{name}"));
    }
}

/// Who sends the messages.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sender {
    Session,
    Bot,
}

/// Has session `id` message one worker, hear back, then message three and
/// fail to message one more, and shows it all. A bot starts two of them,
/// which its chat, without their cards, counts as messages.
fn tour(ui: &mut Harness, id: &SessionId, sender: Sender) {
    for (parent, (id, title), started) in [
        ("s1", SCROLL, Started::Working),
        ("s1", MENU, Started::Idle),
        ("old", DOCS, Started::Idle),
    ] {
        ui.fake().start_session(parent, id, title, started);
    }
    let post = |text| Delivered::Post("", text, Ok(()));
    let starts = match sender {
        Sender::Bot => "new",
        Sender::Session => "prompt",
    };
    let mut first = vec![
        Delivered::Prompt("Scrolling is slow on my phone."),
        Delivered::Tell(starts, SCROLL, ASK, Ok(())),
    ];
    let mut heard = vec![Delivered::Card(&REPORTED)];
    let mut more = vec![
        Delivered::Prompt("Yes, open it. And get the menu and the guide done too."),
        Delivered::Tell("prompt", SCROLL, "Yes, open the pull request.", Ok(())),
        Delivered::Tell(starts, MENU, "Escape should close the menu.", Ok(())),
        Delivered::Tell("prompt", DOCS, "Describe leads in the guide.", Ok(())),
        Delivered::Tell(
            "prompt",
            ("w9", "Port the themes"),
            "Go on.",
            Err("its machine is asleep"),
        ),
    ];
    let said = [
        "I've asked the scrolling session to measure it first.",
        "It's fixed: 6 ms a frame instead of 41. Shall it open the pull request?",
        "All three are on it. The themes session didn't get my message.",
    ];
    if sender == Sender::Bot {
        first.push(post(said[0]));
        heard.push(post(said[1]));
        more.push(post(said[2]));
    }
    for (turn, said) in [first, heard, more].iter().zip(said) {
        let reply = if sender == Sender::Bot { "" } else { said };
        ui.fake().deliver_messages(id, turn, reply);
        ui.settle();
    }
    let tells = |entry: &Entry| entry.sent_to().is_some() || matches!(entry, Entry::Child(_));
    ui.wait_for_session("the messages", |session| {
        session
            .entries()
            .iter()
            .filter(|entry| tells(entry))
            .count()
            == 4
    });
    let lines: Vec<&'static str> = (ui.session().entries().iter().enumerate())
        .filter(|(_, entry)| tells(entry))
        .map(|(ix, _)| &*format!("messaged-{ix}").leak())
        .collect();
    // One line a turn.
    ui.settle();
    ui.act(|window, _| {
        let drawn = lines.iter().map(|line| window.try_find(*line).is_some());
        assert_eq!(drawn.collect::<Vec<_>>(), [true, true, false, false]);
    });
    at_each_size(ui, "line");
    for (size, name) in SIZES {
        scale_window(ui, 100, size);
        ui.settle();
        match sender {
            Sender::Bot => click_label(ui, SCROLL.1),
            Sender::Session => {
                ui.click(lines[1]);
                ui.wait_until("whom", |window, _, _| is_visible(window, "messaged-to-2"));
                ui.settle();
                ui.shot(&format!("list-{name}"));
                ui.click("messaged-to-0");
            }
        }
        ui.wait_until("the conversation", |window, _, _| {
            is_usable(window, "messages-close")
        });
        ui.settle();
        ui.shot(&format!("conversation-{name}"));
        ui.wait_for_label("said-1", REPORTED.body);
        ui.act(|window, cx| window.press("escape", cx));
        ui.wait_until("the transcript", |window, _, _| {
            window.try_find("messages").is_none()
        });
    }
}

#[test]
fn a_session_shows_what_it_said_to_others() {
    let mut ui = Harness::start("messages", Script::default());
    ui.wait_until("the session", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("its messages", |session| !session.is_replaying());
    tour(&mut ui, &"s1".into(), Sender::Session);
}

#[test]
fn a_bots_chat_shows_whom_it_messaged() {
    let (mut ui, id) = bot::open_chat("messages-bot");
    tour(&mut ui, &id, Sender::Bot);
}

/// A page of older history can bring earlier messages of a turn whose later
/// ones show already: its line moves up to the first of them, and what follows
/// stays drawn.
#[test]
fn an_older_page_moves_the_line_to_its_turns_first_message() {
    let fake = FakeDaemon::start(Script::default());
    keep(&fake, &["old"]);
    fake.deliver_messages(
        &"old".into(),
        &[
            Delivered::Prompt("Tell all three."),
            Delivered::Tell("prompt", SCROLL, "Wait.", Ok(())),
            Delivered::Tell("prompt", MENU, "Wait.", Ok(())),
            Delivered::Tell("prompt", DOCS, "Wait.", Ok(())),
        ],
        "All three wait.",
    );
    let later = [
        Delivered::Prompt("And the themes."),
        Delivered::Tell("prompt", ("w9", "Port the themes"), "Wait.", Ok(())),
    ];
    fake.deliver_messages(&"old".into(), &later, "They wait too.");
    fake.open_from("old", "t-turn-1-2");
    fake.hold(Answers::HistoryPages);
    let target = fake.target();
    let mut ui = Harness::open("messages-paged", target, Some(fake), Projects::default());
    ui.wait_until("the session", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_session("its last messages", |session| !session.is_replaying());
    let drawn = |ui: &mut Harness| -> Vec<bool> {
        ui.settle();
        let session = ui.session();
        let sent = session.entries().iter().enumerate();
        let sent: Vec<usize> = sent
            .filter(|(_, entry)| entry.sent_to().is_some())
            .map(|(ix, _)| ix)
            .collect();
        let lines: Vec<_> = (sent.iter())
            .map(|ix| ui.entry_id("messaged", *ix))
            .collect();
        let mut drawn = Vec::new();
        ui.act(|window, _| {
            drawn.extend(lines.iter().map(|line| is_visible(window, line.clone())));
        });
        drawn
    };
    assert_eq!(drawn(&mut ui), [true, false, true]);
    let line = ui.entry_id("messaged", 0).to_string().leak();
    ui.wait_for_label(line, "Messaged 2 sessions");
    ui.fake().release(Answers::HistoryPages);
    ui.wait_for_session("the whole history", |session| session.earlier().is_none());
    assert_eq!(drawn(&mut ui), [true, false, false, true]);
    let last = ui.session().entries().len() - 1;
    let reply = ui.entry_id("reply", last);
    ui.act(|window, _| assert!(is_visible(window, reply)));
}

/// Opens what was said by the button or line `id`.
fn open(ui: &mut Harness, id: &'static str) {
    ui.click(id);
    ui.wait_until("the conversation", |window, _, _| {
        is_usable(window, "messages-close")
    });
}

/// Waits until it is shut, with the session still on screen.
fn wait_shut(ui: &mut Harness) {
    ui.wait_until("the transcript", |window, _, _| {
        window.try_find("messages").is_none() && is_visible(window, "session-view")
    });
}

/// A session's card opens what was said since it started. Back and Escape
/// shut that, before Escape stops a turn, and give the line the keyboard it
/// had. Page Down scrolls it. A request that comes meanwhile can be answered
/// beside it, which leaves the keyboard there.
#[test]
fn a_conversation_leaves_requests_and_the_keyboard_where_they_were() {
    let mut ui = Harness::start("messages-keys", Script::default());
    ui.wait_until("the session", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("its messages", |session| !session.is_replaying());
    ui.fake()
        .start_session("s1", SCROLL.0, SCROLL.1, Started::Idle);
    let id = SessionId::from("s1");
    let asked = [
        Delivered::Prompt("Fix the scrolling, and tell the themes session."),
        Delivered::Tell("new", SCROLL, ASK, Ok(())),
        // One deleted since, which the list no longer has.
        Delivered::Tell("prompt", ("w9", "Port the themes"), "Wait for it.", Ok(())),
    ];
    ui.fake().deliver_messages(&id, &asked, "Both know.");
    ui.wait_for_session("the messages", |session| {
        !session.state().is_busy()
            && session
                .entries()
                .iter()
                .any(|entry| entry.sent_to().is_some())
    });
    ui.settle();
    let (mut card, mut line) = ("", "");
    for (ix, entry) in ui.session().entries().iter().enumerate() {
        if matches!(entry, Entry::Child(_)) {
            card = format!("child-{ix}-messages").leak();
        } else if entry.sent_to().is_some() {
            line = format!("messaged-{ix}").leak();
        }
    }
    ui.shot("card");
    open(&mut ui, card);
    ui.act(|window, cx| {
        assert!(is_visible(window, "said-0"));
        window.press(key("alt-left", "cmd-["), cx);
    });
    wait_shut(&mut ui);

    // By the keyboard, from the line.
    for _ in 0..60 {
        ui.act(|window, cx| {
            if window.find(line).focused() != Some(true) {
                window.press("tab", cx);
            }
        });
    }
    ui.act(|window, cx| {
        assert_eq!(window.find(line).focused(), Some(true), "Tab reaches it");
        window.press("enter", cx);
    });
    ui.wait_for_label("messages-between", "first and Port the themes");
    ui.act(|window, cx| window.press("escape", cx));
    wait_shut(&mut ui);
    ui.act(|window, _| assert_eq!(window.find(line).focused(), Some(true)));

    open(&mut ui, card);
    ui.fake().pose("s1", Pose::Approval("cargo test"));
    ui.wait_until("the request beside it", |window, _, _| {
        is_usable(window, "approval-allow-once") && is_usable(window, "messages-close")
    });
    at_each_size(&mut ui, "request");
    ui.act(|window, cx| window.press("escape", cx));
    wait_shut(&mut ui);
    ui.settle();
    ui.act(|window, _| assert!(is_usable(window, "approval-allow-once")));

    scale_window(&mut ui, 100, SIZES[0].0);
    ui.settle();
    open(&mut ui, card);
    ui.click("approval-allow-once");
    ui.wait_until("the request answered", |window, _, _| {
        window.try_find("approval-allow-once").is_none()
    });
    ui.settle();
    ui.act(|window, cx| {
        assert_eq!(window.find("messages").focused(), Some(true));
        window.press("escape", cx);
    });
    wait_shut(&mut ui);

    scale_window(&mut ui, 100, (390., 400.));
    ui.settle();
    open(&mut ui, card);
    let mut top = Pixels::ZERO;
    ui.act(|window, _| top = window.find("said-0").bounds().top());
    ui.act(|window, cx| window.press("pagedown", cx));
    ui.settle();
    ui.act(|window, cx| {
        assert!(window.find("said-0").bounds().top() < top);
        window.press("pageup", cx);
    });
    ui.settle();
    ui.act(|window, _| assert_eq!(window.find("said-0").bounds().top(), top));
}
