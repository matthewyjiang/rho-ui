//! How a message comes into the transcript.

use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::{px, ListOffset, Pixels};
use rho_ui_core::{fake_daemon::Script, Entry};

use super::{history::open_menu, is_visible, menu_labels, Harness, Send};

/// The space between the reply before the user message `ix` and the message,
/// which only the message's entrance changes.
pub(super) fn gap(ui: &mut Harness, ix: usize) -> Pixels {
    let (reply, message) = (ui.entry_id("reply", ix - 1), ui.entry_id("user", ix));
    let (reply, message) = (ui.bounds_of(reply), ui.bounds_of(message));
    message.top() - reply.bottom()
}

/// The newest user message, by its entry.
pub(super) fn newest(ui: &mut Harness) -> usize {
    let session = ui.session();
    let user = |entry: &Entry| matches!(entry, Entry::User(_));
    (session.entries().iter().rposition(user)).expect("a user message")
}

/// A message sent elsewhere rises into place as it comes, by the theme's
/// short distance, 4 px (one sent here is there already); the history a session opens with is drawn
/// at rest, and so is the message scrolled back to.
#[test]
fn a_message_from_elsewhere_rises_into_place() {
    let script = Script {
        // Enough to scroll the newest message away.
        replay_turns: 8,
        ..Script::default()
    };
    let mut ui = Harness::start("message-enter", script);
    ui.open_old_session();
    let ix = newest(&mut ui);
    let replayed = gap(&mut ui, ix);
    ui.settle();
    assert_eq!(gap(&mut ui, ix), replayed, "history is at rest");

    let id = ui.session().id().as_str().to_owned();
    ui.send_from_elsewhere(&id, "list files", Send::Prompt);
    ui.wait_for_session("the message", |session| {
        let mut sent = session.entries().iter().rev();
        sent.any(|entry| matches!(entry, Entry::User(user) if user.text() == "list files"))
    });
    let ix = newest(&mut ui);
    let coming = gap(&mut ui, ix);
    ui.settle();
    let rest = gap(&mut ui, ix);
    assert!(
        (coming - rest - px(4.)).abs() < px(0.5),
        "it rises 4 px into place: {coming:?} became {rest:?}"
    );

    // Scrolled away and back, it is drawn at rest.
    let scroller = ui.cx.update(|cx| {
        let view = ui.app.read(cx).active_session().expect("a session is open");
        view.read(cx).transcript().scroller().clone()
    });
    ui.cx.update(|cx| {
        scroller.update(cx, |scroller, cx| {
            scroller.scroll_to_offset(ListOffset::default(), cx);
        });
    });
    ui.frame();
    let message = ui.entry_id("user", ix);
    ui.act(|window, _| {
        assert!(!is_visible(window, message), "the message is scrolled away");
    });
    ui.cx
        .update(|cx| scroller.update(cx, MessageScrollerState::scroll_to_end));
    ui.frame();
    // Older history paged in above it, so it moved down the entries.
    let ix = newest(&mut ui);
    assert_eq!(gap(&mut ui, ix), rest, "back, it is at rest");
}

/// The menu of a message just sent stays open as the message comes to rest.
#[test]
fn a_menu_outlasts_its_messages_entrance() {
    let script = Script {
        replay_turns: 8,
        ..Script::default()
    };
    let mut ui = Harness::start("message-enter-menu", script);
    ui.open_old_session();
    ui.send("stream");
    ui.wait_for_session("its turn", |session| session.running_turn().is_some());
    let ix = newest(&mut ui);
    let message = ui.entry_id("user", ix);
    open_menu(&mut ui, &message);
    ui.act(|window, _| assert_eq!(menu_labels(window), ["Copy"]));
}
