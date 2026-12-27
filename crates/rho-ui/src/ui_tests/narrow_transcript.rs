//! The transcript on a phone's page, where text has the width to itself.

use gpui_kit::point;
use rho_ui_core::fake_daemon::{tree_start, tree_turn, FakeCard, FakeSubject, StreamPart, CARDS};

use super::{
    history::{hover, menu_items, offers_moves, open_menu, tap},
    older::places,
    *,
};

const PHONE: (f32, f32) = (390., 844.);

/// The words in view in element `id`, read by selecting across each of its
/// lines both ways, as a selection keeps to the cell of a table it starts in.
fn words_in_view(ui: &mut Harness, id: &SharedString) -> String {
    let bounds = ui.bounds_of(id.clone());
    let (left, right) = (bounds.left() + px(1.), bounds.right() - px(1.));
    let mut words = String::new();
    let mut y = bounds.top() + px(6.);
    while y < bounds.bottom() {
        for (from, to) in [(left, right), (right, left)] {
            ui.act(|window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
                window.drag(point(from, y), point(to, y), cx);
                window.press("secondary-c", cx);
            });
            let copied = (ui.cx).update(|cx| cx.read_from_clipboard());
            words += &copied.and_then(|item| item.text()).unwrap_or_default();
        }
        y += px(16.);
    }
    words
}

