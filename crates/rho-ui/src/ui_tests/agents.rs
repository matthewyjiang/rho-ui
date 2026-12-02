//! A session's agents: its subagents and the sessions it started fold under
//! its row in the sidebar, drawn alike; once its turn ends, those of its
//! subagents that finished fold away behind "N finished". In its
//! transcript, each has a card after the call that started it, which opens
//! it; a subagent's result joins its card.

use super::*;
use rho_ui_core::fake_daemon::AGENTS_SESSION;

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
/// its row, the fold line counting both, the started one marking its pull
/// request's state, and a click on the subagent's row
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
    // Its pictures are never asked for: a row marks only the PR's state.
    fake.open_pull_request(&SessionId::from("w1"), "http://127.0.0.1:9");

    ui.wait_for_label("session-local-new-1-fold", "2 agents · 2 working");
    ui.click("session-local-new-1-fold");
    ui.wait_until("both agents under the session", |window, _, _| {
        is_visible(window, "session-local-sub-1") && is_visible(window, "session-local-w1")
    });
    ui.wait_for_label("session-local-w1-pr", "#12, checks failing");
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

/// The element ID of the card of the child linking session `child`, in
/// the session on screen, once it is placed.
fn card_of(ui: &mut Harness, child: &str) -> Option<&'static str> {
    let ix = ui.session().entries().iter().position(|entry| {
        matches!(entry, Entry::Child(call) if call.link().session().map(SessionId::as_str) == Some(child))
    })?;
    Some(Box::leak(format!("child-{ix}").into_boxed_str()))
}

/// A subagent and a session its parent started each show as a card after
/// the call that started them, saying what they are and do as their rows
/// in the sidebar do. The subagent's card opens its session, which takes
/// no message while its run writes it; once the run ends, its result joins
/// its card, and the user can follow it up, whose requests come to them.
#[test]
fn a_childs_card_opens_it_and_a_finished_subagent_takes_a_follow_up() {
    let mut ui = Harness::start("agent-cards", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    ui.send("agents");
    ui.wait_for_session("the turn to end with both children working", |session| {
        session.state() == &RunState::Idle
            && session
                .entries()
                .iter()
                .filter(|entry| matches!(entry, Entry::Child(_)))
                .count()
                == 2
    });
    let parent = ui.session().id().clone();
    let subagent = card_of(&mut ui, "sub-1").expect("the subagent's card");
    let started = card_of(&mut ui, AGENTS_SESSION).expect("the started session's card");
    let started_runtime: &'static str = Box::leak(format!("{started}-runtime").into_boxed_str());
    ui.wait_until("each card says its child's runtime", |window, _, _| {
        is_visible(window, subagent) && is_visible(window, started_runtime)
    });
    let status =
        |card: &str| -> &'static str { Box::leak(format!("{card}-status").into_boxed_str()) };
    assert_eq!(ui.label(status(subagent)).as_deref(), Some("Working"));
    assert_eq!(ui.label(status(started)).as_deref(), Some("Working"));
    // The finished turn's working folds away.
    ui.frame();
    ui.cx.advance_clock(Duration::from_secs(1));
    shoot_unhovered(&mut ui, "cards");

    ui.click(Box::leak(format!("{subagent}-open").into_boxed_str()));
    ui.wait_for_session("the subagent's session", |session| {
        session.id().as_str() == "sub-1"
    });
    ui.act(|window, _| {
        assert!(is_visible(window, "subagent-takes-messages"));
        assert!(!is_visible(window, "composer-attach"), "its run writes it");
    });

    ui.fake().finish_subagent(&parent);
    ui.wait_until("the view to attach once the run ended", |window, _, _| {
        is_visible(window, "composer-attach")
    });
    ui.send("look again");
    ui.wait_for_session("the follow-up to ask the user", |session| {
        session.id().as_str() == "sub-1" && !session.inputs().is_empty()
    });
    ui.act(|window, _| assert!(is_visible(window, "input-card")));

    ui.click("title-parent-0");
    ui.wait_for_session("the parent", |session| *session.id() == parent);
    let result: &'static str = Box::leak(format!("{subagent}-result").into_boxed_str());
    ui.wait_until("the result in the subagent's card", |window, _, _| {
        is_visible(window, result)
    });
    assert_eq!(
        ui.label(result).as_deref(),
        Some("Conclusion: the parser lives in `src/parse.rs`."),
        "its first paragraph: the subagent's session holds the rest"
    );
    let session = ui.session();
    assert!(
        !session.entries().iter().any(|entry| {
            matches!(entry, Entry::Notice(notice) if notice.is_card() && !notice.is_absorbed())
        }),
        "no card of its own for the result"
    );
    shoot_unhovered(&mut ui, "returned");
}
