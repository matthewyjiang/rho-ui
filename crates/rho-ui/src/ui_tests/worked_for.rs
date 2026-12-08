//! How long each finished turn worked, as its header says.

use std::time::Duration;

use rho_ui_core::{fake_daemon::Script, Entry, RunState, Session, SessionId};

use super::{is_visible, turn_took, Harness};

/// Turns `0..turns`' times, asserting each header says it.
fn worked(ui: &mut Harness, turns: usize, when: &str) -> Vec<Duration> {
    (0..turns)
        .map(|turn| {
            let header = ui.label(format!("worked-{turn}")).unwrap_or_default();
            assert!(
                header.starts_with("Worked for "),
                "{when}: turn {turn} reads {header:?}"
            );
            turn_took(ui, turn).expect("a finished turn")
        })
        .collect()
}

/// Every finished turn says how long it worked, whoever began it and
/// whichever client watched it run: a saved session's turn, and a prompt's
/// turn and one rho began itself to deliver a result, live and once the
/// app opens again and the conversation replays, to the second.
#[test]
fn every_finished_turn_says_how_long_it_worked() {
    let script = Script {
        replay_turns: 1,
        ..Script::default()
    };
    let mut ui = Harness::start("worked-for", script);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_until("the saved turn", |window, _, _| {
        is_visible(window, "worked-0")
    });
    worked(&mut ui, 1, "a saved turn");
    ui.shot("saved");

    ui.click("new-session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("pictures");
    ui.wait_for_session("the prompt's turn", |session| {
        session.state() == &RunState::Idle && !session.entries().is_empty()
    });
    ui.fake()
        .deliver(&SessionId::from("new-1"), "The result is in.");
    let delivered = |session: &Session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(reply)) if reply.text() == "The result is in.")
    };
    ui.wait_for_session("the delivery's turn", delivered);
    ui.frame();
    let live = worked(&mut ui, 2, "live");
    ui.shot("live");

    let mut ui = ui.reopen("worked-for-reopened");
    ui.wait_until("the session in the sidebar", |window, _, _| {
        is_visible(window, "session-local-new-1")
    });
    ui.click("session-local-new-1");
    ui.wait_for_session("the conversation replayed", delivered);
    ui.frame();
    let replayed = worked(&mut ui, 2, "replayed");
    ui.shot("replayed");
    for (turn, (was, is)) in live.iter().zip(&replayed).enumerate() {
        assert!(
            was.abs_diff(*is) <= Duration::from_secs(1),
            "turn {turn}: live {live:?}, replayed {replayed:?}"
        );
    }
}
