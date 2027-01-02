//! A long session opens at its newest turns: older history pages in as
//! the user scrolls up, and for find.

use std::{collections::BTreeMap, time::Duration};

use gpui_kit::{
    component::IndexPath, point, px, test::TestWindowExt as _, App, InputEvent as _, KeyDownEvent,
    Keystroke, ListOffset, Pixels, ScrollDelta, ScrollEvent, SharedString, Window,
};

use rho_ui_core::{
    fake_daemon::{Answers, FakeDaemon, HistoryPages, LongReplies, Script, Started},
    Entry, SessionId,
};

use crate::scroll_keys::ScrollKey;

use super::{is_visible, keep, Harness, Projects, Settings, SmoothScroll};

/// Opens the saved session "old", of 20 turns, which opens at its newest
/// ones; the pages of older history wait for [`FakeDaemon::release`].
pub(super) fn open_long_session(name: &'static str) -> Harness {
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
/// turns before, until the first.
#[test]
fn a_long_session_pages_in_its_older_history_as_it_scrolls_up() {
    let mut ui = open_long_session("paging");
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
    ui.fake().release(Answers::HistoryPages);
    ui.wait_for_session("a page", |session| session.entries().len() > opened);
    ui.load_whole_history();
    ui.wait_until("no spinner", |window, _, _| {
        !is_visible(window, "older-history")
    });
    assert_eq!(questions(&mut ui), all_questions());
}

/// How far below the transcript's top the prompts, replies and steps on
/// screen start, each by how many entries the session holds from it on, which
/// older history doesn't change.
pub(super) fn places(ui: &mut Harness) -> BTreeMap<usize, Pixels> {
    let entries = ui.session().entries().len();
    let ixs = ui.on_transcript(|transcript| {
        (0..entries)
            .map(|entry| transcript.ix(entry))
            .collect::<Vec<_>>()
    });
    let mut places = BTreeMap::new();
    ui.act(|window, _| {
        let top = window.find("transcript").bounds().top();
        for ix in ixs {
            for id in ["user", "reply", "step"].map(|kind| format!("{kind}-{ix}")) {
                let row = window.try_find(SharedString::from(id));
                if let Some(row) = row.filter(gpui_kit::test::ElementSnapshot::visible) {
                    places.insert(entries - ix.now, row.bounds().top() - top);
                }
            }
        }
    });
    places
}

/// How the user scrolls as pages of older history land.
#[derive(Clone, Copy, Debug)]
pub(super) enum Scrolls {
    /// Turns the wheel, up if positive.
    Wheel(f32),
    PageUp,
    /// Not at all: a frame is drawn.
    Frame,
}

impl Scrolls {
    /// Does so; how far up that scrolls.
    fn go(self, window: &mut Window, cx: &mut App) -> Pixels {
        let view = window.find("transcript").bounds();
        match self {
            Self::Wheel(up) => {
                let turn = ScrollEvent {
                    position: view.center(),
                    delta: ScrollDelta::Pixels(point(px(0.), px(up))),
                    ..ScrollEvent::default()
                };
                window.dispatch_event(turn.to_platform_input(), cx);
                px(up)
            }
            Self::PageUp => {
                // Kit's `press` would draw a frame.
                let key = Keystroke::parse("pageup").expect("a key");
                window.dispatch_keystroke(key, cx);
                -ScrollKey::PageUp.distance(view.size.height, window)
            }
            Self::Frame => {
                window.render_frame(cx);
                Pixels::ZERO
            }
        }
    }
}

/// The item read, how far into it, and how the user scrolls before and after
/// so many pages land.
pub(super) type Case = (usize, f32, &'static [Scrolls], usize, &'static [Scrolls]);

/// Opens "old", of 60 turns, some way up with no page of older history on its
/// way: they land as [`check_landing`] says.
pub(super) fn open_paused(name: &'static str, script: Script) -> Harness {
    let mut ui = Harness::start(
        name,
        Script {
            replay_turns: 60,
            ..script
        },
    );
    open_old_paused(&mut ui);
    ui
}

/// Opens "old" at its start, with no page landing until one is asked for.
pub(super) fn open_old_paused(ui: &mut Harness) {
    // A glide would go on by the clock.
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.smooth_scroll = SmoothScroll::Off;
        settings.apply(cx);
    });
    ui.fake().history_pages(HistoryPages::Refused);
    ui.open_old_session();
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        let scroller = view.read(cx).transcript().scroller().clone();
        scroller.update(cx, |scroller, cx| scroller.scroll_to_item(0, cx));
    });
    ui.wait_until("Retry", |window, _, _| {
        is_visible(window, "older-history-retry")
    });
    ui.fake().history_pages(HistoryPages::Served);
}

