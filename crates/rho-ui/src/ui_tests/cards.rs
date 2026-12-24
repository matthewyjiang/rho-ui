//! The timeline rail the cards rho sends between replies sit on.

use std::time::Duration;

use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{Modifiers, SharedString};
use rho_ui_core::{
    fake_daemon::{FakeCard, Script, Started, CARDS},
    Entry, LinkedPullRequest, Notice, NoticeTone, NotificationId, PullRequestId,
    PullRequestLinkOrigin, RunState, Session, SessionId, Urgency,
};

use super::{is_visible, linked_pr, select_past_view::clicks_at, Harness};
use crate::{
    desktop::Handed,
    machines::{MachineId, SessionKey},
    rail,
    right_panel::PanelLayout,
    time,
    transcript::Ix,
};

/// The cards in `session`, with their entries.
fn cards(session: &Session) -> Vec<(usize, Notice)> {
    let entries = session.entries().iter().enumerate();
    entries
        .filter_map(|(ix, entry)| match entry {
            Entry::Notice(notice) => Some((ix, notice.clone())),
            _ => None,
        })
        .collect()
}

/// Row `n` of the card whose elements' IDs start with `key`.
fn line(key: &str, n: usize) -> SharedString {
    SharedString::from(format!("{key}-line-{n}"))
}

/// How each row of entry `ix`'s card reads on the rail: its dot and text
/// come of these.
fn looks(ix: usize, notice: &Notice) -> Vec<(Urgency, NoticeTone)> {
    let card = rail::Card::of(Ix::first(ix), &rail::Railed::Card(notice));
    card.lines
        .iter()
        .map(|line| (line.urgency, line.tone))
        .collect()
}

/// Has rho link PR 99 to session `old` once rho-ui has listed its pull
/// requests, and returns the PR. Nothing follows `old` yet, so no event
/// says so, and the next list is a minute away on a clock the test doesn't
/// move.
fn link_after_first_list(ui: &mut Harness, old: &SessionKey) -> PullRequestId {
    ui.wait_until("the saved sessions' PRs, listed", |window, cx, app| {
        is_visible(window, "session-local-old") && app.pull_requests().read(cx).of(old).is_some()
    });
    // rho tells of the PRs its agent watches, which links them.
    let pr = PullRequestId::new("github.com", "matthewyjiang", "Rho-UI", 99);
    let url = "https://github.com/matthewyjiang/Rho-UI/pull/99";
    let link = LinkedPullRequest::new(pr.clone(), url, PullRequestLinkOrigin::Agent, 1_767_258_000);
    ui.fake()
        .edit_pull_requests(&old.id, |set| set.linked.push(link));
    pr
}

/// The rail's times show only while the pointer is on their row: with it
/// off the rail, neither a card's nor the fold's shows, and on the card's
/// row, its time does, which says `failed`, the card's time, in full, to
/// the second rho saved, on its own hover.
fn times_show_on_hover(ui: &mut Harness, failed: chrono::DateTime<chrono::Utc>) {
    ui.act(|window, _| {
        for time in ["card-n-test-time", "rail-fold-card-n-pr-102-time"] {
            assert!(!is_visible(window, time), "{time} shows off hover");
        }
    });
    ui.act(|window, cx| {
        let row = window.find(line("card-n-test", 0)).bounds().center();
        window.pointer_move(row, None, cx);
    });
    ui.frame();
    ui.act(|window, cx| {
        assert!(
            is_visible(window, "card-n-test-time"),
            "the row shows its time"
        );
        let time = window.find("card-n-test-time");
        assert_eq!(time.label(), Some(time::stamp(failed).as_str()));
        window.pointer_move(time.bounds().center(), None, cx);
    });
}

