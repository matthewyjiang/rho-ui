//! The transcript on a phone's page, where text has the width to itself.

use gpui_kit::{point, InputEvent as _, ScrollDelta, ScrollEvent};
use rho_ui_core::fake_daemon::{tree_start, tree_turn, StreamPart};

use super::{
    history::{hover, message_menu, offers_moves, tap},
    older::places,
    *,
};

const PHONE: (f32, f32) = (390., 844.);

/// The words in view in element `id`, read by selecting across each of its
/// lines, and across the end of a table's last cell: a selection keeps to the
/// cell it starts in, and needs an end on text.
fn words_in_view(ui: &mut Harness, id: &SharedString) -> String {
    let bounds = ui.bounds_of(id.clone());
    let (left, right) = (bounds.left() + px(1.), bounds.right() - px(1.));
    let mut words = String::new();
    let mut y = bounds.top() + px(6.);
    while y < bounds.bottom() {
        for (from, to) in [(left, right), (right - px(20.), right)] {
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

/// A finger can't hover, so what a message shows on hover shows on a tap: under its text, which has the whole width, and moving none of it.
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
}

/// The ids of the last message and its text, once it is `reply`.
pub(super) fn delivered(ui: &mut Harness, reply: &str) -> (SharedString, SharedString) {
    let id = ui.session().id().clone();
    ui.fake().deliver(&id, reply);
    ui.wait_for_session("the reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(last)) if last.text() == reply)
    });
    let ix = ui.session().entries().len() - 1;
    (
        SharedString::from(format!("reply-{ix}")),
        SharedString::from(format!("reply-{ix}-text")),
    )
}

/// Six columns of short words fit a phone's page: no cell takes a second line,
/// so the table is as tall as one of two columns.
#[test]
fn six_short_columns_break_no_word_on_a_phones_page() {
    let mut ui = Harness::start("narrow-six", Script::default());
    replied(&mut ui);
    scale_window(&mut ui, 100, (402., 731.));
    let mut height = |columns: usize| {
        let row = |cells: [&str; 6]| format!("| {} |", cells[..columns].join(" | "));
        let rows = [
            row(["Crate", "Size", "Owner", "State", "Lines", "Tests"]),
            row(["---"; 6]),
            row(["atlas", "12 KB", "mara", "ready", "912", "48"]),
        ];
        let (_, text) = delivered(&mut ui, &rows.join("\n"));
        ui.settle();
        ui.bounds_of(text).size.height
    };
    assert_eq!(height(2), height(6));
}

/// Code and tables have the whole width too. Code wraps in it, and every
/// column of a table is reached by scrolling it sideways.
#[test]
fn all_of_wide_code_and_tables_is_reached_on_a_phones_page() {
    let mut ui = Harness::start("narrow-wide", Script::default());
    replied(&mut ui);
    let words = "the measure was taken before the list laid the row out";
    let reply = format!(
        "```text\n{words} codeend\n```\n\nBetween.\n\n\
         | Crate | Slowest test | Owner | Lines | State | Machine | Note | Last |\n\
         | --- | --- | --- | --- | --- | --- | --- | --- |\n\
         | rho-ui | reopened session | views team | nine hundred | in review | build host | none yet | 77777777 |"
    );
    scale_window(&mut ui, 100, PHONE);
    let (row, text) = delivered(&mut ui, &reply);
    assert_eq!(
        ui.bounds_of(text.clone()).size.width,
        ui.bounds_of(row).size.width
    );
    shots(&mut ui, "wide");
    let seen = words_in_view(&mut ui, &text);
    assert!(seen.contains("codeend") && !seen.contains('7'), "{seen}");
    ui.act(|window, cx| {
        let reply = window.find(text.clone()).bounds();
        let scroll = ScrollEvent {
            position: reply.bottom_right() - point(px(20.), px(20.)),
            delta: ScrollDelta::Pixels(point(px(-5000.), px(0.))),
            ..Default::default()
        };
        window.dispatch_event(scroll.to_platform_input(), cx);
    });
    let seen = words_in_view(&mut ui, &text);
    assert!(seen.contains('7'), "{seen}");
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
    assert_eq!(
        message_menu(&mut ui, &"user-0".into(), "running-menu"),
        ["Copy"]
    );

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
    let labels = message_menu(&mut ui, &"user-0".into(), "ended-menu");
    assert!(labels.contains(&"Edit".to_owned()), "{labels:?}");
}

/// Half a laptop's screen is as narrow as a phone's page, and has a mouse:
/// all that hovering shows in a wider window is within its reach too.
#[test]
fn a_mouse_reaches_in_a_narrow_window_what_it_does_in_a_wide_one() {
    let mut ui = Harness::start("narrow-mouse", Script::default());
    new_session_with(&mut ui, "cards");
    ui.wait_for_session("the cards", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let reply = ui.session().entries().len() - 1;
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
    for (message, step, a_move) in [
        (format!("user-{prompt}"), "user-menu", "Edit"),
        (
            format!("reply-{reply}"),
            "reply-menu",
            "Continue from this reply",
        ),
    ] {
        let labels = message_menu(&mut ui, &message.into(), step);
        assert!(labels.contains(&a_move.to_owned()), "{labels:?}");
    }
}
