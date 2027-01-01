//! What a session was told, as lines in its transcript: messages from other
//! sessions and Rho's news.

use rho_ui_core::{
    fake_daemon::{
        tree_start, tree_turn, Answers, Delivered, FakeCard, FakeSubject, Script, ANSWERED, CARDS,
    },
    Entry, Origin, RhoNotice, SessionId,
};

use super::{
    narrow_window::{finger, finger_at, TAP},
    *,
};
use crate::transcript::moves::{Move, MoveKind};

const SCROLL: (&str, &str) = ("w1", "Fix the scrolling");
const MENU: (&str, &str) = ("w2", "Close the menu");

fn from(of: (&str, &str), text: &'static str) -> Delivered<'static> {
    let origin = Origin::Session {
        id: of.0.into(),
        title: Some(of.1.to_owned()),
        on: None,
    };
    Delivered::Message(origin, text)
}

fn tell(to: (&'static str, &'static str)) -> Delivered<'static> {
    Delivered::Tell("prompt", to, "Go on.", Ok(()))
}

fn card(id: &str) -> &'static FakeCard {
    CARDS.iter().find(|card| card.id == id).expect("a card")
}

/// Every line of what was told or sent, by the entry it is at.
fn lines(ui: &mut Harness) -> Vec<(usize, String)> {
    ui.settle();
    let entries = ui.session().entries().len();
    let mut lines = Vec::new();
    for ix in 0..entries {
        for kind in ["messaged", "from", "news", "posted"] {
            let id = ui.entry_id(kind, ix);
            lines.extend(ui.label(id).map(|label| (ix, label)));
        }
    }
    lines
}

