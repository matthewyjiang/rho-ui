//! A message's moves along the session's conversation tree: its versions,
//! Edit and Undo, Continue from a reply, and a rewind's dialog.

use std::time::Duration;

use gpui_kit::{
    component::message_scroller::MessageScrollerState,
    px,
    test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _},
    ClipboardEntry, ExternalPaths, InputEvent as _, ListOffset, Pixels, Point, SharedString,
    TouchEvent, TouchPhase, Window,
};
use rho_ui_core::{
    fake_daemon::{tree_handoff, tree_start, tree_turn, Answers, Script, TreeChange},
    Attachment, Entry, Prompt, RunState, SessionId, TreeNodeId, TreeRowContent,
};

use super::{
    bounds, click_menu_item, composer_attachments, is_usable, is_visible, menu_labels,
    message_enter, open_from_menu, pasted_png, Harness, Send, RED,
};

/// Opens the saved session "old", which replays two turns, prompts `u0`
/// and `u1`, with the tree `rows` and its conversation at `current`, and
/// waits for its messages to offer their moves. Returns the entries of
/// `u0`, its turn's last reply, and `u1`.
fn open_with_tree(
    name: &'static str,
    rows: Vec<rho_ui_core::SessionTreeRow>,
    current: &str,
) -> (Harness, Entries) {
    let script = Script {
        replay_turns: 2,
        ..Script::default()
    };
    let mut ui = Harness::start(name, script);
    ui.fake().set_tree(&SessionId::from("old"), rows, current);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_session("the replayed turns", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let entries = ui.session().entries().to_vec();
    let prompt = |id: &str| {
        entries
            .iter()
            .position(|entry| matches!(entry, Entry::User(message) if message.id() == id))
            .expect("the prompt replays")
    };
    let (u0, u1) = (prompt("u0"), prompt("u1"));
    let reply = (u0..u1)
        .rev()
        .find(|&ix| matches!(entries[ix], Entry::Agent(_)))
        .expect("u0's turn replies");
    let ids = Entries { u0, reply, u1 };
    // The session opens at its end: u0 is at its top.
    let app = ui.app.clone();
    let scroller = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).transcript().scroller().clone()
    });
    let moved = ui
        .cx
        .update(|cx| scroller.update(cx, |scroller, cx| scroller.scroll_to_item(0, cx)));
    assert!(moved, "the transcript has rows to scroll to");
    ui.frame();
    offers_moves(&mut ui);
    (ui, ids)
}

/// Where the replayed messages sit among the session's entries.
#[derive(Clone, Copy)]
struct Entries {
    u0: usize,
    reply: usize,
    u1: usize,
}

/// Element `{kind}-{ix}`, as of entry `ix`.
fn id(kind: &str, ix: usize) -> SharedString {
    SharedString::from(format!("{kind}-{ix}"))
}

/// Taps the middle of element `id` with a finger.
pub(super) fn tap(ui: &mut Harness, id: &SharedString) {
    let center = ui.bounds_of(id.clone()).center();
    tap_at(ui, center);
}

pub(super) fn tap_at(ui: &mut Harness, position: Point<Pixels>) {
    for phase in [TouchPhase::Started, TouchPhase::Ended] {
        ui.act(|window, cx| {
            let touch = TouchEvent {
                phase,
                position,
                ..TouchEvent::default()
            };
            window.dispatch_event(touch.to_platform_input(), cx);
        });
    }
}

/// Moves the pointer onto element `id`, as before a click on what it
/// shows on hover.
pub(super) fn hover(ui: &mut Harness, id: SharedString) {
    ui.act(|window, cx| {
        let center = window.find(id).bounds().center();
        window.pointer_move(center, None, cx);
    });
}

/// Waits until messages' menus offer their moves: they don't until the tree is
/// read again after a turn, an attach or a move.
pub(super) fn offers_moves(ui: &mut Harness) {
    ui.wait_until("the messages' moves", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).transcript().takes_moves())
    });
}

/// Opens the ⋯ menu of `message`, such as "user-0", under the pointer.
pub(super) fn open_menu(ui: &mut Harness, message: &SharedString) {
    hover(ui, message.clone());
    click(ui, SharedString::from(format!("{message}-menu")));
    ui.wait_until("the menu", |window, _, _| !menu_items(window).is_empty());
    ui.settle();
}

