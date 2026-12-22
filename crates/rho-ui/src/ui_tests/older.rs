//! A long session opens at its newest turns: older history pages in as
//! the user scrolls up, and for find.

use std::time::Duration;

use gpui_kit::{component::IndexPath, px, test::TestWindowExt as _, ListOffset, SharedString};

use rho_ui_core::{
    fake_daemon::{Answers, FakeDaemon, HistoryPages, Script, Started},
    Entry,
};

use super::{is_visible, keep, Harness, Projects};

/// Opens the saved session "old", of 20 turns, which opens at its newest
/// ones; the pages of older history wait for [`FakeDaemon::release`].
fn open_long_session(name: &'static str) -> Harness {
    let mut ui = Harness::start(
        name,
        Script {
            replay_turns: 20,
            ..Script::default()
        },
    );
    ui.fake().hold(Answers::HistoryPages);
    ui.open_old_session();
    let opened = ui.session().entries().len();
    assert!(
        ui.session().earlier().is_some(),
        "opened at its newest turns"
    );
    assert!(opened < 20 * 8, "opened with {opened} entries");
    ui
}

/// The questions the session shows, in order.
fn questions(ui: &mut Harness) -> Vec<String> {
    ui.session()
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            Entry::User(message) => Some(message.text().to_owned()),
            _ => None,
        })
        .collect()
}

/// Every question of the 20 turns, once.
fn all_questions() -> Vec<String> {
    (0..20)
        .map(|n| format!("Question {n}: what does this do?"))
        .collect()
}

/// Scrolled to the top of what is loaded, the transcript shows a spinner
/// while older history is on its way, Retry if it failed, and then the
/// turns before, above the one being read, until the first.
#[test]
fn a_long_session_pages_in_its_older_history_as_it_scrolls_up() {
    let mut ui = open_long_session("paging");
    let first = questions(&mut ui)[0].clone();
    let app = ui.app.clone();
    let scroller = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).transcript().scroller().clone()
    });
    ui.cx
        .update(|cx| scroller.update(cx, |scroller, cx| scroller.scroll_to_item(0, cx)));
    ui.wait_for_daemon("a page asked for", |fake| {
        fake.waiting(Answers::HistoryPages) == 1
    });
    ui.wait_until("the spinner", |window, _, _| {
        is_visible(window, "older-history")
    });
    ui.shot("loading");

    ui.fake().history_pages(HistoryPages::Refused);
    ui.fake().release(Answers::HistoryPages);
    ui.wait_until("Retry", |window, _, _| {
        is_visible(window, "older-history-retry")
    });
    ui.shot("failed");

    ui.fake().history_pages(HistoryPages::Served);
    ui.fake().hold(Answers::HistoryPages);
    let opened = ui.session().entries().len();
    ui.click("older-history-retry");
    ui.wait_for_daemon("the page asked for again", |fake| {
        fake.waiting(Answers::HistoryPages) == 1
    });
    // Meanwhile the user reads a little way into the first row, a turn's
    // work the window began in the middle of, which the page joins.
    let lead = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).transcript().lead()
    });
    let into = ListOffset {
        item_ix: lead,
        offset_in_item: px(10.),
    };
    ui.cx
        .update(|cx| scroller.update(cx, |scroller, cx| scroller.scroll_to_offset(into, cx)));
    ui.frame();
    ui.fake().release(Answers::HistoryPages);
    ui.wait_for_session("a page", |session| session.entries().len() > opened);
    ui.frame();
    let top = ui.cx.update(|cx| scroller.read(cx).logical_scroll_top());
    assert!(
        top.item_ix > lead && top.offset_in_item == px(10.),
        "the joined row stays where it was read, not the page's first: {top:?}"
    );
    let read = ui
        .session()
        .entries()
        .iter()
        .position(|entry| matches!(entry, Entry::User(message) if message.text() == first))
        .expect("the question read before stays");
    ui.act(|window, _| {
        assert!(
            is_visible(window, SharedString::from(format!("user-{read}"))),
            "the row being read stays in view"
        );
    });
    ui.load_whole_history();
    ui.wait_until("no spinner", |window, _, _| {
        !is_visible(window, "older-history")
    });
    assert_eq!(questions(&mut ui), all_questions());
}

/// Find searches the whole session: it pages in the rest of its history,
/// saying how far back it reached, and says there is no match only once
/// it reached the beginning. A query typed while the session loads pages
/// once it has; a page that fails says where, with Retry.
#[test]
fn find_pages_in_the_rest_of_the_history() {
    let mut ui = Harness::start(
        "paging-find",
        Script {
            replay_turns: 20,
            ..Script::default()
        },
    );
    ui.fake().hold(Answers::HistoryPages);
    ui.fake().hold(Answers::Attaches);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("Question 0:", cx));
    ui.fake().release(Answers::Attaches);
    ui.wait_for_daemon("a page asked for", |fake| {
        fake.waiting(Answers::HistoryPages) == 1
    });
    ui.wait_until("the progress line", |window, _, _| {
        is_visible(window, "find-progress")
    });
    assert_eq!(
        ui.label("find-count").as_deref(),
        Some(""),
        "no miss said yet"
    );
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("searching");

    ui.fake().history_pages(HistoryPages::Refused);
    ui.fake().release(Answers::HistoryPages);
    ui.wait_until("Retry", |window, _, _| is_visible(window, "find-retry"));
    assert_eq!(
        ui.label("find-count").as_deref(),
        Some(""),
        "no miss said for a search that stopped"
    );
    ui.shot("failed");

    ui.fake().history_pages(HistoryPages::Served);
    ui.click("find-retry");
    ui.wait_for_label("find-count", "1 of 1");
    ui.wait_until("no progress line", |window, _, _| {
        !is_visible(window, "find-progress")
    });
    assert_eq!(questions(&mut ui), all_questions());
    ui.shot("found");
}