/// A conversation opened again shows its cards as rho saved them: each at
/// the time it happened, to the second, as rho's file keeps it; one row
/// for each event a card tells of, each as urgent and in the tone rho gives
/// its event rather than the card's; and past the first few rows, the cards
/// that don't need the user fold behind one row, whatever tone rho gave them,
/// while a peer's question, toned a warning, shows. A pull request's chip
/// shows it in the panel, though rho linked it after rho-ui last listed
/// the session's pull requests, and a session a card is about opens from
/// its row.
#[test]
fn replayed_cards_keep_their_times_and_fold_by_urgency() {
    let script = Script {
        old_cards: true,
        ..Script::default()
    };
    let mut ui = Harness::start("rail-replayed", script);
    let old = SessionId::from("old");
    let old_key = SessionKey::new(MachineId::local(), old.clone());
    let pr = link_after_first_list(&mut ui, &old_key);
    ui.click("session-local-old");
    ui.wait_for_session("the replayed cards", |session| {
        !session.is_replaying() && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let session = ui.session();
    let cards = cards(&session);
    assert_eq!(cards.len(), CARDS.len(), "every card is in the transcript");
    for ((_, notice), card) in cards.iter().zip(&CARDS) {
        assert_eq!(notice.id().map(NotificationId::as_str), Some(card.id));
        let live = ui
            .fake()
            .card_time(&old, card.id)
            .expect("the fake sent it");
        let saved = i64::try_from(live / 1_000 * 1_000).expect("a time in range");
        assert_eq!(
            notice.arrived().map(|at| at.timestamp_millis()),
            Some(saved),
            "card {} replays the time rho saved",
            card.id
        );
    }

    // `CARDS` says why: the first three cards fill the rows that always
    // show, as the pull requests' take two each, so the merge after them
    // folds with the comments, toned as an accent, and the routine news;
    // the question shows though it comes past them.
    let folded = ["n-pr-102", "n-pr-101", "n-pr-2040", "n-sweep"];
    let key = |card: &FakeCard| format!("card-{}", card.id);
    let (shown, hidden): (Vec<&FakeCard>, Vec<&FakeCard>) =
        CARDS.iter().partition(|card| !folded.contains(&card.id));
    let shown_rows: usize = shown.iter().map(|card| card.items.len().max(1)).sum();
    assert_eq!(shown_rows, rail::FOLD_AFTER + 2);
    // A card toned a warning for the watch that stopped draws its new
    // comments in their own tone, and the watch as the routine news it is.
    // The card's own tone differs from the comments', so this tells a row
    // in its item's tone from one in its card's.
    let (ix, mixed) = &cards[2];
    assert_eq!(mixed.id().map(NotificationId::as_str), Some("n-pr-103"));
    assert_eq!(mixed.tone(), NoticeTone::Warning);
    assert_eq!(
        looks(*ix, mixed),
        [
            (Urgency::Notable, NoticeTone::Accent),
            (Urgency::Routine, NoticeTone::Warning)
        ]
    );
    ui.wait_until("each shown card's rows, and the fold", |window, _, _| {
        is_visible(window, "rail-fold-card-n-pr-102")
            && shown
                .iter()
                .all(|card| (0..card.items.len()).all(|n| is_visible(window, line(&key(card), n))))
    });
    ui.act(|window, _| {
        for card in &shown {
            let past = line(&key(card), card.items.len());
            assert!(
                window.try_find(past).is_none(),
                "{}: a row per item",
                card.id
            );
        }
        for card in &hidden {
            assert!(
                !is_visible(window, line(&key(card), 0)),
                "{} folds",
                card.id
            );
        }
    });
    let failed = cards[0].1.arrived().expect("a replayed time");
    times_show_on_hover(&mut ui, failed);
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
    ui.shot("replayed");

    // The chip opens the panel only for a PR of the session's tree, as rho-ui
    // has it: opening the session followed it, which listed its PRs again.
    ui.wait_until("the session's linked PR", |_, cx, app| {
        let prs = app.pull_requests().read(cx);
        prs.of(&old_key).is_some_and(|set| set.link(&pr).is_some())
    });
    // A drag across the chip selects its text instead.
    let chip = ui.bounds_of("card-n-pr-99-chip-0");
    ui.select_and_copy(chip);
    ui.act(|window, cx| {
        assert!(!is_visible(window, "panel-tab-pull-request"), "no PR");
        window.click("card-n-pr-99-chip-0", cx);
    });
    ui.wait_for_panel();
    ui.wait_until("the PR in the panel", |window, cx, _| {
        PanelLayout::get(cx) && is_visible(window, "panel-tab-pull-request")
    });
    ui.wait_for_daemon("the card's PR asked for", |fake| {
        fake.pull_requests_shown(&old).last() == Some(&Some(pr.clone()))
    });

    ui.click("pr-back");
    ui.act(|window, cx| window.input("missing", cx));
    ui.wait_for_label("pr-no-match", "No matching pull requests");
    check_childs_chip(&mut ui);
    check_narrow_rail(&mut ui);
}

/// The chip of a PR that only a session `old` started links opens in its
/// panel too, and in the browser with a modifier held.
fn check_childs_chip(ui: &mut Harness) {
    let mut link = linked_pr("github.com", 103, "Wait less", PullRequestLinkOrigin::Agent);
    "example".clone_into(&mut link.id.owner);
    "distributed-notification-delivery-service-integration-tests".clone_into(&mut link.id.name);
    let child = SessionKey::local("child");
    ui.fake()
        .start_session("old", "child", "Fix the review", Started::Idle);
    ui.fake()
        .edit_pull_requests(&child.id, |set| set.linked.push(link));
    ui.wait_until("the child's PR", |_, cx, app| {
        let prs = app.pull_requests().read(cx);
        prs.of(&child).is_some_and(|set| !set.linked.is_empty())
    });
    ui.click("card-n-pr-103-chip-0");
    ui.wait_for_label("pull-request-owner", "Fix the review");

    let chip = ui.bounds_of("card-n-pr-103-chip-0").center();
    assert_eq!(*ui.handed.borrow(), []);
    clicks_at(ui, chip, Modifiers::control(), 1);
    let page = "https://github.com/example/distributed-notification-delivery-service-integration-tests/pull/103";
    assert_eq!(*ui.handed.borrow(), [Handed::Page(page.to_owned())]);
}

/// Beside the PR panel, even a long repository leaves room for news,
/// and a question's session can still be opened.
fn check_narrow_rail(ui: &mut Harness) {
    super::scale_window(ui, 100, (900., 800.));
    ui.act(|window, cx| {
        let comments = window.find(line("card-n-pr-103", 0)).bounds();
        let repo = window.find("card-n-pr-103-chip-0").bounds();
        assert!(
            repo.right() <= comments.center().x,
            "the long repo leaves room for the event"
        );

        let row = window.find(line("card-n-question", 0)).bounds().center();
        window.pointer_move(row, None, cx);
    });
    ui.click("card-n-question-open-0");
    ui.wait_for_session("the session the question is from", |session| {
        session.id().as_str() == "s1"
    });
}

/// Cards from a rho that sends no times and doesn't say what they are
/// about still sit on the rail, one row each, titled, at the time they
/// came: past the first few, those toned as routine news fold behind one
/// row, which unfolds them on a click, and an error or an accent never
/// does. A card's row opens its body under it on a click, and a drag
/// across it selects its text instead.
#[test]
fn an_older_rhos_cards_sit_on_the_rail_by_their_tone() {
    let mut ui = Harness::start("rail", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    ui.send("older cards");
    ui.wait_for_session("the answer after the cards", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let session = ui.session();
    let cards = cards(&session);
    assert_eq!(cards.len(), CARDS.len(), "every card is in the transcript");
    assert!(
        cards.iter().all(|(_, card)| card.arrived().is_some()),
        "a card that came live has the time it came"
    );
    let key = |ix: usize| format!("card-{ix}");
    // By tone, the peer's question, a warning, and the new commits fold;
    // the accents show.
    let folded = [cards[4].0, cards[6].0];
    let fold = SharedString::from(format!("rail-fold-{}", key(folded[0])));
    ui.wait_until("the cards that show, and the fold", |window, _, _| {
        is_visible(window, fold.clone())
            && cards
                .iter()
                .filter(|(ix, _)| !folded.contains(ix))
                .all(|(ix, _)| is_visible(window, line(&key(*ix), 0)))
    });
    ui.act(|window, _| {
        for (ix, _) in &cards {
            assert!(
                window.try_find(line(&key(*ix), 1)).is_none(),
                "card {ix}: one row"
            );
        }
        for ix in folded {
            assert!(
                !is_visible(window, line(&key(ix), 0)),
                "card {ix} is folded"
            );
        }
    });
    // The model answers after the cards as a turn of their own, opened
    // with its wake, as the conversation replays.
    let after = cards[cards.len() - 1].0 + 1;
    assert!(matches!(session.entries()[after], Entry::Wake(_)));
    ui.shot("folded");

    ui.click(fold.to_string().leak());
    ui.wait_until("every card, unfolded", |window, _, _| {
        cards
            .iter()
            .all(|(ix, _)| is_visible(window, line(&key(*ix), 0)))
            && !is_visible(window, fold.clone())
    });
    let failed = cards[0].0;
    let row = line(&key(failed), 0);
    let detail = SharedString::from(format!("{}-detail", key(failed)));
    // A drag across a row selects its text, which copies, rather than
    // opening its body.
    let bounds = ui.bounds_of(row.clone());
    let copied = ui.select_and_copy(bounds);
    let text = rail::Card::of(Ix::first(failed), &rail::Railed::Card(&cards[0].1)).lines[0]
        .text
        .to_string();
    assert!(
        copied.as_ref().is_some_and(|copied| copied.contains(&text)),
        "copied {copied:?}"
    );
    ui.act(|window, _| {
        assert!(!is_visible(window, detail.clone()), "the drag left it shut");
    });
    ui.click(row.to_string().leak());
    ui.wait_until("the failure's body", |window, _, _| {
        is_visible(window, detail.clone())
    });
    ui.shot("unfolded");
}