/// The items of the menu open, each by its label, and whether it is greyed
/// out.
pub(super) fn menu_items(window: &Window) -> Vec<(String, bool)> {
    let items = window.find_all_by_role(gpui_kit::Role::MenuItem);
    let item = |item: &gpui_kit::test::ElementSnapshot| {
        let label = item.label().unwrap_or_default().to_owned();
        (label, item.disabled() == Some(true))
    };
    items.iter().map(item).collect()
}

/// The labels in the ⋯ menu of `message`, which it opens, takes pictures of as
/// `step`, and closes again.
pub(super) fn message_menu(ui: &mut Harness, message: &SharedString, step: &str) -> Vec<String> {
    open_menu(ui, message);
    super::shots(ui, step);
    let mut labels = Vec::new();
    ui.act(|window, cx| {
        labels = menu_labels(window);
        window.press("escape", cx);
    });
    labels
}

/// Chooses `label` in the ⋯ menu of `message`, once it offers its moves.
fn choose(ui: &mut Harness, message: &SharedString, label: &str) {
    offers_moves(ui);
    open_menu(ui, message);
    click_menu_item(ui, label);
}

const EDIT: &str = "Edit";
const REWIND: &str = "Rewind files and conversation…";
const CONTINUE: &str = "Continue from this reply";

/// Clicks `id` once it takes clicks, as Undo doesn't while a move is under
/// way.
fn click(ui: &mut Harness, id: SharedString) {
    ui.wait_until(&format!("{id} to take a click"), |window, _, _| {
        is_usable(window, id.clone())
    });
    ui.act(|window, cx| window.click(id, cx));
}

/// Waits until the daemon applied `changes` to session "old".
fn wait_for_changes(ui: &mut Harness, changes: &[TreeChange]) {
    let old = SessionId::from("old");
    ui.wait_for_daemon(&format!("the changes {changes:?}"), |fake| {
        fake.tree_changes(&old) == changes
    });
}

/// Lets a dialog's entrance or exit finish.
fn settle(ui: &mut Harness) {
    ui.frame();
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
}

fn select(node: &str) -> TreeChange {
    TreeChange::Select(TreeNodeId::new(node))
}

/// A message's menu shows once Tab reaches it, with the pointer elsewhere,
/// takes the keys, and hides again once Tab leaves.
#[test]
fn a_messages_menu_works_from_the_keyboard() {
    let rows = vec![
        tree_start("start"),
        tree_turn("u0", "start", Some("cp0")),
        tree_turn("u1", "u0", None),
    ];
    let (mut ui, Entries { u0, .. }) = open_with_tree("moves-by-keyboard", rows, "u1");
    let more = SharedString::from(format!("user-{u0}-more"));
    let seen = |ui: &mut Harness| {
        ui.settle();
        let mut seen = false;
        ui.act(|window, _| seen = is_visible(window, more.clone()));
        seen
    };
    assert!(!seen(&mut ui));
    // More stops than the window has: a tripwire.
    let mut presses = 0;
    while !seen(&mut ui) {
        ui.act(|window, cx| window.press("tab", cx));
        presses += 1;
        assert!(presses < 100, "Tab never reached the menu");
    }
    ui.shot("reached");
    ui.act(|window, cx| window.press("tab", cx));
    assert!(!seen(&mut ui), "hidden once Tab leaves");
    ui.act(|window, cx| window.press("shift-tab", cx));
    // Copy, then Edit.
    for key in ["enter", "down", "down", "enter"] {
        ui.act(|window, cx| window.press(key, cx));
        ui.settle();
    }
    wait_for_changes(&mut ui, &[select("start")]);
}

