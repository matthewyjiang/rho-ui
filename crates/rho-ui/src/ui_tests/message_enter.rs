//! How a message comes into the transcript.

use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::{px, ListOffset, Pixels, SharedString};
use rho_ui_core::{fake_daemon::Script, Entry};

use super::{is_visible, Harness};

/// The space between the user message `ix` and the header of its turn
/// `turn` under it, which only the message's entrance changes.
pub(super) fn gap(ui: &mut Harness, ix: usize, turn: usize) -> Pixels {
    let message = ui.bounds_of(SharedString::from(format!("user-{ix}")));
    let header = ui.bounds_of(SharedString::from(format!("worked-{turn}")));
    header.top() - message.bottom()
}

/// The newest user message, by its entry, and its turn.
pub(super) fn newest(ui: &mut Harness) -> (usize, usize) {
    let session = ui.session();
    let users: Vec<usize> = (session.entries().iter().enumerate())
        .filter(|(_, entry)| matches!(entry, Entry::User(_)))
        .map(|(ix, _)| ix)
        .collect();
    (*users.last().expect("a user message"), users.len() - 1)
}

/// The message the user sends rises into place as it comes, by the
/// theme's short distance, 4 px; the history a session opens with is drawn
/// at rest, and so is the message scrolled back to.
#[test]
fn a_sent_message_rises_into_place() {
    let script = Script {
        // Enough to scroll the newest message away.
        replay_turns: 8,
        ..Script::default()
    };
    let mut ui = Harness::start("message-enter", script);
    ui.open_old_session();
    let (ix, turn) = newest(&mut ui);
    let replayed = gap(&mut ui, ix, turn);
    ui.settle();
    assert_eq!(gap(&mut ui, ix, turn), replayed, "history is at rest");

    ui.send("list files");
    ui.wait_for_session("the message", |session| {
        let users = session.entries().iter();
        users
            .filter(|entry| matches!(entry, Entry::User(_)))
            .count()
            > turn + 1
    });
    let (ix, turn) = newest(&mut ui);
    let coming = gap(&mut ui, ix, turn);
    ui.settle();
    let rest = gap(&mut ui, ix, turn);
    assert!(
        (rest - coming - px(4.)).abs() < px(0.5),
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
    ui.act(|window, _| {
        assert!(
            !is_visible(window, SharedString::from(format!("user-{ix}"))),
            "the message is scrolled away"
        );
    });
    ui.cx
        .update(|cx| scroller.update(cx, MessageScrollerState::scroll_to_end));
    ui.frame();
    // Older history paged in above it, so it moved down the entries.
    let (ix, turn) = newest(&mut ui);
    assert_eq!(gap(&mut ui, ix, turn), rest, "back, it is at rest");
}
