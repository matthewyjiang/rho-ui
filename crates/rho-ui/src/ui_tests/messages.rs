//! What a session and others said to each other: the line of a turn's
//! messages, the list of whom they went to, and the conversation it opens.

use rho_ui_core::fake_daemon::{Delivered, Started, REPORTED};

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
/// fail to message one more, and shows it all.
fn tour(ui: &mut Harness, id: &SessionId, sender: Sender) {
    for (parent, (id, title), started) in [
        ("s1", SCROLL, Started::Working),
        ("s1", MENU, Started::Idle),
        ("old", DOCS, Started::Idle),
    ] {
        ui.fake().start_session(parent, id, title, started);
    }
    let post = |text| Delivered::Post("", text, Ok(()));
    let mut first = vec![
        Delivered::Prompt("Scrolling is slow on my phone."),
        Delivered::Tell("prompt", SCROLL, ASK, Ok(())),
    ];
    let mut heard = vec![Delivered::Card(&REPORTED)];
    let mut more = vec![
        Delivered::Prompt("Yes, open it. And get the menu and the guide done too."),
        Delivered::Tell("prompt", SCROLL, "Yes, open the pull request.", Ok(())),
        Delivered::Tell("prompt", MENU, "Escape should close the menu.", Ok(())),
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
    ui.wait_until("the messages", |_, cx, app| {
        app.active_session().is_some_and(|view| {
            let entries = view.read(cx).session().entries();
            entries
                .iter()
                .filter(|entry| entry.sent_to().is_some())
                .count()
                == 4
        })
    });
    let lines: Vec<&'static str> = {
        let session = ui.session();
        let sent = session.entries().iter().enumerate();
        sent.filter(|(_, entry)| entry.sent_to().is_some())
            .map(|(ix, _)| &*format!("messaged-{ix}").leak())
            .collect()
    };
    at_each_size(ui, "line");
    for (size, name) in SIZES {
        scale_window(ui, 100, size);
        ui.settle();
        ui.click(lines[1]);
        ui.wait_until("whom", |window, _, _| is_visible(window, "messaged-to-2"));
        ui.settle();
        ui.shot(&format!("list-{name}"));
        ui.click("messaged-to-0");
        ui.wait_until("the conversation", |window, _, _| {
            is_usable(window, "messages-close")
        });
        ui.settle();
        ui.shot(&format!("conversation-{name}"));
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
