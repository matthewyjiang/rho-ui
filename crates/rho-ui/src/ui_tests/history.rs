//! A message's moves along the session's conversation tree: its versions,
//! Edit and Undo, Continue from a reply, and a rewind's dialog.

use std::time::Duration;

use gpui_kit::{
    test::{TestEventExt as _, TestWindowExt as _},
    SharedString,
};
use rho_ui_core::{
    fake_daemon::{tree_start, tree_turn, Script, TreeChange},
    Entry, RunState, SessionId, TreeNodeId, TreeRowContent,
};

use super::{bounds, is_usable, is_visible, Harness};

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
    // Both turns: the first's reply may come before the second replays.
    ui.wait_for_session("the replayed turns", |session| {
        let replayed = |id: &str| {
            session
                .entries()
                .iter()
                .any(|entry| matches!(entry, Entry::User(message) if message.id() == id))
        };
        session.state() == &RunState::Idle
            && replayed("u1")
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
    ui.cx
        .update(|cx| scroller.update(cx, |scroller, cx| scroller.scroll_to_item(0, cx)));
    ui.frame();
    ui.wait_until("u0's moves", |window, _, _| {
        window.try_find(id("edit", u0)).is_some()
    });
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

/// Moves the pointer onto element `id`, as before a click on what it
/// shows on hover.
fn hover(ui: &mut Harness, id: SharedString) {
    ui.act(|window, cx| {
        let center = window.find(id).bounds().center();
        window.pointer_move(center, None, cx);
    });
}

/// Clicks `id` once it takes clicks: a message's moves take none until
/// the tree is read again after a turn, an attach or a move.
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
    ui.shot("actions");

    hover(&mut ui, id("reply", at.reply));
    ui.wait_until("Continue to take a click", |window, _, _| {
        is_usable(window, id("continue", at.reply))
    });
    ui.shot("continue");
    click(&mut ui, id("continue", at.reply));
    wait_for_changes(&mut ui, &[select("u0")]);
    ui.wait_until("the notice of the continue", |window, _, _| {
        is_visible(window, "history-notice")
    });
    click(&mut ui, "history-undo".into());
    wait_for_changes(&mut ui, &[select("u0"), select("u1")]);

    click(&mut ui, id("older", at.u1));
    wait_for_changes(&mut ui, &[select("u0"), select("u1"), select("u1b")]);

    hover(&mut ui, id("user", at.u0));
    click(&mut ui, id("edit", at.u0));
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

    hover(&mut ui, id("user", at.u0));
    click(&mut ui, id("rewind", at.u0));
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
    hover(&mut ui, id("user", at.u0));
    click(&mut ui, id("rewind", at.u0));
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
    click(&mut ui, "rewind-confirm".into());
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
    // start ─ u0 ─┬─ u1b ─ u2b   (a branch left behind)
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
        asked(
            tree_turn("u1b", "u0", None),
            "Walk me through the tree it returns, one level at a time, with an example",
        ),
        asked(tree_turn("u2b", "u1b", None), "Now draw it"),
        asked(
            tree_turn("u1", "u0", Some("cp1")),
            "Question 1: what does this do?",
        ),
    ];
    let (mut ui, _) = open_with_tree("session-tree-history", rows, "u1");
    ui.act(|window, cx| window.press("secondary-alt-b", cx));
    ui.click("open-surface-history");
    ui.wait_until("the outline", |window, _, _| {
        is_visible(window, "history-row-u1")
    });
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
    assert_eq!(order, ["u0", "u1b", "u2b", "u1"]);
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
    wait_for_changes(&mut ui, &[select("u2b"), select("u0")]);
}
