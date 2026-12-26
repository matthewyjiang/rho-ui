//! What the user entered on a surface and hasn't sent comes back, as an
//! unsent message does ([`super::unsent`]).

use rho_ui_core::{fake_daemon::StreamPart, surface::Target};
use serde_json::{json, Value};

use super::{
    surfaces::{BASIC_CATALOG, RHO_CATALOG},
    *,
};
use crate::{
    surface_view::{element_id, Part},
    unsent::Unsent,
};

/// The messages that make the surface "board": two questions, a thing to do,
/// a note and a button that sends them all.
pub(super) fn board() -> Vec<Value> {
    let item = |id: &str, title: &str| {
        json!({"id": id, "component": "Collapsible", "@catalogId": RHO_CATALOG,
            "title": title, "actions": [format!("{id}_choice")], "content": "more"})
    };
    let picker = |id: &str| {
        json!({"id": format!("{id}_choice"), "component": "ChoicePicker",
            "variant": "mutuallyExclusive", "displayStyle": "chips",
            "value": {"@path": format!("/a/{id}")},
            "options": [{"label": "Yes", "value": "yes"}, {"label": "Later", "value": "later"}]})
    };
    vec![
        json!({"version": "1.0", "createSurface": {"surfaceId": "board",
        "catalogId": BASIC_CATALOG, "components": [
            {"id": "root", "component": "Column",
                "children": ["merge", "tag", "docs", "note", "send"]},
            item("merge", "Merge it?"), picker("merge"),
            item("tag", "Tag it?"), picker("tag"),
            item("docs", "Update the docs"),
            {"id": "docs_choice", "component": "CheckBox", "label": "Done",
                "value": {"@path": "/a/docs"}},
            {"id": "more", "component": "Text", "text": "More"},
            {"id": "note", "component": "TextField", "label": "Note",
                "value": {"@path": "/note"}},
            {"id": "send", "component": "Button", "child": "send_label",
                "action": {"event": {"name": "answers", "context": {"a": {"@path": "/a"}}}}},
            {"id": "send_label", "component": "Text", "text": "Send answers"}
        ]}}),
    ]
}

pub(super) fn option(id: &str, ix: usize) -> SharedString {
    element_id("board", Part::Option(&Target::new(id), ix))
}

fn control(id: &str) -> SharedString {
    element_id("board", Part::Control(&Target::new(id)))
}

/// Waits until "Later" is chosen for the merge, and nothing for the tag.
pub(super) fn wait_for_choice(ui: &mut Harness) {
    ui.wait_until("the choice", |window, _, _| {
        let chosen = |id| {
            let option = window.try_find(option(id, 1));
            option.is_some_and(|option| option.checked() == Some(true))
        };
        chosen("merge_choice") && !chosen("tag_choice")
    });
}

/// Opens a session whose turn shows the board, and chooses "Later" for the
/// merge.
fn choose_on_a_board(name: &'static str) -> (Harness, SessionId) {
    let mut ui = Harness::start(name, Script::default());
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("the streaming turn", |session| session.state().is_busy());
    let session = ui.session().id().clone();
    ui.fake()
        .stream(&session, StreamPart::Surface("ask", "board", &board()));
    let later = option("merge_choice", 1);
    ui.wait_until("the board", |window, _, _| {
        is_visible(window, later.clone())
    });
    ui.act(|window, cx| window.click(later, cx));
    wait_for_choice(&mut ui);
    (ui, session)
}

/// Has the daemon replay the whole conversation.
fn replay_whole(ui: &mut Harness, session: &SessionId) {
    let before = ui.fake().attaches(session.as_str());
    ui.fake().fall_behind_for_good(session);
    ui.wait_for_daemon("it attached again", |fake| {
        fake.attaches(session.as_str()) > before
    });
    ui.wait_for_session("the replay", |session| !session.is_replaying());
}

fn end_turn(ui: &mut Harness, session: &SessionId) {
    ui.fake().stream(session, StreamPart::Done(""));
    ui.wait_for_session("the turn's end", |session| {
        session.state() == &RunState::Idle
    });
}

/// Starts the app again and opens `session`.
fn start_again(ui: Harness, name: &'static str, session: &SessionId) -> Harness {
    let mut ui = ui.reopen(name);
    let row = SharedString::from(format!("session-local-{}", session.as_str()));
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, row.clone())
    });
    ui.act(|window, cx| window.click(row, cx));
    ui.wait_for_session("its history", |session| !session.is_replaying());
    ui
}

