//! How a lead's `sessions` calls show: each step names the session it
//! acted on as a link that opens it, with what that session is doing now.

use std::time::Duration;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{point, px, ElementId, SharedString, Window};
use rho_ui_core::{
    fake_daemon::{FakeDaemon, Script, Started, WORKER, WORKER_TITLE},
    Entry, RunState,
};

use super::{advance_until, is_visible, keep, new_session_with, Harness, Send};
use crate::{app::JOB_POLL, projects::Projects, work::Disclosure};

/// The prompt "sessions"'s steps, by entry: the prompt is entry 0, and the
/// steps follow in the order the fake daemon makes the calls.
const STEPS: [&str; 11] = [
    "step-1", "step-2", "step-3", "step-4", "step-5", "step-6", "step-7", "step-8", "step-9",
    "step-10", "step-11",
];

/// The accessibility label of element `id` in step `step`, if it draws
/// one: "session-link", or "session-status", which says what the linked
/// session is doing.
fn label_in(window: &Window, step: &'static str, id: &'static str) -> Option<String> {
    let (step, id) = (ElementId::from(step), ElementId::from(id));
    let elements = window.elements();
    let found = elements
        .iter()
        .find(|element| element.path().last() == Some(&id) && element.path().contains(&step))?;
    found.label().map(str::to_owned)
}

/// Opens or folds step `step`, as `to` says, by a click on its line's icon:
/// a click on the line's middle may land on its link, wherever the
/// platform's fonts put it. The lead stays on screen.
fn toggle_step(ui: &mut Harness, step: &'static str, to: Disclosure) {
    let icon = point(px(12.), px(12.));
    ui.act(|window, cx| window.within(step).click_at("step-line", icon, cx));
    let details = SharedString::from(format!("details-{}", step.trim_start_matches("step-")));
    ui.wait_until("the step's details", |window, cx, app| {
        let shown = is_visible(window, details.clone());
        let on_lead = app
            .active_session()
            .is_some_and(|view| view.read(cx).session().id().as_str() != WORKER);
        on_lead && shown == to.is_open()
    });
    ui.frame();
    ui.cx.advance_clock(Duration::from_secs(1));
}

/// The steps of calls that acted on a session link it, and show what it
/// does as the sidebar says, as that changes; the others, a list, a
/// search and a failed call, link nothing. The link opens the session.
#[test]
fn sessions_steps_link_the_sessions_they_acted_on() {
    let fake = FakeDaemon::start(Script::default());
    fake.start_session("s1", WORKER, WORKER_TITLE, Started::Working);
    keep(&fake, &["s1", "old"]);
    let target = fake.target();
    let mut ui = Harness::open("sessions-steps", target, Some(fake), Projects::default());
    new_session_with(&mut ui, "sessions");
    ui.wait_for_session("the lead's reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.toggle_turn("worked-0");
    ui.wait_until("the summary", |window, _, _| {
        is_visible(window, "work-summary")
    });
    ui.shot("summary");

    ui.toggle_turn("work-summary");
    ui.wait_until("the steps", |window, _, _| {
        STEPS.iter().all(|step| is_visible(window, *step))
    });
    let mut linked = Vec::new();
    ui.act(|window, _| {
        linked = STEPS
            .iter()
            .map(|step| label_in(window, step, "session-link").is_some())
            .collect();
    });
    // A list, then eight calls on the worker, a search, and a failed prompt.
    let mut want = vec![false];
    want.extend([true; 8]);
    want.extend([false, false]);
    assert_eq!(linked, want, "which steps link a session");
    ui.wait_until("the worker shown working", |window, _, _| {
        label_in(window, "step-3", "session-status").as_deref() == Some("Working")
    });
    ui.shot("steps");

    for group in STEPS.chunks(4) {
        for &step in group {
            toggle_step(&mut ui, step, Disclosure::Open);
        }
        let first = group[0].trim_start_matches("step-");
        ui.shot(&format!("open-from-{first}"));
        for &step in group {
            toggle_step(&mut ui, step, Disclosure::Folded);
        }
    }

    // The worker's turn ends; the steps say so without a prompt here.
    ui.send_from_elsewhere(WORKER, "That's all.", Send::Steer);
    advance_until(&mut ui, JOB_POLL, "the worker shown done", |ui| {
        let mut done = false;
        ui.act(|window, _| {
            done = label_in(window, "step-3", "session-status").as_deref() == Some("Done");
        });
        done
    });
    ui.shot("worker-done");

    ui.act(|window, cx| window.within("step-3").click("session-link", cx));
    ui.wait_for_session("the worker open", |session| session.id().as_str() == WORKER);
    ui.shot("opened-worker");
}
