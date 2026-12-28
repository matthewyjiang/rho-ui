//! Background work that failed with no agent to hear of it.

use rho_ui_core::SessionId;

use super::*;

fn shows(ui: &mut Harness) -> bool {
    ui.settle();
    let mut shows = false;
    ui.act(|window, _| shows = is_visible(window, "unnoticed"));
    shows
}

/// Has the session run what `prompt` starts, in a turn that gives the agent
/// the result of the one before.
fn run(ui: &mut Harness, prompt: &str) {
    ui.send(prompt);
    ui.wait_for_session("its job", |session| {
        session.state() == &RunState::Idle
            && (session.background().iter()).any(|work| work.status() == BackgroundStatus::Running)
    });
    assert!(!shows(ui), "the agent has the last result, and this runs");
}

/// Ends the server the session runs, which starts no turn.
fn end_server(ui: &mut Harness, id: &SessionId, code: i32) {
    ui.fake()
        .write_process(id, ProcessStream::Stderr, "address in use\n");
    ui.fake().finish_background_held(id, code);
    ui.wait_for_session("its end", |session| {
        (session.background().iter()).all(|work| work.status() != BackgroundStatus::Running)
    });
}

/// A server that failed says so above the composer and opens its output,
/// until the agent has the result or the person closes it. One that ended
/// well says nothing, nor does work whose end wakes the agent.
#[test]
fn a_failure_the_agent_has_not_heard_of_shows_until_it_has() {
    let mut ui = Harness::start("unnoticed", Script::default());
    ui.open_draft();
    let id = SessionId::from("new-1");
    run(&mut ui, "service");
    end_server(&mut ui, &id, 0);
    assert!(!shows(&mut ui), "it ended well");

    run(&mut ui, "service");
    end_server(&mut ui, &id, 1);
    assert!(shows(&mut ui));
    for (size, name) in [((1200., 800.), "wide"), (narrow_window::PHONE, "phone")] {
        scale_window(&mut ui, 100, size);
        ui.settle();
        ui.shot(name);
    }
    scale_window(&mut ui, 100, (1200., 800.));
    ui.settle();
    ui.click_into_panel("unnoticed-open");
    ui.wait_until("its output", |window, _, _| {
        is_visible(window, process_line(0))
    });

    run(&mut ui, "service");
    end_server(&mut ui, &id, 1);
    assert!(shows(&mut ui));
    ui.click("unnoticed-close");
    assert!(!shows(&mut ui), "closed");

    run(&mut ui, "background");
    ui.fake().finish_background(&id, 1);
    ui.wait_for_session("the turn it starts", |session| {
        session.state() == &RunState::Running
    });
    assert!(!shows(&mut ui), "the agent has it");
}

/// A bot's chat keeps what it runs in the panel, a failure too.
#[test]
fn a_bots_chat_does_not_show_what_failed() {
    let (mut ui, id) = bot::open_chat("unnoticed-bot");
    run(&mut ui, "service");
    end_server(&mut ui, &id, 1);
    assert!(!shows(&mut ui));
}
