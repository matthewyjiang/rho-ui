//! What a reply shows on hover: its time, and Copy.

use gpui_kit::{
    test::{TestEventExt as _, TestWindowExt as _},
    SharedString,
};
use rho_ui_core::{fake_daemon::Script, Entry, RunState};

use super::{is_visible, new_session_with, replied, Harness};
use crate::settings::{Appearance, Settings};

/// A reply's time, shown while the pointer is on the reply, sits beside
/// its first line, never over it, however far that line runs.
#[test]
fn a_replys_time_keeps_off_its_text() {
    let mut ui = Harness::start("message-times", Script::default());
    // A reply whose first line runs to the column's end, so the shots
    // show the time beside it at its closest.
    new_session_with(&mut ui, "paths");
    ui.wait_for_session("the reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let ix = ui.session().entries().len() - 1;
    let id = |suffix: &str| SharedString::from(format!("reply-{ix}{suffix}"));
    let (reply, text, time) = (id(""), id("-text"), id("-time"));
    ui.act(|window, cx| {
        let center = window.find(reply).bounds().center();
        window.pointer_move(center, None, cx);
    });
    ui.shot("dark");
    ui.act(|window, _| {
        let text = window.find(text).bounds();
        let time = window.find(time).bounds();
        assert!(
            !text.intersects(&time),
            "the time {time:?} covers the text {text:?}"
        );
    });
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.appearance = Appearance::Light;
        settings.apply(cx);
    });
    ui.shot("light");
}

/// Copy takes the whole reply as the agent wrote it, though it is drawn in
/// parts, and leaves the keyboard in the composer.
#[test]
fn copy_takes_a_whole_reply_as_markdown() {
    let mut ui = Harness::start("copy-reply", Script::default());
    replied(&mut ui);
    let session = ui.session();
    let (ix, reply) = (session.entries().iter().enumerate())
        .find_map(|(ix, entry)| match entry {
            Entry::Agent(reply) => Some((ix, reply.text().to_owned())),
            _ => None,
        })
        .expect("a reply");
    let id = |suffix: &str| SharedString::from(format!("reply-{ix}{suffix}"));
    let app = ui.app.clone();
    let scroller = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).transcript().scroller().clone()
    });
    ui.cx
        .update(|cx| scroller.update(cx, |scroller, cx| scroller.scroll_to_item(0, cx)));
    let copy = id("-copy");
    ui.wait_until("the reply's start", |window, _, _| {
        is_visible(window, id(""))
    });
    ui.act(|window, cx| {
        let center = window.find(id("")).bounds().center();
        window.pointer_move(center, None, cx);
    });
    ui.act(|window, cx| {
        assert!(window.try_find(id("-1")).is_some(), "drawn in parts");
        window.within(copy.clone()).click("copy-reply", cx);
    });
    super::shots(&mut ui, "copied");
    let copied = (ui.cx).update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied, Some(reply));
    ui.act(|window, cx| window.input("next", cx));
    assert_eq!(ui.composer_text(), "next");
}