/// Lands the next page of older history, with no other on its way.
pub(super) fn land_page(ui: &mut Harness) {
    let app = ui.app.clone();
    let had = ui.session().entries().len();
    ui.act(|window, cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.update(cx, |view, cx| view.land_pages(1, window, cx));
    });
    assert!(ui.session().entries().len() > had, "a page landed");
}

/// Checks that what is on screen moves by as much as the user scrolls in
/// `case`, and no more.
pub(super) fn check_landing(ui: &mut Harness, case: Case) {
    let (item_ix, into, before, pages, after) = case;
    let app = ui.app.clone();
    let view = ui
        .cx
        .update(|cx| app.read(cx).active_session().expect("a session is open"));
    ui.cx.update(|cx| {
        let scroller = view.read(cx).transcript().scroller().clone();
        let read = ListOffset {
            item_ix,
            offset_in_item: px(into),
        };
        scroller.update(cx, |scroller, cx| scroller.scroll_to_offset(read, cx));
    });
    ui.frame();
    let was = places(ui);
    let mut up = Pixels::ZERO;
    ui.act(|window, cx| {
        for scrolls in before {
            up += scrolls.go(window, cx);
        }
        view.update(cx, |view, cx| view.land_pages(pages, window, cx));
        for scrolls in after {
            up += scrolls.go(window, cx);
        }
    });
    let is = places(ui);
    let moved: Vec<Pixels> = was
        .iter()
        .filter_map(|(row, was)| Some(*is.get(row)? - *was))
        .collect();
    assert!(!moved.is_empty(), "{case:?}: nothing stayed on screen");
    assert!(
        moved.iter().all(|moved| (*moved - up).abs() < px(0.5)),
        "{case:?}: the rows moved by {moved:?}, not {up:?}"
    );
}

/// [`check_landing`], and the entries that landed.
fn land(ui: &mut Harness, case: Case) -> Vec<Entry> {
    let had = ui.session().entries().len();
    check_landing(ui, case);
    let session = ui.session();
    let entries = session.entries();
    entries[..entries.len() - had].to_vec()
}

/// As pages of older history land, what is on screen moves by as much as the
/// user scrolls between two frames and no more, wherever they read: on the row
/// that stands for the rest, on the work the page joins, which folds once its
/// turn's prompt is there, or below. So it does past rows never laid out, as
/// after a slow frame.
#[test]
fn a_page_of_older_history_moves_nothing_on_screen() {
    use Scrolls::{Frame, PageUp, Wheel};

    let mut ui = open_paused("paging-still", Script::default());
    let cases: [Case; 9] = [
        (0, 0., &[], 1, &[Wheel(-60.)]),
        (0, 4., &[], 1, &[Wheel(30.)]),
        (1, 10., &[], 1, &[Wheel(30.)]),
        (6, 30., &[], 1, &[Wheel(30.)]),
        (6, 30., &[Wheel(500.)], 1, &[Wheel(-400.)]),
        (6, 30., &[PageUp], 1, &[Wheel(-400.)]),
        (6, 30., &[PageUp, Frame], 1, &[Wheel(-400.)]),
        (1, 10., &[], 2, &[Wheel(30.)]),
        (40, 0., &[Wheel(900.)], 0, &[Wheel(-600.)]),
    ];
    let mut joins = false;
    for case in cases {
        let page = land(&mut ui, case);
        joins |= matches!(page.first(), Some(first) if !matches!(first, Entry::User(_)));
    }
    assert!(joins, "no page started in the middle of a turn");
}

