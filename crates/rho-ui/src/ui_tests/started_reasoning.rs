//! The settings panel's reasoning row for the sessions a session starts.

use rho_ui_core::{ReasoningLevel, StartedReasoning};

use super::*;

/// On the Child Sessions tab, the reasoning row offers `Default` and the
/// levels the sessions' model takes: the config's model's while none is
/// chosen for them, then the chosen one's. A level picked is theirs; on a
/// model that doesn't take it, the row checks the nearest one it does,
/// which they run at. `Default` clears it.
#[test]
fn the_child_sessions_reasoning_follows_their_model() {
    let mut ui = Harness::start("started-reasoning", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_until("the model button", |window, _, _| {
        is_usable(window, "config-panel")
    });
    ui.fake().add_models("fake", &[FIVE_LEVELS]);
    ui.click("config-panel");
    ui.wait_until("the switch", |window, _, _| {
        is_visible(window, "config-scope-started")
    });
    ui.click("config-scope-started");
    let reasoning = |session: &Session| {
        session
            .started_session_defaults()
            .map(StartedSessionDefaults::reasoning)
    };
    // The config's model, Small, takes Low to High.
    ui.wait_until("Default, and Small's levels", |window, _, _| {
        checked(window, "config-started-reasoning-default") == Some(true)
            && is_usable(window, "config-started-reasoning-high")
            && !is_visible(window, "config-started-reasoning-max")
    });
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(&mut ui, "default");

    ui.click("config-started-reasoning-high");
    let high = StartedReasoning::Chosen(ReasoningLevel::High);
    ui.wait_for_session("high for the sessions it starts", |session| {
        reasoning(session) == Some(high)
    });
    ui.wait_until("High checked", |window, _, _| {
        checked(window, "config-started-reasoning-high") == Some(true)
            && checked(window, "config-started-reasoning-default") == Some(false)
    });

    let five = format!("model-fake/{}", FIVE_LEVELS.0);
    ui.act(|window, cx| window.click(five.clone(), cx));
    ui.wait_until(
        "the chosen model's levels, High still checked",
        |window, _, _| {
            is_usable(window, "config-started-reasoning-max")
                && checked(window, "config-started-reasoning-high") == Some(true)
        },
    );
    ui.click("config-started-reasoning-max");
    let max = StartedReasoning::Chosen(ReasoningLevel::Max);
    ui.wait_for_session("max for the sessions it starts", |session| {
        reasoning(session) == Some(max)
    });
    ui.wait_until("Max checked", |window, _, _| {
        checked(window, "config-started-reasoning-max") == Some(true)
    });
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(&mut ui, "chosen");

    ui.click("model-fake/small");
    ui.wait_until("Small's levels, High checked for Max", |window, _, _| {
        !is_visible(window, "config-started-reasoning-max")
            && checked(window, "config-started-reasoning-high") == Some(true)
    });
    assert_eq!(reasoning(&ui.session()), Some(max));

    ui.click("config-started-reasoning-default");
    ui.wait_for_session("the config's level again", |session| {
        reasoning(session) == Some(StartedReasoning::Default)
    });
}