/// A finger can't hover, so a message's menu is hidden until the message is
/// tapped: a tap where its button will be shows that rather than pressing it,
/// one on it then opens the menu, and one elsewhere hides it again.
#[test]
fn a_finger_sees_a_messages_menu_before_it_opens() {
    let rows = vec![
        tree_start("start"),
        tree_turn("u0", "start", None),
        tree_turn("u1", "u0", None),
    ];
    let (mut ui, Entries { u0, reply, .. }) = open_with_tree("moves-by-touch", rows, "u1");
    let button = SharedString::from(format!("user-{u0}-menu"));
    let more = SharedString::from(format!("user-{u0}-more"));
    let shows = |ui: &mut Harness| {
        ui.settle();
        let mut shows = (false, false);
        ui.act(|window, _| {
            shows = (
                is_visible(window, more.clone()),
                !menu_items(window).is_empty(),
            );
        });
        shows
    };
    assert_eq!(shows(&mut ui), (false, false));

    tap(&mut ui, &button);
    assert_eq!(shows(&mut ui), (true, false), "the tap shows the button");
    ui.shot("tapped");

    tap(&mut ui, &id("reply", reply));
    assert_eq!(shows(&mut ui), (false, false), "hidden again");

    // Nor does a tap act on what a mouse has since hidden.
    tap(&mut ui, &id("user", u0));
    assert_eq!(shows(&mut ui), (true, false), "the message shows it");
    hover(&mut ui, id("reply", reply));
    assert_eq!(shows(&mut ui), (false, false), "the mouse is elsewhere");
    tap(&mut ui, &button);
    assert_eq!(shows(&mut ui), (true, false), "it shows first");
    tap(&mut ui, &button);
    assert_eq!(shows(&mut ui), (true, true), "then it opens");
    click_menu_item(&mut ui, EDIT);
    wait_for_changes(&mut ui, &[select("start")]);
}

/// Continue from a reply selects that reply's turn, and Undo goes back to
/// where the conversation was; a prompt asked again shows "2 / 2" and its
/// arrow selects the end of the other version; Edit continues from before
/// a prompt with its text back in the composer, and its Undo takes the
/// text back. Each selects the row the user means, by the tree as it then
/// is. (The fake replays u0 and u1 whatever the tree's current row, so the
/// steps keep to rows its transcript shows.)
#[test]
fn a_message_moves_the_conversation_to_the_row_it_names() {
    // start ─ u0 ─┬─ u1b      (an older version of u1)
    //             └─ u1       (current)
    let rows = vec![
        tree_start("start"),
        tree_turn("u0", "start", Some("cp0")),
        tree_turn("u1b", "u0", None),
        tree_turn("u1", "u0", Some("cp1")),
    ];
    let (mut ui, at) = open_with_tree("session-tree", rows, "u1");
    hover(&mut ui, id("user", at.u1));
    ui.wait_until("u1's switcher", |window, _, _| {
        window.try_find(id("version", at.u1)).is_some()
    });
    offers_moves(&mut ui);
    let user = message_menu(&mut ui, &id("user", at.u0), "actions");
    assert_eq!(user, ["Copy", EDIT, REWIND]);
    let reply = message_menu(&mut ui, &id("reply", at.reply), "continue");
    assert_eq!(reply, ["Copy", CONTINUE]);
    choose(&mut ui, &id("reply", at.reply), CONTINUE);
    wait_for_changes(&mut ui, &[select("u0")]);
    ui.wait_until("the notice of the continue", |window, _, _| {
        is_visible(window, "history-notice")
    });
    click(&mut ui, "history-undo".into());
    wait_for_changes(&mut ui, &[select("u0"), select("u1")]);

    click(&mut ui, id("older", at.u1));
    wait_for_changes(&mut ui, &[select("u0"), select("u1"), select("u1b")]);

    choose(&mut ui, &id("user", at.u0), EDIT);
    let edits = [select("u0"), select("u1"), select("u1b"), select("start")];
    wait_for_changes(&mut ui, &edits);
    ui.wait_until("the notice of the edit", |window, _, _| {
        is_visible(window, "history-notice")
    });
    ui.shot("edited");
    let edited = ui.composer_text();

    click(&mut ui, "history-undo".into());
    let undone = [edits.as_slice(), &[select("u1b")]].concat();
    wait_for_changes(&mut ui, &undone);
    ui.wait_until("Undo to take the text back", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).composer_text(cx).is_empty())
    });
    assert_eq!(
        (edited.as_str(), ui.composer_text()),
        ("Question 0: what does this do?", String::new())
    );
}