/// A reply over 4 KiB is empty until it is parsed in the background, after
/// its page landed and was drawn: what is under it stays as it fills.
#[test]
fn a_long_reply_parsed_after_it_landed_pushes_nothing() {
    use Scrolls::Wheel;

    let script = Script {
        long_replies: LongReplies::Answers,
        ..Script::default()
    };
    let mut ui = open_paused("paging-long", script);
    // Where a page ends in its turn varies: some end with a reply.
    let mut replied = false;
    for _ in 0..6 {
        let page = land(&mut ui, (1, 0., &[], 1, &[Wheel(300.)]));
        replied |= matches!(page.last(), Some(Entry::Agent(reply)) if reply.text().len() > 4096);
    }
    assert!(replied, "no page ended with a long reply");
}

/// A jump to a prompt as its page lands reads that prompt: it stays as the
/// long reply under it is parsed.
#[test]
fn a_jump_as_a_page_lands_stays_as_what_is_under_it_fills() {
    let script = Script {
        long_replies: LongReplies::Answers,
        ..Script::default()
    };
    let mut ui = open_paused("paging-jump", script);
    let app = ui.app.clone();
    let jump = |cx: &mut App| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.update(cx, |view, cx| {
            let sent = |entry: &Entry| matches!(entry, Entry::User(_));
            let prompt = view.session().entries().iter().position(sent);
            let prompt = prompt.expect("a prompt landed");
            view.transcript().scroll_to_entry(prompt, cx);
        });
    };
    ui.act(|window, cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.update(cx, |view, cx| view.land_pages(1, window, cx));
        jump(cx);
    });
    ui.settle();
    let landed = places(&mut ui);
    // To the same prompt, with all under it parsed.
    ui.act(|_, cx| jump(cx));
    let again = places(&mut ui);
    let prompt = again.last_key_value();
    assert!(prompt.is_some(), "the prompt is in view");
    assert_eq!(landed.last_key_value(), prompt);
}

/// After a replay of the newest turns alone, over a session read further
/// back, the transcript pages back to the part of a long reply that was read.
#[test]
fn a_replay_from_later_on_goes_back_to_what_was_read() {
    let mut ui = Harness::start(
        "paging-replayed",
        Script {
            replay_turns: 20,
            long_replies: LongReplies::Answers,
            ..Script::default()
        },
    );
    ui.open_old_session();
    ui.load_whole_history();
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.update(cx, |view, cx| {
            let next = |entry: &Entry| matches!(entry, Entry::User(sent) if sent.id() == "u4");
            let next = view.session().entries().iter().position(next);
            let reply = next.expect("turn 4's prompt is loaded") - 1;
            view.transcript().scroll_to_entry(reply, cx);
        });
    });
    ui.settle();
    ui.act(|window, cx| {
        let delta = ScrollDelta::Pixels(point(px(0.), px(-300.)));
        window.scroll("session-view", delta, cx);
    });
    ui.settle();
    let first = |ui: &mut Harness| places(ui).pop_last();
    let read = first(&mut ui);
    let into = read.expect("the reply is read").1;
    assert!(into < px(-200.), "read from {into} on");

    ui.fake().fall_behind_for_good(&SessionId::from("old"));
    ui.wait_for_daemon("old attached again", |fake| fake.attaches("old") == 2);
    ui.wait_until("back at the reply", |_, cx, app| {
        app.active_session().is_some_and(|view| {
            let view = view.read(cx);
            !view.session().is_replaying() && !view.seeks_older()
        })
    });
    ui.settle();
    assert_eq!(first(&mut ui), read);
}

