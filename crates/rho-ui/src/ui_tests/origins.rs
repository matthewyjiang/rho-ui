//! User messages the person didn't write, on the rail rather than in the
//! person's bubbles.

use gpui_kit::{
    px, size,
    test::{TestEventExt as _, TestWindowExt as _},
    SharedString,
};
use rho_ui_core::{
    fake_daemon::{tree_start, tree_turn, Delivered, Script, Started, CARDS, LEAD_CARDS},
    Entry, Origin, RhoNotice, RunState, Session, SessionId,
};

use super::{is_visible, open_from_menu, Harness};
use crate::transcript::moves::{Move, MoveKind};

const PR_READY: &str =
    "PR 1 is ready for review: https://github.com/lunarlab-gatech/retarget-bench/pull/1\n\n\
- Loads all 24 `open_articulated` clips from ARCTIC at the pinned commit.\n\
- `check_clips.py` passes, and fails when I corrupt an ID or a frame range.\n\n\
CI is green on `0c9769f`. Merge when you're happy.";

const RESUME_NOTE: &str = "The rho daemon restarted and interrupted your previous turn. \
Continue where you left off.";

/// On a phone Rewind belongs below the open message, never in its title.
fn phone_rewind(ui: &mut Harness, pr: &str, ix: usize) {
    let mut was = size(px(0.), px(0.));
    ui.act(|window, _| was = window.viewport_size());
    super::scale_window(ui, 100, (390., 844.));
    let line = part(pr, "line-0");
    let rewind = SharedString::from(format!("rewind-{ix}"));
    for open in [true, false, true, false] {
        super::history::tap(ui, &line);
        ui.settle();
        ui.shot(if open { "phone-open" } else { "phone-closed" });
        if open {
            ui.act(|window, _| assert!(super::is_usable(window, rewind.clone())));
            let detail = ui.bounds_of(part(pr, "detail"));
            assert!(ui.bounds_of(rewind.clone()).top() >= detail.bottom());
        } else {
            ui.act(|window, _| assert!(window.try_find(rewind.clone()).is_none()));
        }
    }
    super::scale_window(ui, 100, (was.width.into(), was.height.into()));
}

/// Worker `id`, titled `title` when it sent the message.
fn worker(id: &str, title: &str) -> Origin {
    Origin::Session {
        on: None,
        id: SessionId::from(id),
        title: Some(title.to_owned()),
    }
}

/// The ID and entry of each message in `session` that someone other than
/// the person wrote, in order.
fn not_the_persons(session: &Session) -> Vec<(String, usize)> {
    let entries = session.entries().iter().enumerate();
    entries
        .filter_map(|(ix, entry)| match entry {
            Entry::User(message) if message.origin().is_some() => {
                Some((message.id().to_owned(), ix))
            }
            _ => None,
        })
        .collect()
}

/// A message element's ID: `message-{id}-{part}`.
fn part(id: &str, part: &str) -> SharedString {
    SharedString::from(format!("message-{id}-{part}"))
}

/// Delivers `delivered` to the lead, "old", in one daemon turn, and waits
/// for the reply that ends it.
fn deliver(ui: &mut Harness, delivered: &[Delivered<'_>], reply: &'static str) {
    ui.fake()
        .deliver_messages(&SessionId::from("old"), delivered, reply);
    ui.wait_for_session(reply, |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(m)) if m.text() == reply)
    });
    ui.settle();
}