/// Edit and a rewind put a message back with its image and its file, in
/// their order, naming a file that is gone, with the keyboard after its
/// text; undoing the edit takes all of it back, and leaves what was typed
/// before it.
#[test]
fn an_edited_or_rewound_message_keeps_its_attachments() {
    let mut ui = Harness::start("edit-attachments", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    let dir = tempfile::tempdir().expect("a temporary directory");
    let [kept, gone] = ["kept.pdf", "gone.pdf"].map(|name| dir.path().join(name));
    for file in [&kept, &gone] {
        std::fs::write(file, b"%PDF-1.7\n\x00\xff").expect("write a file");
    }
    ui.paste(pasted_png(320, 180, RED));
    ui.paste_entry(ClipboardEntry::ExternalPaths(ExternalPaths(
        [kept.clone(), gone.clone()].into_iter().collect(),
    )));
    ui.wait_until("all three", |window, _, _| {
        composer_attachments(window).len() == 3
    });
    // Ends in a skill's name, which the menu would offer to complete.
    let asked = "what are these? $pstack";
    ui.send(asked);
    ui.wait_until("the approval", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    let session = ui.session();
    let Some(Entry::User(message)) = session.entries().first() else {
        panic!("the prompt comes first: {:?}", session.entries());
    };
    let rows = vec![
        tree_start("start"),
        tree_turn(message.id(), "start", Some("cp0")),
    ];
    ui.fake().set_tree(session.id(), rows, message.id());
    ui.click("approval-allow-once");
    ui.wait_for_session("the turn over", |session| {
        session.state() == &RunState::Idle
    });
    std::fs::remove_file(&gone).expect("remove a file");
    ui.act(|window, cx| window.press("secondary-p", cx));

    let came_back = |ui: &mut Harness| {
        ui.wait_until("the notice", |window, _, _| {
            is_visible(window, "history-notice")
        });
        let back = active_prompt(ui);
        let [Attachment::Image(_), Attachment::File(file)] = back.attachments() else {
            panic!("the image and the file: {back:?}");
        };
        assert_eq!(file.path().as_ref(), Some(&kept));
    };
    ui.type_in("a draft");
    choose(&mut ui, &"user-0".into(), EDIT);
    came_back(&mut ui);
    ui.act(|window, cx| window.input("!", cx));
    assert_eq!(ui.composer_text(), format!("{asked}\n\na draft!"));
    ui.act(|window, cx| window.press("backspace", cx));
    click(&mut ui, "history-undo".into());
    ui.wait_until("the draft alone", |_, cx, app| {
        app.active_session().is_some_and(|view| {
            let prompt = view.read(cx).composer_prompt(cx);
            prompt.text() == "a draft" && prompt.attachments().is_empty()
        })
    });
    ui.act(|window, cx| window.press("secondary-a", cx));
    ui.act(|window, cx| window.press("backspace", cx));

    choose(&mut ui, &"user-0".into(), EDIT);
    came_back(&mut ui);
    super::shots(&mut ui, "edited");
    ui.wait_until("Undo is ready", |window, _, _| {
        is_usable(window, "history-undo")
    });
    // The menu would open to complete the name, and take Escape.
    ui.act(|window, cx| window.press("left", cx));
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("the composer empty", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).composer_prompt(cx).is_empty())
    });

    choose(&mut ui, &"user-0".into(), REWIND);
    ui.wait_until("the dialog", |window, _, _| {
        is_visible(window, "rewind-dialog")
    });
    settle(&mut ui);
    click(&mut ui, "rewind-confirm".into());
    came_back(&mut ui);
    assert_eq!(ui.composer_text(), asked);
}

/// What the active session's composer would send.
fn active_prompt(ui: &mut Harness) -> Prompt {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).composer_prompt(cx)
    })
}