/// Find's next match, far down a long reply, stays in view as the replies
/// of a page that landed are parsed.
#[test]
fn a_match_found_stays_as_a_page_fills() {
    let script = Script {
        long_replies: LongReplies::Answers,
        ..Script::default()
    };
    let mut ui = open_paused("paging-match", script);
    // Find pages no history in by itself.
    ui.fake().history_pages(HistoryPages::Refused);
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("Sentence 55 of", cx));
    ui.settle();
    ui.fake().history_pages(HistoryPages::Served);

    let app = ui.app.clone();
    let top = |ui: &mut Harness| {
        ui.cx.update(|cx| {
            let view = app.read(cx).active_session().expect("a session is open");
            view.read(cx).scroll_top(cx)
        })
    };
    let window = ui.window;
    // Each draws one frame, before the page's replies are parsed.
    ui.cx
        .update_window(window, |_, window, cx| {
            let view = app.read(cx).active_session().expect("a session is open");
            view.update(cx, |view, cx| view.land_pages(1, window, cx));
        })
        .expect("window is open");
    ui.cx
        .update_window(window, |_, window, cx| {
            let enter = KeyDownEvent {
                keystroke: Keystroke::parse("enter").expect("a key"),
                is_held: false,
                prefer_character_input: false,
            };
            window.dispatch_event(enter.to_platform_input(), cx);
        })
        .expect("window is open");
    ui.fake().history_pages(HistoryPages::Refused);
    let found = top(&mut ui);
    assert!(found.1 > 0., "the match is down its reply: {found:?}");

    ui.settle();
    assert_eq!(top(&mut ui), found);
}

/// Older history loads only as far as the user reads, not all of it.
#[test]
fn reading_on_leaves_the_rest_of_older_history() {
    let script = Script {
        replay_turns: 60,
        ..Script::default()
    };
    let mut ui = Harness::start("paging-some", script);
    ui.open_old_session();
    let opened = ui.session().entries().len();
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        let scroller = view.read(cx).transcript().scroller().clone();
        scroller.update(cx, |scroller, cx| scroller.scroll_to_item(0, cx));
    });
    ui.wait_for_session("a page of older history", move |session| {
        session.entries().len() > opened
    });
    for _ in 0..20 {
        ui.settle();
    }
    assert!(ui.session().earlier().is_some(), "all of it was loaded");
}

/// As the window's width changes, a long reply the view starts in wraps to
/// another height, and the prompt under it stays where it is read.
#[test]
fn a_reply_that_wraps_anew_keeps_what_is_under_it() {
    let mut ui = Harness::start(
        "narrower",
        Script {
            replay_turns: 4,
            long_replies: LongReplies::Last,
            ..Script::default()
        },
    );
    ui.open_old_session();
    ui.send("list the files");
    ui.wait_until("the turn waits", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    let sent = |entry: &Entry| matches!(entry, Entry::User(_));
    let prompt = ui.session().entries().iter().rposition(sent);
    let prompt = prompt.expect("the prompt sent");
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.smooth_scroll = SmoothScroll::Off;
        settings.apply(cx);
        let view = app.read(cx).active_session().expect("a session is open");
        view.update(cx, |view, cx| {
            view.transcript().scroll_to_entry(prompt, cx);
        });
    });
    ui.frame();
    ui.act(|window, cx| {
        Scrolls::Wheel(60.).go(window, cx);
    });
    ui.settle();
    let prompt = ui.entry_id("user", prompt);
    // Where the prompt starts, while it is in view.
    let top = |ui: &mut Harness| {
        let mut top = None;
        ui.act(|window, _| {
            let view = window.find("transcript").bounds().top();
            top = window
                .try_find(prompt.clone())
                .filter(gpui_kit::test::ElementSnapshot::visible)
                .map(|prompt| prompt.bounds().top() - view);
        });
        top
    };
    let read = top(&mut ui);
    assert!(read > Some(Pixels::ZERO), "the prompt starts in view");
    for width in [900., 760., 1100.] {
        super::scale_window(&mut ui, 100, (width, 800.));
        assert_eq!(top(&mut ui), read, "{width} px wide");
    }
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
    let wheel = |ui: &mut Harness, by: f32| {
        ui.act(|window, cx| {
            let delta = ScrollDelta::Pixels(point(px(0.), px(by)));
            window.scroll("session-view", delta, cx);
        });
        ui.settle();
    };
    // Kit tells the view when the transcript leaves the end, and not of a
    // short scroll after that. It leaves the end first, so that the scroll
    // below goes untold.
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
    let waiting = places(&mut ui);
    wheel(&mut ui, -20.);
    let away = places(&mut ui);
    assert_ne!(away, waiting, "scrolled away");

    ui.fake().release(Answers::HistoryPages);
    ui.wait_for_session("the whole history", |session| session.earlier().is_none());
    ui.settle();
    let after = places(&mut ui);
    for (row, at) in &away {
        assert_eq!(after.get(row), Some(at), "the transcript stays");
    }
}