fn send(ui: &mut Harness, session: &SessionId) {
    ui.act(|window, cx| window.click(control("send"), cx));
    ui.wait_for_daemon("the choices arrived", |fake| {
        fake.surface_actions(session).len() == 1
    });
}

/// How many inputs the database keeps for `session`.
fn kept(ui: &Harness, session: &SessionId) -> usize {
    let key = SessionKey::new(MachineId::local(), session.clone());
    let kept = Unsent::load(ui.state.clone()).session(&key);
    kept.map_or(0, |kept| kept.inputs.len())
}

/// Choices not sent yet are there after the daemon replays the whole
/// conversation and after the app starts again, and go with Send.
#[test]
fn unsent_choices_come_back_until_they_are_sent() {
    let (mut ui, session) = choose_on_a_board("unsent-choices");
    ui.act(|window, cx| window.click(control("docs_choice"), cx));
    replay_whole(&mut ui, &session);
    wait_for_choice(&mut ui);

    end_turn(&mut ui, &session);
    let mut ui = start_again(ui, "unsent-choices-back", &session);
    wait_for_choice(&mut ui);
    shots(&mut ui, "back");
    send(&mut ui, &session);
    assert_eq!(
        ui.fake().surface_actions(&session)[0].action["action"]["context"],
        json!({"a": {"merge": ["later"], "docs": true}})
    );
    ui.poll(
        WAIT,
        "the database to forget them",
        |ui| {
            ui.settle();
            kept(ui, &session) == 0
        },
        Harness::labels_seen,
    );
}

/// A choice the session took is no longer unsent, but stays on its locked
/// control until the turn ends, also over a replay of the whole conversation.
#[test]
fn a_sent_choice_shows_over_a_replay_while_it_is_locked() {
    let (mut ui, session) = choose_on_a_board("sent-choices");
    send(&mut ui, &session);
    ui.settle();
    replay_whole(&mut ui, &session);
    wait_for_choice(&mut ui);
    let is_open = |window: &Window, id: &str| {
        let option = window.find(option(id, 1));
        option.disabled() != Some(true)
    };
    ui.act(|window, _| {
        assert!(!is_open(window, "merge_choice"));
        assert!(is_open(window, "tag_choice"));
    });
    end_turn(&mut ui, &session);
    ui.wait_until("the turn's end", |window, _, _| {
        is_open(window, "merge_choice")
    });
    ui = start_again(ui, "sent-choices-back", &session);
    ui.act(|window, _| {
        let chosen = window.find(option("merge_choice", 1)).checked();
        assert_ne!(chosen, Some(true), "it isn't there to send again");
    });
}

/// A long session opens without the board, which its agent then shows
/// again: the choice waited for it.
#[test]
fn a_choice_waits_for_a_surface_that_is_not_loaded() {
    let (mut ui, session) = choose_on_a_board("unsent-windowed");
    end_turn(&mut ui, &session);
    let other = json!({"version": "1.0", "createSurface": {"surfaceId": "other",
        "catalogId": BASIC_CATALOG,
        "components": [{"id": "root", "component": "Text", "text": "Other"}]}});
    ui.send("stream");
    ui.wait_for_session("the next turn", |session| session.state().is_busy());
    ui.fake()
        .stream(&session, StreamPart::Surface("later", "other", &[other]));
    end_turn(&mut ui, &session);
    ui.fake().open_from(session.as_str(), "later");
    ui.fake().hold(Answers::HistoryPages);
    let mut ui = start_again(ui, "unsent-windowed-back", &session);
    assert!(ui.session().earlier().is_some(), "opened without the board");
    ui.settle();
    assert_eq!(kept(&ui, &session), 1);

    ui.send("stream");
    ui.wait_for_session("the next turn", |session| session.state().is_busy());
    // As rho brings whole a surface that the client wasn't sent.
    let mut whole = vec![json!({"version": "1.0", "deleteSurface": {"surfaceId": "board"}})];
    whole.extend(board());
    ui.fake()
        .stream(&session, StreamPart::Surface("next", "board", &whole));
    wait_for_choice(&mut ui);
}