fn open_first(name: &'static str) -> (Harness, SessionId) {
    let mut ui = Harness::start(name, Script::default());
    ui.wait_until("the session", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("its messages", |session| !session.is_replaying());
    // The list draws only what is in view.
    scale_window(&mut ui, 100, (1000., 2400.));
    (ui, "s1".into())
}

/// The lines a turn that is told `delivered` adds, by its entries.
fn told(
    ui: &mut Harness,
    id: &SessionId,
    delivered: &[Delivered<'_>],
    reply: &str,
) -> Vec<(usize, String)> {
    let start = ui.session().entries().len();
    ui.fake().deliver_messages(id, delivered, reply);
    ui.wait_for_session("the turn", |session| {
        session.entries().len() > start && !session.state().is_busy()
    });
    let lines = lines(ui).into_iter();
    lines
        .filter_map(|(ix, line)| Some((ix.checked_sub(start)?, line)))
        .collect()
}

fn line(ix: usize, said: &str) -> (usize, String) {
    (ix, said.to_owned())
}

/// "Message from" is only for a session that got no reply in the turn its
/// message came in; one that did has one line with it, where that came in,
/// whatever came between.
#[test]
fn a_reply_joins_the_message_it_answers() {
    let (mut ui, id) = open_first("told-replies");
    let work = Delivered::Tool("cargo test");
    let turn = [
        from(SCROLL, "Done."),
        work.clone(),
        tell(SCROLL),
        from(SCROLL, "Thanks."),
        tell(SCROLL),
    ];
    assert_eq!(
        told(&mut ui, &id, &turn, "It goes on."),
        [line(0, "Messaged Fix the scrolling")]
    );
    assert_eq!(
        told(&mut ui, &id, &[from(MENU, "Done.")], "Good."),
        [line(0, "Message from Close the menu")]
    );
    let turn = [
        from(SCROLL, "Done."),
        from(MENU, "A question."),
        work,
        tell(MENU),
    ];
    assert_eq!(
        told(&mut ui, &id, &turn, "Answered."),
        [
            line(0, "Messaged Close the menu"),
            line(0, "Message from Fix the scrolling"),
        ]
    );
    ui.shot("lines");
    // One of a later turn stands alone, and so does what came after it.
    let turn = [Delivered::Prompt("Tell it."), tell(SCROLL)];
    assert_eq!(
        told(&mut ui, &id, &turn, "Told."),
        [line(1, "Messaged Fix the scrolling")]
    );
}

/// Rho's news is one line for what came together, what needs the person
/// first, and lists its parts; one opens its story. A restart's note is none
/// of it.
#[test]
fn news_that_came_together_is_one_line() {
    let (mut ui, id) = open_first("told-news");
    let job = FakeCard {
        id: "n-job",
        title: "Failed (exit 101) · cargo test",
        subject: FakeSubject::Process("p1"),
        body: "One test failed.",
        ..*card("n-test")
    };
    let restart = Delivered::Message(Origin::Rho(RhoNotice::Restart), "Go on.");
    let turn = [
        Delivered::Card(card("n-pr-102")),
        Delivered::Card(card("n-pr-2040")),
        Delivered::Card(&job),
        restart,
        Delivered::Tool("cargo test"),
    ];
    let lines = told(&mut ui, &id, &turn, "Fixed.");
    let [(_, news)] = &*lines else {
        panic!("one line: {lines:?}");
    };
    let parts: Vec<_> = news.split(", ").collect();
    assert_eq!(parts.len(), 3, "{news}");
    assert_eq!(parts[0], job.items[0].3, "what failed comes first");
    let start = ui.session().entries().len() - 6;
    ui.click(format!("news-{start}").leak());
    ui.settle();
    ui.shot("list");
    click_label(&mut ui, job.items[0].3);
    ui.wait_until("the story", |window, _, _| is_visible(window, "said-0"));
    ui.settle();
    let story = ui.label("said-0").unwrap_or_default();
    assert!(story.contains(job.body), "{story}");
    ui.shot("story");
    ui.act(|window, _| {
        assert_eq!(
            window.find("said-1").label(),
            Some("Fixed."),
            "what came of it"
        );
        // Rho no longer has its output.
        assert!(window.try_find("messages-open-session").is_none());
    });
}

/// News that came as a turn began stays once its steps fold, also after an
/// answer that came with it.
#[test]
fn news_after_an_answer_stays_as_the_steps_fold() {
    let (mut ui, id) = open_first("told-after-answer");
    let turn = [
        Delivered::Prompt("Go on."),
        Delivered::Card(&ANSWERED),
        Delivered::Card(card("n-pr-2040")),
        Delivered::Tool("cargo test"),
    ];
    let lines = told(&mut ui, &id, &turn, "Noted.");
    assert!(matches!(&*lines, [(2, _)]), "{lines:?}");
}

/// The news of a job, one of two that a card tells of, opens its own story and
/// its output, which Rho still has once the agent got the result.
#[test]
fn a_jobs_news_opens_its_output() {
    let mut ui = Harness::start("told-job", Script::default());
    ui.open_draft();
    ui.send("background");
    ui.wait_for_session("its job", |session| {
        session.state() == &RunState::Idle && !session.background().is_empty()
    });
    let id = SessionId::from("new-1");
    let session = ui.session();
    let job = session.background()[0].id().key();
    let job: &'static str = job.expect("it is a process").1.to_owned().leak();
    ui.fake()
        .write_process(&id, ProcessStream::Stdout, "All 9 tests passed\n");
    ui.fake().finish_background_held(&id, 0);
    let other = card("n-test");
    told(&mut ui, &id, &[Delivered::Card(other)], "It failed.");
    let [(outcome, urgency, tone, said)] = *other.items else {
        panic!("one item");
    };
    let both = FakeCard {
        id: "n-both",
        subject: FakeSubject::Processes(vec!["p-3", job].leak()),
        items: vec![
            (outcome, urgency, tone, said),
            (outcome, urgency, tone, "Exited 0 · sleep 30"),
        ]
        .leak(),
        body: "Both ended.",
        ..*other
    };
    let start = ui.session().entries().len();
    let lines = told(&mut ui, &id, &[Delivered::Card(&both)], "It passed.");
    let [(at, _)] = &*lines else {
        panic!("one line: {lines:?}");
    };
    ui.click(format!("news-{}", start + at).leak());
    ui.settle();
    click_menu_item(&mut ui, "Exited 0 · sleep 30");
    ui.settle();
    let first = ui.label("said-0").unwrap_or_default();
    assert!(first.contains(both.body), "{first}");
    ui.act(|window, _| window.activate_window());
    ui.click_into_panel("messages-open-session");
    let line = process_line(0);
    ui.wait_until("its output", |window, _, _| {
        is_visible(window, line.clone())
    });
    assert_eq!(ui.label(line).as_deref(), Some("All 9 tests passed"));
}

/// On a phone a finger's tap opens a line, a part a line lists, and shuts
/// what it opened.
#[test]
fn a_tap_opens_a_line_and_what_it_lists() {
    let (mut ui, id) = open_first("told-taps");
    scale_window(&mut ui, 100, (390., 844.));
    let start = ui.session().entries().len();
    let turn = [
        from(SCROLL, "Done."),
        Delivered::Card(card("n-test")),
        Delivered::Card(card("n-pr-102")),
    ];
    told(&mut ui, &id, &turn, "Good.");
    let line = |kind| -> &'static str { format!("{kind}-{start}").leak() };
    let story = |ui: &mut Harness| {
        ui.wait_until("the story", |window, _, _| is_visible(window, "said-0"));
        ui.settle();
        let said = ui.label("said-0").unwrap_or_default();
        finger(ui, "messages-close", TAP);
        ui.act(|window, _| assert!(window.try_find("messages-close").is_none()));
        said
    };
    finger(&mut ui, line("from"), TAP);
    assert_eq!(story(&mut ui), "Done.");

    finger(&mut ui, line("news"), TAP);
    let job = card("n-test");
    let mut at = None;
    ui.act(|window, _| {
        let part = window.try_find_by_label(job.items[0].3);
        at = part.map(|part| part.bounds().center());
    });
    finger_at(&mut ui, at.expect("the job in the list"), TAP);
    let said = story(&mut ui);
    assert!(said.contains(job.body), "{said}");
}

/// In a bot's chat a line stands only over what the bot wrote: a turn that
/// said nothing leaves its news to the next one that did.
#[test]
fn a_bots_chat_is_told_nothing_while_the_bot_says_nothing() {
    let (mut ui, id) = bot::open_chat("told-bot");
    scale_window(&mut ui, 100, (1000., 1600.));
    let quiet = [Delivered::Card(card("n-pr-102")), Delivered::Tool("ls")];
    assert_eq!(told(&mut ui, &id, &quiet, ""), []);
    let quiet = [from(MENU, "Done.")];
    assert_eq!(told(&mut ui, &id, &quiet, ""), []);
    let says = [
        Delivered::Card(card("n-pr-2040")),
        Delivered::Post("", "Two things came in.", Ok(())),
    ];
    told(&mut ui, &id, &says, "");
    let lines = lines(&mut ui);
    let said: Vec<_> = lines.iter().map(|(_, line)| &**line).collect();
    assert_eq!(said.len(), 2, "{said:?}");
    assert_eq!(said[0], "Message from Close the menu");
    assert_eq!(said[1].split(", ").count(), 2, "{said:?}");
    ui.shot("lines");
}

/// Work hidden between two turns doesn't separate the recipients, but each
/// menu item still opens just the messages exchanged with that session.
#[test]
fn a_bots_adjacent_messages_open_separate_conversations() {
    let (mut ui, id) = bot::open_chat("told-recipients");
    let first = [
        Delivered::Prompt("Check in."),
        tell(SCROLL),
        Delivered::Tool("ls"),
    ];
    told(&mut ui, &id, &first, "");
    let second = [
        from(MENU, "Fixed."),
        tell(MENU),
        Delivered::Post("", "Done.", Ok(())),
    ];
    told(&mut ui, &id, &second, "");
    assert_eq!(lines(&mut ui).len(), 1);
    ui.shot("joined");
    for (name, first) in [(SCROLL.1, "Go on."), (MENU.1, "Fixed.")] {
        click_label(&mut ui, "Messaged 2 sessions");
        click_label(&mut ui, name);
        ui.wait_for_label("said-0", first);
        ui.click("messages-close");
    }
    bot::show_details(&mut ui);
    assert_eq!(lines(&mut ui).len(), 2);
}

/// A page of history that brings the start of a turn takes no line from the
/// turns below it.
#[test]
fn a_bots_chat_keeps_its_lines_as_older_history_comes() {
    let (mut ui, id) = bot::open_chat("told-bot-paged");
    scale_window(&mut ui, 100, (1000., 1600.));
    let posts = Delivered::Post("", "Two things came in.", Ok(()));
    // One more turn in the page, whose first is always laid out anew.
    let hello = [Delivered::Prompt("Hello."), posts.clone()];
    told(&mut ui, &id, &hello, "");
    // The step has the prompt saved apart from the call.
    let asked = Delivered::Prompt("Tell them.");
    told(
        &mut ui,
        &id,
        &[asked, Delivered::Tool("ls"), tell(SCROLL)],
        "",
    );
    let news = [Delivered::Card(card("n-pr-102")), posts.clone()];
    told(&mut ui, &id, &news, "");
    told(&mut ui, &id, &[Delivered::Prompt("Thanks."), posts], "");
    let all = lines(&mut ui);
    assert_eq!(all.len(), 2, "{all:?}");

    let call = ui.session().entries().iter().find_map(|entry| match entry {
        Entry::Tool(tool) if entry.sent_to().is_some() => Some(tool.id().to_owned()),
        _ => None,
    });
    page_in_before(&mut ui, &id, &call.expect("the call"));
    assert_eq!(lines(&mut ui), all);
}

/// Has the session read anew from its call `call` on, and what came before as
/// a page of older history.
fn page_in_before(ui: &mut Harness, id: &SessionId, call: &str) {
    ui.fake().open_from(id.as_str(), call);
    ui.fake().hold(Answers::HistoryPages);
    ui.fake().fall_behind_for_good(id);
    ui.wait_for_session("its last part", |session| {
        !session.is_replaying() && session.earlier().is_some()
    });
    ui.settle();
    ui.fake().release(Answers::HistoryPages);
    ui.wait_for_session("the rest", |session| session.earlier().is_none());
}

/// Whether a bot's first turn says anything shows only once the history
/// reaches it. The next turn has its own line then.
#[test]
fn a_bots_chat_has_the_line_after_its_first_turn() {
    let (mut ui, id) = bot::open_chat("told-bot-first");
    scale_window(&mut ui, 100, (1000., 1600.));
    let posts = Delivered::Post("", "It is done.", Ok(()));
    let hello = Delivered::Prompt("Hello.");
    let first = [hello, from(SCROLL, "Done."), posts.clone()];
    told(&mut ui, &id, &first, "");
    told(&mut ui, &id, &[from(MENU, "Done."), posts.clone()], "");
    told(&mut ui, &id, &[Delivered::Prompt("Thanks."), posts], "");
    let all = lines(&mut ui);
    assert_eq!(all.len(), 2, "{all:?}");
    let session = ui.session();
    let mut posts = session.entries().iter().filter_map(|entry| match entry {
        Entry::Tool(tool) => Some(tool.id().to_owned()),
        _ => None,
    });
    let second = posts.nth(1).expect("the second turn's post");
    page_in_before(&mut ui, &id, &second);
    assert_eq!(lines(&mut ui), all);
}

/// Find looks in what a line opens, and opens it there with the keyboard
/// still in its field. Escape closes that first.
#[test]
fn find_opens_what_a_line_stands_for() {
    let (mut ui, id) = open_first("told-find");
    let turn = [
        Delivered::Card(card("n-test")),
        from(SCROLL, "It was a quokka."),
        from(MENU, "The menu has an okapi."),
    ];
    told(&mut ui, &id, &turn, "No okapi here.");
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("quokka", cx));
    ui.settle();
    let found = |ui: &mut Harness| (ui.label("find-count"), ui.label("said-0"));
    let want = |count: &str, said: &str| (Some(count.to_owned()), Some(said.to_owned()));
    assert_eq!(found(&mut ui), want("1 of 1", "It was a quokka."));
    ui.shot("open");
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.input("okapi", cx);
    });
    ui.settle();
    assert_eq!(found(&mut ui), want("1 of 2", "The menu has an okapi."));
    // The next is in the transcript.
    ui.act(|window, cx| window.press("enter", cx));
    ui.settle();
    assert_eq!(ui.label("find-count").as_deref(), Some("2 of 2"));
    ui.act(|window, _| assert!(window.try_find("messages").is_none()));
    ui.act(|window, cx| window.press("enter", cx));
    ui.settle();
    ui.act(|window, cx| window.press("escape", cx));
    ui.settle();
    ui.act(|window, _| {
        assert!(window.try_find("messages").is_none());
        assert!(window.try_find("find-bar").is_some());
    });
}

