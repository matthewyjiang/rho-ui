//! How a tool step shows how it ended and what it changed.

use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use rho_ui_core::{fake_daemon::Script, Entry, RunState, ToolStatus};

use super::{is_visible, new_session_with, Harness};

/// A moved file's diff is headed with where it came from, though it is
/// the call's only file; a call a cancel stopped stops spinning and says
/// it was cancelled.
#[test]
fn a_moved_file_and_a_cancelled_call_show_as_such() {
    let mut ui = Harness::start("tool-steps", Script::default());
    new_session_with(&mut ui, "move");
    ui.wait_for_session("the move's reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.toggle_turn("worked-0");
    ui.wait_until("the move's step", |window, _, _| {
        is_visible(window, "step-1")
    });
    ui.act(|window, cx| window.within("step-1").click("step-line", cx));
    ui.wait_until("the move's diff", |window, _, _| {
        is_visible(window, "details-1")
    });
    ui.act(|window, _| {
        let header = window.within("details-1").try_find("collapse-file");
        assert!(header.is_some(), "the lone file is headed");
    });
    ui.shot("moved");

    // "list files" waits on an approval for its `ls`, which Stop cancels.
    ui.send("list files");
    ui.wait_until("the approval", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.click("composer-stop");
    ui.wait_for_session("the turn cancelled", |session| {
        session.state() == &RunState::Cancelled
    });
    let ls = ui.session().entries().iter().rposition(
        |entry| matches!(entry, Entry::Tool(tool) if tool.status() == ToolStatus::Cancelled),
    );
    let ls = ls.expect("the cancel closed the ls call as cancelled");
    let step: &'static str = Box::leak(format!("step-{ls}").into_boxed_str());
    // The ended turn's working folds; opened again, it lists the step.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the working folded", |window, _, _| {
        !is_visible(window, step)
    });
    ui.toggle_turn("worked-1");
    ui.wait_until("the cancelled step", |window, _, _| {
        is_visible(window, step)
    });
    ui.act(|window, _| {
        let ended = window.within(step).try_find("step-cancelled");
        assert!(
            ended.is_some(),
            "the step shows it was cancelled, not a spinner"
        );
    });
    ui.shot("cancelled");
}