/// A message another session sent, or rho wrote, shows as a row on the
/// rail, not as the person's bubble: a worker's names it on a chip that
/// opens it, and opens its whole text on a click; it offers a rewind to
/// before it, but no Edit. Past the run's first rows, cards fold, but a
/// worker's message never does.
#[test]
fn a_message_the_person_did_not_write_sits_on_the_rail() {
    let mut ui = Harness::start("origins", Script::default());
    ui.fake()
        .start_session("old", "w1", "ARCTIC loader", Started::Idle);
    ui.fake()
        .start_session("old", "w2", "TACO loader", Started::Idle);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_session("the replay", |session| {
        !session.is_replaying() && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });

    // A worker's message: a row with its chip, not a bubble.
    deliver(
        &mut ui,
        &[Delivered::Message(worker("w1", "ARCTIC loader"), PR_READY)],
        "PR 1 looks right. Merged it.",
    );
    let (pr, pr_ix) = not_the_persons(&ui.session())[0].clone();
    assert!(
        matches!(&ui.session().entries()[pr_ix], Entry::User(m) if m.text() == PR_READY),
        "the message keeps its whole text"
    );
    ui.act(|window, _| {
        assert!(is_visible(window, part(&pr, "line-0")), "its row");
        assert!(is_visible(window, part(&pr, "chip-0")), "its sender");
        assert!(
            window.try_find(format!("user-{pr_ix}")).is_none(),
            "no bubble"
        );
    });
    ui.shot("worker");

    // Its row opens the whole message.
    ui.click(part(&pr, "line-0").to_string().leak());
    ui.wait_until("the whole message", |window, _, _| {
        is_visible(window, part(&pr, "detail"))
    });
    ui.settle();
    ui.shot("expanded");
    ui.click(part(&pr, "line-0").to_string().leak());

    // The tree says the message's turn took a checkpoint: the row offers
    // a rewind, read once the next turn ends.
    ui.fake().set_tree(
        &SessionId::from("old"),
        vec![tree_start("start"), tree_turn(&pr, "start", Some("cp"))],
        &pr,
    );

    // rho's own: a quiet row.
    deliver(
        &mut ui,
        &[Delivered::Message(
            Origin::Rho(RhoNotice::Restart),
            RESUME_NOTE,
        )],
        "Back. Nothing to redo.",
    );
    let (restart, _) = not_the_persons(&ui.session())[1].clone();
    ui.wait_until("the restart's row", |window, _, _| {
        is_visible(window, part(&restart, "line-0"))
    });
    ui.shot("restart");
    ui.act(|window, cx| {
        let row = window.find(part(&pr, "line-0")).bounds().center();
        window.pointer_move(row, None, cx);
    });
    ui.wait_until("the worker message's rewind", |window, _, _| {
        is_visible(window, format!("rewind-{pr_ix}"))
    });
    ui.act(|window, _| {
        assert!(
            window.try_find(format!("user-{pr_ix}-menu")).is_none(),
            "a message the person didn't write can't be asked again"
        );
    });
    no_edit_from_history(&mut ui, &pr);

    phone_rewind(&mut ui, &pr, pr_ix);
    several_in_a_row(&mut ui);

    ui.act(|window, cx| {
        window.resize(size(px(760.), px(800.)));
        window.bounds_changed(cx);
    });
    ui.settle();
    ui.shot("narrow");

    // The chip opens the session that sent the message.
    ui.click(part(&pr, "chip-0").to_string().leak());
    ui.wait_until("the worker's session", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).session().id().as_str() == "w1")
    });
}

/// Delivers several in a row: four rows of news fill what always shows,
/// then two workers' messages, then more news, which folds; the messages
/// don't.
fn several_in_a_row(ui: &mut Harness) {
    let card = |id: &str| CARDS.iter().find(|card| card.id == id).expect("a card");
    deliver(
        ui,
        &[
            Delivered::Card(&LEAD_CARDS[0]),
            Delivered::Card(&LEAD_CARDS[1]),
            Delivered::Card(card("n-pr-2040")),
            Delivered::Message(
                worker("w2", "TACO loader"),
                "Should `pour` keep the 3 xr clips? They're the only ones with a real beaker.",
            ),
            Delivered::Message(
                worker("w1", "ARCTIC loader"),
                "Pushed the `s03` fix to PR 1.",
            ),
            Delivered::Card(card("n-sweep")),
            Delivered::Card(card("n-pr-102")),
        ],
        "Answered both.",
    );
    let latest: Vec<String> = not_the_persons(&ui.session())[2..]
        .iter()
        .map(|(id, _)| id.clone())
        .collect();
    ui.wait_until("the messages, and the news folded", |window, _, _| {
        is_visible(window, "rail-fold-card-n-sweep")
            && latest
                .iter()
                .all(|id| is_visible(window, part(id, "line-0")))
    });
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "card-n-pr-102-line-0"),
            "the news after the messages folds"
        );
    });
    ui.shot("several");
}

/// The History tab offers message `pr` no Edit, and Edit asked of it
/// anyway, as by a client that drew one, does nothing: the worker's words
/// would go out as the person's own.
fn no_edit_from_history(ui: &mut Harness, pr: &str) {
    ui.toggle_panel_key();
    open_from_menu(ui, "History");
    let row: &'static str = format!("history-row-{pr}").leak();
    ui.wait_until("the message's row", |window, _, _| is_visible(window, row));
    ui.click(row);
    let rewind: &'static str = format!("history-rewind-{pr}").leak();
    ui.wait_until("its moves", |window, _, _| is_visible(window, rewind));
    ui.act(|window, _| {
        assert!(
            window.try_find(format!("history-edit-{pr}")).is_none(),
            "History offers no Edit"
        );
    });
    let edit = Move {
        prompt: SharedString::from(pr.to_owned()),
        kind: MoveKind::Edit,
    };
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.update(cx, |view, cx| view.take_move(&edit, window, cx));
    });
    ui.settle();
    assert_eq!(ui.composer_text(), "", "nothing put back to send");
    assert!(
        ui.fake().tree_changes(&SessionId::from("old")).is_empty(),
        "the conversation stays where it was"
    );
    ui.toggle_panel_key();
    ui.settle();
}