/// A search across sessions opens its hit's session at the newest turns:
/// the view pages back, saying so, until the hit's message is in, and then
/// finds it there, in turn 0, not at the newest match.
#[test]
fn a_search_hit_pages_back_to_its_message() {
    let mut ui = Harness::start(
        "paging-hit",
        Script {
            replay_turns: 20,
            ..Script::default()
        },
    );
    ui.fake().hold(Answers::HistoryPages);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("walk", cx));
    ui.wait_until("the hand-off", |window, _, _| {
        is_visible(window, "search-sessions")
    });
    ui.click("search-sessions");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("a hit", |window, _, _| {
        is_visible(window, IndexPath::new(0))
    });
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the progress line", |window, _, _| {
        is_visible(window, "find-progress")
    });
    assert!(
        ui.session().earlier().is_some(),
        "opened at its newest turns"
    );
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("paging");

    ui.fake().release(Answers::HistoryPages);
    // Each turn's thought, search, command and answer match "walk" (see
    // `search_opens_a_session_on_its_match`): turn 0's answer is the
    // fifth.
    ui.wait_for_label("find-count", "5 of 100");
    let app = ui.app.clone();
    let current = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).transcript().find_current()
    });
    let entries = ui.session().entries().to_vec();
    let entry = current.map(|(entry, _)| &entries[entry]);
    assert!(
        matches!(entry, Some(Entry::Agent(message)) if message.text().starts_with("## Answer 0")),
        "the current match is turn 0's answer, not {entry:?}"
    );
    ui.wait_until("no progress line", |window, _, _| {
        !is_visible(window, "find-progress")
    });
    ui.shot("found");
}

/// Scrolling away while a search hit's page is on its way calls the jump
/// off: the transcript stays where the user went.
#[test]
fn scrolling_away_calls_off_a_jump_to_older_history() {
    let mut ui = open_long_session("paging-away");
    let app = ui.app.clone();
    let scroller = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).transcript().scroller().clone()
    });
    let wheel = |ui: &mut Harness, by: f32| {
        ui.act(|window, cx| {
            let delta = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(by)));
            window.scroll("session-view", delta, cx);
        });
        ui.settle();
    };
    // Kit's scroller tells its observers of leaving the end, and of no
    // scroll after it unless that draws a new row. Off the end now, and by
    // a little below, the scroll that calls the jump off is one it doesn't.
    wheel(&mut ui, 300.);

    ui.search_sidebar("walk");
    ui.wait_until("the hand-off", |window, _, _| {
        is_visible(window, "search-sessions")
    });
    ui.click("search-sessions");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("a hit", |window, _, _| {
        is_visible(window, IndexPath::new(0))
    });
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_daemon("a page asked for", |fake| {
        fake.waiting(Answers::HistoryPages) == 1
    });
    ui.settle();
    // Where the transcript is: the rows from there to the end, which older
    // history comes before, and how far into the first.
    let place = |ui: &mut Harness| {
        ui.cx.update(|cx| {
            let scroller = scroller.read(cx);
            let top = scroller.logical_scroll_top();
            (scroller.item_count() - top.item_ix, top.offset_in_item)
        })
    };
    let waiting = place(&mut ui);
    wheel(&mut ui, -40.);
    let away = place(&mut ui);
    assert_ne!(away, waiting, "scrolled away");

    ui.fake().release(Answers::HistoryPages);
    ui.wait_for_session("the whole history", |session| session.earlier().is_none());
    ui.settle();
    // Scrolled into the row that said older history was left, which goes
    // with the last page: the next row is then at the top.
    let after = place(&mut ui);
    assert_eq!(after, (away.0 - 1, px(0.)), "the transcript stays");
}

/// A turn so long that the session opens in the middle of its work, its
/// prompt in older history, runs on once the prompt pages in: its working
/// stays open under "Working for", not folded as a finished turn's.
#[test]
fn a_long_turn_runs_on_once_its_prompt_pages_in() {
    let fake = FakeDaemon::start(Script::default());
    fake.start_session("s1", "w9", "Walk the tree", Started::Working);
    fake.work("w9", 20);
    keep(&fake, &["s1", "old"]);
    // The prompt's page waits until the test has seen the turn open
    // without it, as a page may be asked as soon as the session opens.
    fake.hold(Answers::HistoryPages);
    let target = fake.target();
    let mut ui = Harness::open("paging-turn", target, Some(fake), Projects::default());
    ui.search_sidebar("Walk the tree");
    ui.click("session-local-w9");
    ui.wait_for_session("w9 caught up", |session| {
        session.id().as_str() == "w9" && !session.is_replaying()
    });
    assert!(
        !matches!(ui.session().entries().first(), Some(Entry::User(_))),
        "opened in the middle of the turn"
    );
    ui.fake().release(Answers::HistoryPages);
    ui.load_whole_history();
    ui.frame();
    let header = ui.label("worked-0").unwrap_or_default();
    assert!(
        header.starts_with("Working for"),
        "the turn's header: {header}"
    );
    ui.shot("running");
}