/// Opens a long conversation whose earlier branches replay shorter transcripts.
fn open_edit_history() -> Harness {
    let mut ui = Harness::start(
        "edit-view",
        Script {
            replay_turns: 8,
            ..Script::default()
        },
    );
    let old = SessionId::from("old");
    let mut rows = vec![tree_start("start")];
    for n in 0..8 {
        let parent = if n == 0 {
            "start".into()
        } else {
            format!("u{}", n - 1)
        };
        rows.push(tree_turn(&format!("u{n}"), &parent, None));
    }
    ui.fake().set_tree(&old, rows, "u7");
    ui.fake().replay_before_prompt(&old, "u1", "u2");
    ui.fake().replay_before_prompt(&old, "u3", "u4");
    ui.wait_until("the saved session", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_session("the long transcript", |session| {
        matches!(session.entries().last(), Some(Entry::Agent(reply)) if reply.id() == "r7")
    });
    ui.load_whole_history();
    ui.toggle_panel_key();
    open_from_menu(&mut ui, "History");
    ui.click("history-row-u2");
    ui
}

/// Undoing Edit, or Escape over its untouched prompt, returns to the live
/// end or the exact reading position, even though selecting the earlier
/// branch removed those rows. Sending the edit follows the new turn.
#[test]
fn cancelling_an_edit_restores_the_transcript_view() {
    let mut ui = open_edit_history();
    let view = ui
        .cx
        .update(|cx| ui.app.read(cx).active_session().expect("a session is open"));
    let scroller = ui
        .cx
        .update(|cx| view.read(cx).transcript().scroller().clone());
    let viewport = |ui: &mut Harness| {
        ui.cx.update(|cx| {
            let scroll = scroller.read(cx);
            (scroll.is_following_tail(), scroll.logical_scroll_top())
        })
    };
    let middle_prompt = ui
        .session()
        .entries()
        .iter()
        .position(|entry| matches!(entry, Entry::User(prompt) if prompt.id() == "u4"))
        .expect("the middle prompt was replayed");
    let edit_middle = |ui: &mut Harness| {
        let user = ui.entry_id("user", middle_prompt);
        choose(ui, &user, EDIT);
    };
    let mut changes = Vec::new();
    for (follow, escape) in [(true, false), (false, false), (false, true)] {
        if follow {
            ui.cx
                .update(|cx| scroller.update(cx, MessageScrollerState::scroll_to_end));
            ui.frame();
        } else {
            let moved = ui.cx.update(|cx| {
                view.update(cx, |view, cx| {
                    view.transcript().scroll_to_entry(middle_prompt, cx);
                });
                scroller.update(cx, |scroller, cx| {
                    let item_ix = scroller.logical_scroll_top().item_ix;
                    scroller.scroll_to_offset(
                        ListOffset {
                            item_ix,
                            offset_in_item: px(9.),
                        },
                        cx,
                    )
                })
            });
            assert!(moved, "the middle of the long transcript exists");
            ui.frame();
        }
        let before = viewport(&mut ui);
        assert_eq!(before.0, follow, "the requested pre-edit scroll mode");
        let (parent, reply) = if follow {
            click(&mut ui, "history-edit-u2".into());
            ("u1", "r1")
        } else {
            edit_middle(&mut ui);
            ("u3", "r3")
        };
        changes.push(select(parent));
        wait_for_changes(&mut ui, &changes);
        ui.wait_for_session("the branch before the edited prompt", |session| {
            matches!(session.entries().last(), Some(Entry::Agent(last)) if last.id() == reply)
        });
        assert_ne!(viewport(&mut ui).1, before.1, "Edit changed the viewport");
        if escape {
            escape_as_another_turn_arrives(&mut ui);
        } else {
            click(&mut ui, "history-undo".into());
        }
        changes.push(select("u7"));
        wait_for_changes(&mut ui, &changes);
        ui.wait_for_session("the original branch replayed", |session| {
            !session.is_replaying() && if escape {
                session.entries().iter().any(|entry| matches!(entry, Entry::User(prompt) if prompt.text() == "cards"))
            } else {
                matches!(session.entries().last(), Some(Entry::Agent(reply)) if reply.id() == "r7")
            }
        });
        // A landing in history the replay's window left out pages it in.
        let lands = view.clone();
        ui.wait_until("the landing", move |_, cx, _| !lands.read(cx).seeks_older());
        if !follow && !escape {
            ui.shot("cancelled");
        }
        assert_eq!(
            viewport(&mut ui),
            before,
            "cancelling restores the pre-edit viewport (Escape: {escape})"
        );
    }

    edit_middle(&mut ui);
    changes.push(select("u3"));
    wait_for_changes(&mut ui, &changes);
    confirm_edit(&mut ui);
    assert!(
        viewport(&mut ui).0,
        "confirming an edit follows the new turn"
    );
    wait_for_changes(&mut ui, &changes);
}

/// The branch Undo puts back replays at rest: its newest prompt, on
/// screen before, doesn't come in again.
#[test]
fn an_undone_edit_replays_at_rest() {
    let mut ui = open_edit_history();
    // At the live end, where Undo brings the newest prompt back on screen.
    ui.cx.update(|cx| {
        let view = ui.app.read(cx).active_session().expect("a session is open");
        let scroller = view.read(cx).transcript().scroller().clone();
        scroller.update(cx, MessageScrollerState::scroll_to_end);
    });
    ui.frame();
    let mut changes = vec![select("u1")];
    click(&mut ui, "history-edit-u2".into());
    wait_for_changes(&mut ui, &changes);
    ui.wait_for_session(
        "the branch before the edited prompt",
        |session| matches!(session.entries().last(), Some(Entry::Agent(last)) if last.id() == "r1"),
    );
    click(&mut ui, "history-undo".into());
    changes.push(select("u7"));
    wait_for_changes(&mut ui, &changes);
    ui.wait_for_session("the original branch replayed", |session| {
        !session.is_replaying()
            && matches!(session.entries().last(), Some(Entry::Agent(last)) if last.id() == "r7")
    });
    let ix = message_enter::newest(&mut ui);
    let replayed = message_enter::gap(&mut ui, ix);
    ui.settle();
    assert_eq!(
        message_enter::gap(&mut ui, ix),
        replayed,
        "the prompt is at rest"
    );
}

fn escape_as_another_turn_arrives(ui: &mut Harness) {
    ui.wait_until("Undo is ready", |window, _, _| {
        is_usable(window, "history-undo")
    });
    // Escape leaves an edit the user has rewritten alone.
    ui.type_in("!");
    ui.act(|window, cx| window.press("escape", cx));
    ui.frame();
    ui.act(|window, _| {
        assert!(
            is_usable(window, "history-undo"),
            "a rewritten edit stays open"
        );
    });
    ui.act(|window, cx| window.press("backspace", cx));
    // Looking at another turn must leave Escape with the untouched edit.
    ui.click("history-row-u1");
    ui.fake().hold(Answers::Attaches);
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_for_daemon("Undo is reattaching to the original branch", |fake| {
        fake.waiting(Answers::Attaches) == 1
    });
    ui.send_from_elsewhere("old", "cards", Send::Prompt);
    ui.wait_for_daemon("another client added a turn", |fake| {
        fake.prompts("old") == 1
    });
    ui.fake().release(Answers::Attaches);
}

fn confirm_edit(ui: &mut Harness) {
    ui.wait_until("the edit is ready to send", |window, _, _| {
        is_usable(window, "history-undo")
    });
    ui.type_in("");
    ui.act(|window, cx| window.press("secondary-a", cx));
    ui.send("report");
    ui.wait_for_session("the edited prompt ran", |session| {
        session.state() == &RunState::Idle
            && session
                .entries()
                .iter()
                .any(|entry| matches!(entry, Entry::User(prompt) if prompt.text() == "report"))
    });
}

/// A rewind asks first with what its preview says. One that leaves a
/// changed file says the conversation stayed; one confirmed after the
/// conversation moved on is asked again as it now stands; one that puts
/// every file back continues from before the message, its text back in
/// the composer.
#[test]
fn a_rewind_asks_with_its_plan_then_says_what_it_did() {
    let rows = vec![
        tree_start("start"),
        tree_turn("u0", "start", Some("cp0")),
        tree_turn("u1", "u0", Some("cp1")),
    ];
    let (mut ui, at) = open_with_tree("rewind", rows, "u1");
    let old = SessionId::from("old");
    let rewind = TreeChange::Rewind(TreeNodeId::new("cp0"));
    ui.fake().conflict_checkpoint(&old, "cp1");

    choose(&mut ui, &id("user", at.u0), REWIND);
    ui.wait_until("the dialog", |window, _, _| {
        is_visible(window, "rewind-dialog")
    });
    settle(&mut ui);
    ui.shot("conflict");
    click(&mut ui, "rewind-confirm".into());
    wait_for_changes(&mut ui, std::slice::from_ref(&rewind));
    ui.wait_until("the notice", |window, _, _| {
        is_visible(window, "history-notice")
    });
    let kept = ui.composer_text();
    // The dialog's exit, which takes clicks until it ends.
    settle(&mut ui);
    ui.shot("kept");

    // Asked again, then moved on before the click: cp1's turn is off the
    // branch now, so every file goes back.
    choose(&mut ui, &id("user", at.u0), REWIND);
    ui.wait_until("the dialog", |window, _, _| {
        is_visible(window, "rewind-dialog")
    });
    settle(&mut ui);
    ui.fake().move_tree_tip(&old, "u0");
    click(&mut ui, "rewind-confirm".into());
    ui.wait_until("the dialog, asked again", |window, _, _| {
        is_visible(window, "rewind-moved")
    });
    settle(&mut ui);
    ui.shot("moved");
    // From Cancel, which has the keyboard, to the button that rewinds.
    ui.act(|window, cx| window.press("tab", cx));
    ui.act(|window, cx| window.press("enter", cx));
    wait_for_changes(&mut ui, &[rewind.clone(), rewind]);
    ui.wait_until("the prompt back in the composer", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| !view.read(cx).composer_text(cx).is_empty())
    });
    settle(&mut ui);
    ui.shot("rewound");

    assert_eq!(
        (kept, ui.composer_text()),
        (String::new(), "Question 0: what does this do?".to_owned())
    );
}