/// A turn so long that the session opens in the middle of its work, its
/// prompt in older history, runs on once the prompt pages in: its working
/// stays open, not folded as a finished turn's.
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
    ui.act(|window, _| {
        assert!(is_visible(window, "work-summary"), "its working");
        assert!(is_visible(window, "live-line"));
    });
    ui.shot("running");
}

/// How many calls [`open_split_batch`]'s turn made at once.
const READS: usize = 100;

/// Opens a finished turn of [`READS`] parallel reads in the middle of their
/// results, their openings in older history, which waits for
/// [`FakeDaemon::release`]. Its steps show.
fn open_split_batch(name: &'static str) -> Harness {
    let fake = FakeDaemon::start(Script::default());
    fake.start_session("s1", "w9", "Read every part", Started::Working);
    fake.read_in_parallel("w9", READS);
    keep(&fake, &["s1", "old"]);
    fake.hold(Answers::HistoryPages);
    let target = fake.target();
    let mut ui = Harness::open(name, target, Some(fake), Projects::default());
    ui.search_sidebar("Read every part");
    ui.click("session-local-w9");
    ui.wait_for_session("w9 caught up", |session| {
        session.id().as_str() == "w9" && !session.is_replaying()
    });
    assert!(
        ui.session().entries().len() < READS,
        "opened in the middle of the batch"
    );
    ui.wait_until("the calls' line", |window, _, _| {
        is_visible(window, "work-summary")
    });
    ui.click("work-summary");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.settle();
    ui
}

/// A page with the openings of calls whose results show already adds no step
/// for them, and those on screen stay where they are.
#[test]
fn a_page_that_opens_calls_shown_already_moves_and_doubles_nothing() {
    let mut ui = open_split_batch("paging-split");
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        let scroller = view.read(cx).transcript().scroller().clone();
        let read = ListOffset {
            item_ix: 1,
            offset_in_item: px(60.),
        };
        scroller.update(cx, |scroller, cx| scroller.scroll_to_offset(read, cx));
    });
    ui.settle();
    let before = places(&mut ui);
    assert!(!before.is_empty(), "steps show");

    ui.fake().release(Answers::HistoryPages);
    ui.wait_for_session("the whole history", |session| session.earlier().is_none());
    ui.settle();
    let after = places(&mut ui);
    ui.act(|window, cx| {
        Scrolls::Wheel(300.).go(window, cx);
    });
    ui.settle();
    ui.shot("above");
    for (row, at) in &before {
        assert_eq!(after.get(row), Some(at), "the steps stay in place");
    }
    let session = ui.session();
    let steps = session.entries().iter();
    let steps = steps.filter(|entry| matches!(entry, Entry::Tool(_)));
    assert_eq!(steps.count(), READS);
}