/// History offers to rewind to before a message another session sent, but
/// not to edit it, and an Edit asked anyway does nothing: its words would go
/// out as the person's own.
#[test]
fn a_sessions_message_cannot_be_edited() {
    let mut ui = Harness::start("told-history", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_session("the replay", |session| {
        !session.is_replaying() && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let id = SessionId::from("old");
    told(&mut ui, &id, &[from(SCROLL, "Done.")], "Good.");
    let session = ui.session();
    let sent = session.entries().iter().find_map(|entry| match entry {
        Entry::User(message) if message.origin().is_some() => Some(message.id().to_owned()),
        _ => None,
    });
    let sent = sent.expect("the message");
    let tree = vec![tree_start("start"), tree_turn(&sent, "start", Some("cp"))];
    ui.fake().set_tree(&id, tree, &sent);
    // It is read again as a turn ends.
    told(&mut ui, &id, &[from(MENU, "Done too.")], "Good.");
    ui.toggle_panel_key();
    open_from_menu(&mut ui, "History");
    let row: &'static str = format!("history-row-{sent}").leak();
    ui.wait_until("the message's row", |window, _, _| is_visible(window, row));
    ui.click(row);
    let rewind: &'static str = format!("history-rewind-{sent}").leak();
    ui.wait_until("its moves", |window, _, _| is_visible(window, rewind));
    ui.act(|window, _| {
        assert!(window.try_find(format!("history-edit-{sent}")).is_none());
    });
    let edit = Move {
        prompt: SharedString::from(sent),
        kind: MoveKind::Edit,
    };
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.update(cx, |view, cx| view.take_move(&edit, window, cx));
    });
    ui.settle();
    assert_eq!(ui.composer_text(), "", "nothing put back to send");
    assert_eq!(ui.fake().tree_changes(&id), []);
}