/// A finger can't hover, so what a message or a card shows on hover shows on
/// a tap: under its text, which has the whole width, and moving none of it.
#[test]
fn a_tap_on_a_phones_page_shows_what_hovering_would() {
    let script = Script {
        old_cards: true,
        ..Script::default()
    };
    let mut ui = Harness::start("narrow-taps", script);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_session("the replayed cards", |session| {
        !session.is_replaying() && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    scale_window(&mut ui, 100, PHONE);

    // The reply before the cards, which is above the last one.
    let entries = ui.session().entries().to_vec();
    let (last, ix) = {
        let mut replies = (0..entries.len()).rev();
        let mut next = || replies.find(|&ix| matches!(entries[ix], Entry::Agent(_)));
        (next().expect("a reply"), next().expect("a reply before it"))
    };
    let id = |suffix: &str| SharedString::from(format!("reply-{ix}{suffix}"));
    let (text, more) = (id("-text"), id("-more"));
    let words = ui.bounds_of(text.clone());
    assert_eq!(words.size.width, ui.bounds_of(id("")).size.width);
    let below = SharedString::from(format!("reply-{last}"));
    let was = ui.bounds_of(below.clone());
    ui.act(|window, _| assert!(!is_visible(window, more.clone())));
    tap(&mut ui, &text);
    ui.settle();
    shots(&mut ui, "reply");
    ui.act(|window, _| assert!(is_visible(window, more.clone()), "a tap shows its menu"));
    assert_eq!(ui.bounds_of(below), was, "what is below stays put");
    assert!(ui.bounds_of(more).top() >= words.bottom());
    tap(&mut ui, &id("-menu"));
    click_menu_item(&mut ui, "Copy");
    let copied = (ui.cx).update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    let Entry::Agent(reply) = &entries[ix] else {
        unreachable!("it is a reply");
    };
    assert_eq!(copied.as_deref(), Some(reply.text()));

    let opens = "card-n-question-open-0";
    ui.act(|window, _| assert!(!is_visible(window, opens)));
    tap(&mut ui, &"card-n-question-line-0".into());
    ui.settle();
    shots(&mut ui, "card");
    ui.act(|window, _| assert!(is_visible(window, opens), "a tap shows Open session"));
    tap(&mut ui, &opens.into());
    ui.wait_for_session("the session the question is from", |session| {
        session.id().as_str() == "s1"
    });
}

/// Code and tables have the whole width too, and wrap in it. A table has room
/// for five columns: Kit makes none narrower than 4 rem, and cuts off the rest.
#[test]
fn wide_code_and_tables_wrap_in_a_phones_whole_width() {
    let mut ui = Harness::start("narrow-wide", Script::default());
    replied(&mut ui);
    let words = "the measure was taken before the list laid the row out";
    let reply = format!(
        "```text\n{words} codeend\n```\n\nBetween.\n\n\
         | Crate | Slowest test | Owner | Lines | Last |\n| --- | --- | --- | --- | --- |\n\
         | rho-ui | reopened session | views | 912 | zulu |"
    );
    let id = ui.session().id().clone();
    ui.fake().deliver(&id, &reply);
    ui.wait_for_session("the wide reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(last)) if last.text() == reply)
    });
    scale_window(&mut ui, 100, PHONE);
    let ix = ui.session().entries().len() - 1;
    let text = SharedString::from(format!("reply-{ix}-text"));
    let row = ui.bounds_of(SharedString::from(format!("reply-{ix}")));
    assert_eq!(ui.bounds_of(text.clone()).size.width, row.size.width);
    shots(&mut ui, "wrapped");
    let seen = words_in_view(&mut ui, &text);
    for end in ["codeend", "zulu"] {
        assert!(seen.contains(end), "{end} is in view: {seen}");
    }
}

/// A reply keeps its place as its turn ends, when the live line under it goes,
/// and as a tap then shows its Copy there.
#[test]
fn a_phones_reply_stays_as_its_turn_ends() {
    let mut ui = Harness::start("narrow-ends", Script::default());
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("the turn", |session| session.state().is_busy());
    let id = ui.session().id().clone();
    let text = "Both callers read the file again, so the cache never helps.";
    ui.fake().stream(&id, StreamPart::Reply(text));
    ui.wait_for_session("the reply", |session| {
        matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let Some(Entry::User(prompt)) = ui.session().entries().first().cloned() else {
        panic!("the prompt comes first");
    };
    let rows = vec![
        tree_start("start"),
        tree_turn(prompt.id(), "start", Some("cp0")),
    ];
    ui.fake().set_tree(&id, rows, prompt.id());
    scale_window(&mut ui, 100, PHONE);
    shots(&mut ui, "writing");
    let was = places(&mut ui);
    assert_eq!(was.len(), 2, "the prompt and the reply: {was:?}");
    // Its height too: at the transcript's end, one that grew would push up
    // what is above it.
    let reply = ui.bounds_of("reply-1");
    let (words, line) = (ui.bounds_of("reply-1-text"), ui.bounds_of("live-line"));
    assert!(line.top() >= words.bottom());
    assert_eq!(line.size.width, words.size.width);
    // A message can be copied while the turn runs, and its moves wait.
    let labels = |ui: &mut Harness| {
        open_menu(ui, &"user-0".into());
        let mut labels = Vec::new();
        ui.act(|window, cx| {
            labels = menu_items(window)
                .into_iter()
                .map(|(label, _)| label)
                .collect();
            window.press("escape", cx);
        });
        labels
    };
    assert_eq!(labels(&mut ui), ["Copy"]);

    ui.fake().stream(&id, StreamPart::Done(""));
    ui.wait_for_session("the end", |session| !session.state().is_busy());
    offers_moves(&mut ui);
    ui.settle();
    ui.act(|window, _| assert!(!is_visible(window, "live-line")));
    assert_eq!(places(&mut ui), was, "as it ended");
    assert_eq!(ui.bounds_of("reply-1"), reply, "as it ended");
    tap(&mut ui, &"reply-1-text".into());
    ui.settle();
    shots(&mut ui, "ended");
    ui.act(|window, _| assert!(is_visible(window, "reply-1-more")));
    assert_eq!(places(&mut ui), was, "as it was tapped");
    assert_eq!(ui.bounds_of("reply-1"), reply, "as it was tapped");
    assert!(labels(&mut ui).contains(&"Edit".to_owned()));
}

/// Half a laptop's screen is as narrow as a phone's page, and has a mouse:
/// all that hovering shows in a wider window is within its reach too.
#[test]
fn a_mouse_reaches_in_a_narrow_window_what_it_does_in_a_wide_one() {
    // The last of them is a subagent's that stopped, with no session.
    let stopped = FakeCard {
        id: "n-stopped",
        subject: FakeSubject::Session("s1"),
        ..CARDS[CARDS.len() - 1]
    };
    let mut ui = Harness::start("narrow-mouse", Script::default());
    new_session_with(&mut ui, "cards");
    ui.wait_for_session("the cards", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let reply = ui.session().entries().len() - 1;
    let id = ui.session().id().clone();
    ui.fake().send_card(&id, &stopped);
    ui.wait_for_session("the stopped session's card", |session| {
        matches!(session.entries().last(), Some(Entry::Notice(_)))
    });
    scale_window(&mut ui, 100, (700., 900.));

    let shows = |ui: &mut Harness, on: String, shown: &[String]| {
        let seen = |ui: &mut Harness| {
            let mut seen = Vec::new();
            ui.act(|window, _| {
                seen.extend(
                    shown
                        .iter()
                        .map(|id| is_visible(window, SharedString::from(id))),
                );
            });
            seen
        };
        assert!(!seen(ui).contains(&true), "{shown:?} hidden at rest");
        hover(ui, on.clone().into());
        ui.settle();
        assert!(!seen(ui).contains(&false), "{shown:?} shown on {on}");
    };
    let more = [format!("reply-{reply}-more")];
    shows(&mut ui, format!("reply-{reply}-text"), &more);
    shows(&mut ui, "user-0".into(), &["user-0-more".into()]);
    let fold = "rail-fold-card-n-pr-102";
    shows(&mut ui, fold.into(), &[format!("{fold}-time")]);
    ui.click(fold);
    ui.settle();
    // Nothing to open, neither a body nor a session.
    let time = ["card-n-sweep-time-reach".into()];
    shows(&mut ui, "card-n-sweep-line-0".into(), &time);
    shots(&mut ui, "cards");

    ui.act(|window, _| assert!(is_visible(window, "card-n-stopped-time")));
    ui.click("card-n-stopped-open-0");
    ui.wait_for_session("the session that stopped", |session| {
        session.id().as_str() == "s1"
    });
}

/// A prompt an earlier Rho saved has no time, and gets its moves only once the
/// tree is read: it keeps its height then, as nothing below it may move, and
/// its menu, and its reply's, have them.
#[test]
fn a_phones_prompt_keeps_its_place_as_its_moves_come() {
    let script = Script {
        replay_turns: 2,
        ..Script::default()
    };
    let mut ui = Harness::start("narrow-moves", script);
    let old = SessionId::from("old");
    ui.fake().forget_times(&old);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_session("the replayed turns", |session| {
        !session.is_replaying() && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    // As tall as both turns.
    scale_window(&mut ui, 100, (PHONE.0, 2000.));
    let entries = ui.session().entries().to_vec();
    let prompt = (entries.iter())
        .position(|entry| matches!(entry, Entry::User(prompt) if prompt.id() == "u0"))
        .expect("the first prompt");
    assert_eq!(entries[prompt].arrived(), None);
    let was = places(&mut ui);
    assert!(was.contains_key(&(entries.len() - prompt)), "{was:?}");

    let rows = vec![
        tree_start("start"),
        tree_turn("u0", "start", Some("cp0")),
        tree_turn("u1", "u0", Some("cp1")),
    ];
    ui.fake().set_tree(&old, rows, "u1");
    ui.fake().fall_behind(&old);
    offers_moves(&mut ui);
    ui.settle();
    assert_eq!(places(&mut ui), was);

    let next = (entries.iter())
        .rposition(|entry| matches!(entry, Entry::User(_)))
        .expect("the second prompt");
    let reply = (entries[..next].iter())
        .rposition(|entry| matches!(entry, Entry::Agent(_)))
        .expect("the first prompt's reply");
    scale_window(&mut ui, 100, PHONE);
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.update(cx, |view, cx| view.transcript().scroll_to_entry(prompt, cx));
    });
    ui.settle();
    for (message, moves) in [
        (
            format!("user-{prompt}"),
            &["Edit", "Rewind files and conversation…"][..],
        ),
        (format!("reply-{reply}"), &["Continue from this reply"]),
    ] {
        let kind = message.split('-').next().unwrap_or_default().to_owned();
        open_menu(&mut ui, &message.into());
        shots(&mut ui, &format!("{kind}-menu"));
        ui.act(|window, cx| {
            let items = menu_items(window);
            let labels: Vec<_> = items.iter().map(|(label, _)| label.as_str()).collect();
            assert_eq!(labels, [&["Copy"], moves].concat());
            window.press("escape", cx);
        });
    }
}
