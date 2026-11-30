//! Where a message's time shows on hover.

use gpui_kit::{
    test::{TestEventExt as _, TestWindowExt as _},
    SharedString,
};
use rho_ui_core::{fake_daemon::Script, Entry, RunState};

use super::{new_session_with, Harness};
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