/// The History tab lists the current path down the left and each branch it
/// left under the row it split from. An open row off the path switches to
/// its branch, from the branch's newest turn; one on the path continues
/// from its turn, but the current turn offers no Continue. Each selects
/// the row the user means, by the tree as it then is.
#[test]
fn the_history_tab_lists_the_tree_and_moves_along_it() {
    // start ─ u0 ─┬─ switch ─ u1b ─ u2b   (a branch left behind)
    //             └─ u1          (current)
    // The tree's prompts, as the transcript's fake replay doesn't say them.
    let asked = |mut row: rho_ui_core::SessionTreeRow, text: &str| {
        if let TreeRowContent::Turn(turn) = &mut row.content {
            if let Some(prompt) = &mut turn.prompt {
                text.clone_into(&mut prompt.text);
            }
        }
        row
    };
    let rows = vec![
        tree_start("start"),
        asked(
            tree_turn("u0", "start", Some("cp0")),
            "Question 0: what does this do?",
        ),
        tree_handoff("switch", "u0", ("test", "alpha"), ("test", "beta")),
        asked(
            tree_turn("u1b", "switch", None),
            "Walk me through the tree it returns, one level at a time, with an example",
        ),
        asked(tree_turn("u2b", "u1b", None), "Now draw it"),
        asked(
            tree_turn("u1", "u0", Some("cp1")),
            "Question 1: what does this do?",
        ),
    ];
    let (mut ui, _) = open_with_tree("session-tree-history", rows, "u1");
    ui.toggle_panel_key();
    open_from_menu(&mut ui, "History");
    ui.wait_until("the outline", |window, _, _| {
        is_visible(window, "history-row-u1")
    });
    ui.act(|window, _| assert!(!is_visible(window, "history-row-u1b")));
    let branch = ui.label("history-branch-switch").unwrap();
    assert!(branch.contains("beta"), "{branch}");
    ui.click("history-branch-switch");
    let order = ui
        .cx
        .update_window(ui.window, |_, window, _| {
            let mut rows = ["u1", "u0", "u2b", "u1b"].map(|row| {
                let id = SharedString::from(format!("history-row-{row}"));
                (window.find(id).bounds().top(), row)
            });
            rows.sort_by_key(|(top, _)| *top);
            rows.map(|(_, row)| row)
        })
        .expect("window is open");
    assert_eq!(order, ["u1", "u0", "u2b", "u1b"]);
    ui.shot("history");
    // The current turn has nothing after it to continue past.
    ui.click("history-row-u1");
    ui.wait_until("u1's moves", |window, _, _| {
        is_visible(window, "history-edit-u1")
    });
    ui.act(|window, _| assert!(!is_visible(window, "history-continue-u1")));
    ui.click("history-row-u0");
    ui.wait_until("u0's moves", |window, _, _| {
        is_visible(window, "history-rewind-u0")
    });
    // An open row's moves wrap inside the panel rather than run past it.
    ui.act(|window, _| {
        let panel = bounds(window, "right-panel").expect("the panel is drawn");
        let rewind = bounds(window, "history-rewind-u0").expect("u0 offers a rewind");
        assert!(rewind.right() <= panel.right(), "{rewind:?} past {panel:?}");
    });
    ui.shot("history-open");

    ui.click("history-row-u1b");
    ui.shot("history-branch");
    click(&mut ui, "history-switch-u1b".into());
    wait_for_changes(&mut ui, &[select("u2b")]);
    ui.wait_until("the notice of the switch", |window, _, _| {
        is_visible(window, "history-notice")
    });

    ui.click("history-row-u0");
    click(&mut ui, "history-continue-u0".into());
    // Continue keeps the model switch that preceded the next prompt.
    wait_for_changes(&mut ui, &[select("u2b"), select("switch")]);
}

