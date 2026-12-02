//! A session's agents in the sidebar: its subagents and the sessions it
//! started fold under its row, drawn alike; once its turn ends, those of
//! its subagents that finished fold away behind "N finished".

use super::*;

/// The draft's session, which the fake names first.
const PARENT: &str = "new-1";

/// Shoots the window as `step` with the pointer off the sidebar, where the
/// last click left it over whatever row slid under it.
fn shoot_unhovered(ui: &mut Harness, step: &str) {
    ui.act(|window, cx| {
        let off = window.find("session-title").bounds().center();
        window.pointer_move(off, None, cx);
    });
    ui.shot(step);
}

/// A session's subagent and a session it started on Claude Code fold under
/// its row, the fold line counting both, and a click on the subagent's row
/// opens its session under its parent's. Once the subagent
/// finished and the parent's turn ended, it folds away behind "1 finished",
/// which a click opens.
#[test]
fn a_sessions_agents_fold_under_it_and_finished_ones_fold_away() {
    let mut ui = Harness::start("agents", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    ui.send("subagent");
    ui.wait_for_session("the turn to end with its subagent running", |session| {
        session.state() == &RunState::Idle && !session.background().is_empty()
    });
    let parent = ui.session().id().clone();
    assert_eq!(parent.as_str(), PARENT);
    let fake = ui.fake();
    fake.start_session(
        PARENT,
        "w1",
        "Port the tokenizer to logos",
        Started::Working,
    );
    fake.run_on_claude("w1");

    ui.wait_for_label("session-local-new-1-fold", "2 agents · 2 working");
    ui.click("session-local-new-1-fold");
    ui.wait_until("both agents under the session", |window, _, _| {
        is_visible(window, "session-local-sub-1") && is_visible(window, "session-local-w1")
    });
    shoot_unhovered(&mut ui, "running");

    ui.click("session-local-sub-1");
    ui.wait_for_session("the subagent's session, under its parent's", |session| {
        session.id().as_str() == "sub-1"
    });
    ui.act(|window, _| assert!(is_visible(window, "title-parent-0")));

    // The daemon's turn that tells the parent ends with a steer.
    ui.fake().finish_subagent(&parent);
    let target = ui.fake().target();
    ui.send_on(target, PARENT, "wrap up", Send::Steer);
    ui.wait_until("the finished subagent folded away", |window, _, _| {
        is_visible(window, "session-local-new-1-finished")
            && !is_visible(window, "session-local-sub-1")
    });
    assert_eq!(
        ui.label("session-local-new-1-fold").as_deref(),
        Some("2 agents · 1 working"),
        "the fold line still counts it"
    );
    shoot_unhovered(&mut ui, "finished");

    ui.click("session-local-new-1-finished");
    ui.wait_until("the finished subagent shown", |window, _, _| {
        is_visible(window, "session-local-sub-1")
    });
    shoot_unhovered(&mut ui, "opened");
}