/// A page that names a call among the results shown a bot's post shows the
/// post as a message, between the work before and after it.
#[test]
fn a_page_that_names_a_post_splits_the_work_around_it() {
    const POST: usize = READS - 5;
    let fake = FakeDaemon::start(Script::default());
    fake.start_session("s1", "w9", "Read every part", Started::Working);
    fake.post_in_parallel("w9", READS, POST, "Halfway there.");
    keep(&fake, &["s1", "old"]);
    fake.hold(Answers::HistoryPages);
    let target = fake.target();
    let mut ui = Harness::open("paging-split-post", target, Some(fake), Projects::default());
    ui.search_sidebar("Read every part");
    ui.click("session-local-w9");
    ui.wait_for_session("w9 caught up", |session| {
        session.id().as_str() == "w9" && !session.is_replaying()
    });
    assert!(
        ui.session().entries().len() < READS,
        "opened in the middle of the batch"
    );

    ui.fake().release(Answers::HistoryPages);
    ui.wait_for_session("the whole history", |session| session.earlier().is_none());
    ui.settle();
    let post = (ui.session().entries().iter())
        .position(|entry| matches!(entry, Entry::Tool(tool) if tool.post().is_some()))
        .expect("the post");
    let post = ui.entry_id("post", post);
    ui.wait_until("the post", |window, _, _| is_visible(window, post.clone()));
    ui.shot("posted");
}

/// Find, paging in older history, finds a call whose result showed already by
/// the name the page gives it.
#[test]
fn find_reaches_a_call_a_page_names() {
    let mut ui = open_split_batch("paging-split-find");
    ui.act(|window, cx| window.press("secondary-f", cx));
    let last = format!("src/part_{}.rs", READS - 1);
    ui.act(|window, cx| window.input(&last, cx));
    ui.fake().release(Answers::HistoryPages);
    ui.wait_for_label("find-count", "1 of 1");
}

/// A page brings the prompt, but no new steps to the open group at the top.
#[test]
fn paging_in_a_prompt_keeps_the_open_steps_in_place() {
    let fake = FakeDaemon::start(Script::default());
    fake.start_session("s1", "w9", "Read every part", Started::Working);
    fake.work("w9", 20);
    fake.stream(
        &SessionId::from("w9"),
        rho_ui_core::fake_daemon::StreamPart::Reply("Checking parts."),
    );
    fake.read_in_parallel("w9", 24);
    keep(&fake, &["s1", "old"]);
    fake.history_pages(HistoryPages::Refused);
    let target = fake.target();
    let mut ui = Harness::open("paging-work", target, Some(fake), Projects::default());
    super::scale_window(&mut ui, 100, (1200., 600.));
    ui.search_sidebar("Read every part");
    ui.click("session-local-w9");
    ui.wait_for_session("w9 caught up", |session| {
        session.id().as_str() == "w9" && !session.is_replaying()
    });
    let entries = ui.session();
    let first = entries
        .entries()
        .iter()
        .position(|e| matches!(e, Entry::Tool(tool) if tool.label().contains("part_0.rs")))
        .expect("first parallel read");
    let row = ui.entry_id("work", first);
    ui.act(|window, cx| window.within(row).click("work-summary", cx));
    ui.settle();
    super::surfaces::scroll(&mut ui, |list, cx| {
        list.scroll_to_end(cx);
    });
    ui.settle();
    super::live_line::wheel(&mut ui, 30.);
    let before = places(&mut ui);
    assert!(!before.is_empty());
    ui.fake().history_pages(HistoryPages::Served);
    while ui.session().earlier().is_some() {
        land_page(&mut ui);
    }
    ui.settle();
    assert_eq!(places(&mut ui), before);
}