/// A wheel fling must reach prompts that have never been drawn. Otherwise
/// the measured part of a long history acts like the whole conversation.
#[test]
fn history_scrolls_past_the_first_screen() {
    let mut rows = vec![tree_start("start"), tree_turn("u0", "start", None)];
    for n in 1..1000 {
        rows.push(tree_turn(&format!("u{n}"), &format!("u{}", n - 1), None));
    }
    let (mut ui, _) = open_with_tree("long-history", rows, "u999");
    ui.toggle_panel_key();
    open_from_menu(&mut ui, "History");
    ui.wait_until("the first prompt", |window, _, _| {
        is_visible(window, "history-row-u999")
    });
    // Fling twice the list height, past even an overestimate of the rows.
    let height = ui.bounds_of("history-row-u999").size.height;
    let down = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(Pixels::ZERO, -height * 2000.));
    ui.act(|window, cx| window.scroll("history-page", down, cx));
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, "history-row-u0")));
}

/// Search must reach the tail of a prompt even when its group is closed
/// and the transcript only knows the two prompts on the current path.
#[test]
fn history_finds_text_past_the_summary_in_a_folded_group() {
    let mut rows = vec![tree_start("start"), tree_turn("u0", "start", None)];
    for (id, parent) in [("check", "u0"), ("report", "check")] {
        let mut row = tree_turn(id, parent, None);
        let TreeRowContent::Turn(turn) = &mut row.content else {
            unreachable!()
        };
        let prompt = turn.prompt.as_mut().expect("the turn has a prompt");
        prompt.source = Some(rho_ui_core::TreePromptSource::Agent);
        if id == "report" {
            prompt.text = format!("{}touchdown", "Long message. ".repeat(20));
        }
        rows.push(row);
    }
    rows.push(tree_turn("u1", "report", None));
    let (mut ui, _) = open_with_tree("history-search", rows.clone(), "u1");
    // The full read sees a different tip from the summary. Only the retry
    // can return a matching tree, without another change to the transcript.
    let session = SessionId::from("old");
    ui.fake().set_tree(&session, rows.clone(), "report");
    ui.toggle_panel_key();
    open_from_menu(&mut ui, "History");
    ui.wait_until("the folded messages", |window, _, _| {
        is_visible(window, "history-group-check")
    });
    ui.act(|window, _| assert!(!is_visible(window, "history-row-report")));
    ui.click("history-search");
    ui.act(|window, cx| window.input("Touchdown", cx));
    ui.wait_until("retry after a stale read", |window, _, _| {
        is_visible(window, "history-retry")
    });
    ui.fake().set_tree(&session, rows, "u1");
    ui.click("history-retry");
    ui.wait_until("only the matching message", |window, _, _| {
        is_visible(window, "history-row-report") && !is_visible(window, "history-row-u1")
    });
    ui.click("history-row-report");
    ui.act(|window, _| assert!(!is_visible(window, "history-edit-report")));
    assert_eq!(ui.session().id().as_str(), "old");
}
