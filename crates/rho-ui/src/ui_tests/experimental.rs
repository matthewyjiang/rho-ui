//! Settings → Experimental (`experimental.rs`): Kiro and Devin are offered
//! for something new only while switched on, and what already uses one
//! shows either way.

use rho_ui_core::agent_settings::SettingValue;
use rho_ui_core::{Runtime, SessionId};

use super::onboarding::{next, onboarding};
use super::runtimes::open_started_tab;
use super::setup_agents::{open_in, wait_for_draft, wait_for_row, with_agents, Row};
use super::*;
use crate::onboarding::SetupAgents;

/// Has rho-ui offer `runtime` from now on, as its switch does.
pub(super) fn offer(ui: &mut Harness, runtime: Runtime) {
    let feature = crate::experimental::covering(runtime).expect("an experimental runtime");
    ui.cx
        .update(|cx| crate::settings::update(cx, |settings| settings.switch_on(feature)));
    ui.frame();
}

/// Switches `runtime` off again, as the page does.
pub(super) fn withdraw(ui: &mut Harness, runtime: Runtime) {
    let feature = crate::experimental::covering(runtime).expect("an experimental runtime");
    ui.cx
        .update(|cx| crate::settings::update(cx, |settings| settings.switch_off(feature)));
    ui.frame();
}

/// Searches the open model list for `query`.
fn search(ui: &mut Harness, query: &str) {
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
        window.input(query, cx);
    });
    ui.settle();
}

/// Scrolls the open model list to its last runtimes, the previews', which
/// are under its fold.
fn scroll_to_end(ui: &mut Harness) {
    let position = ui.bounds_of("model-runtime-claude-code").center();
    ui.act(|window, cx| {
        let event = gpui_kit::ScrollEvent {
            position,
            delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-2000.))),
            ..Default::default()
        };
        window.dispatch_event(gpui_kit::InputEvent::to_platform_input(event), cx);
    });
    ui.settle();
}

/// The switches on the page offer each preview in a new session's picker,
/// marked as one, and an open picker follows them.
#[test]
fn a_preview_is_offered_only_while_switched_on() {
    let mut ui = Harness::start("experimental", Script::default());
    ui.open_draft();
    ui.click("config-panel");
    ui.wait_until("the runtimes", |window, _, _| {
        is_visible(window, "model-runtime-claude-code")
    });
    ui.settle();
    scroll_to_end(&mut ui);
    shots(&mut ui, "picker-off");
    let found = |ui: &mut Harness, query: &str, heading: &'static str| {
        search(ui, query);
        ui.label(heading)
    };
    let devin = "model-runtime-devin";
    let kiro = "model-runtime-kiro";
    assert_eq!(found(&mut ui, "kiro", kiro), None);
    assert_eq!(found(&mut ui, "devin", devin), None);
    offer(&mut ui, Runtime::Devin);
    assert_eq!(ui.label(devin).as_deref(), Some("Devin preview"));
    withdraw(&mut ui, Runtime::Devin);
    assert_eq!(ui.label(devin), None);
    ui.act(|window, cx| window.press("escape", cx));

    open_settings(&mut ui);
    search_settings(&mut ui, "Experimental");
    ui.wait_until("the switches", |window, _, _| {
        is_usable(window, "experimental-kiro") && is_usable(window, "experimental-devin")
    });
    ui.settle();
    shots(&mut ui, "page");
    scale_window(&mut ui, 100, (390., 844.));
    shots(&mut ui, "page-narrow");
    scale_window(&mut ui, 100, (1200., 800.));
    ui.click("experimental-kiro");
    ui.click("experimental-devin");
    ui.settle();
    shots(&mut ui, "page-on");
    ui.act(|window, cx| window.press("escape", cx));
    ui.settle();

    ui.click("config-panel");
    assert_eq!(
        found(&mut ui, "devin", devin).as_deref(),
        Some("Devin preview")
    );
    assert_eq!(
        found(&mut ui, "kiro", kiro).as_deref(),
        Some("Kiro preview")
    );
    ui.fake().edit_agent_setting(
        "behavior.permission_mode",
        SettingValue::Text("supervised".to_owned()),
    );
    search(&mut ui, "");
    scroll_to_end(&mut ui);
    shots(&mut ui, "picker-on");
    ui.click("model-kiro/claude-opus-5.6");
    wait_for_draft(&mut ui, &MachineId::local(), Runtime::Kiro);
    ui.click("config-panel");
    ui.wait_until("Kiro's effort", |window, _, _| {
        is_visible(window, "runtime-option-effortLevel-high")
    });
    ui.settle();
    shots(&mut ui, "kiro-draft");
}

/// With Devin switched off, a session on it keeps its models, its Platform
/// and its name, and a session whose child sessions run on it still shows
/// that choice, which its own list doesn't offer.
#[test]
fn what_uses_a_preview_stays_when_it_is_switched_off() {
    let mut ui = Harness::start("experimental-kept", Script::default());
    offer(&mut ui, Runtime::Devin);
    ui.fake()
        .save_started_runtime(&SessionId::from("old"), Runtime::Devin);
    open_in(ui.fake(), "bypass");
    ui.open_draft();
    ui.click("config-panel");
    ui.wait_until("the runtimes", |window, _, _| {
        is_visible(window, "model-runtime-claude-code")
    });
    search(&mut ui, "devin");
    ui.click("model-devin/devin-swe21-low");
    wait_for_draft(&mut ui, &MachineId::local(), Runtime::Devin);
    withdraw(&mut ui, Runtime::Devin);
    ui.send("report");
    ui.wait_for_session("the reply on Devin", |session| {
        session.engine().runtime() == Some(Runtime::Devin)
            && session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    ui.settle();
    shots(&mut ui, "session");
    assert_eq!(ui.label("title-runtime").as_deref(), Some("Devin preview"));
    ui.click("config-panel");
    ui.wait_until("its models and Platform", |window, _, _| {
        is_usable(window, "model-devin/devin-swe21-high")
            && is_visible(window, "runtime-option-platform-linux")
    });
    ui.settle();
    shots(&mut ui, "session-picker");
    ui.act(|window, cx| window.press("escape", cx));

    open_started_tab(&mut ui);
    search(&mut ui, "devin");
    assert!(ui.label("model-runtime-devin").is_some());
    ui.click("config-scope-own");
    search(&mut ui, "devin");
    assert_eq!(ui.label("model-runtime-devin"), None);
}

/// First-run setup offers a preview found on the machine only while it is
/// switched on. One it ended with is still what new sessions start on once
/// it is off, also after a restart.
#[test]
fn setup_offers_a_preview_only_while_switched_on() {
    let local = MachineId::local();
    let daemon = FakeDaemon::start(with_agents());
    open_in(&daemon, "bypass");
    let mut ui = Harness::open(
        "experimental-setup",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    next(&mut ui);
    wait_for_row(&mut ui, "onboarding-agent-claude-code", Row::Picked);
    let (devin, kiro) = ("onboarding-agent-devin", "onboarding-agent-kiro");
    ui.act(|window, _| assert!(!is_visible(window, devin) && !is_visible(window, kiro)));
    offer(&mut ui, Runtime::Devin);
    offer(&mut ui, Runtime::Kiro);
    wait_for_row(&mut ui, devin, Row::Unpicked);
    ui.act(|window, cx| window.click(kiro, cx));
    wait_for_row(&mut ui, kiro, Row::Picked);
    shots(&mut ui, "on");
    next(&mut ui);
    wait_for_draft(&mut ui, &local, Runtime::Kiro);

    // Another app opens with every switch off.
    let mut ui = ui.reopen("experimental-setup-again");
    ui.choose_new("Session");
    wait_for_draft(&mut ui, &local, Runtime::Kiro);
    let (setup, remembered) = ui.cx.update(|cx| {
        let app = ui.app.read(cx);
        (onboarding(cx, app, &local), SetupAgents::of(&local, cx))
    });
    assert_eq!((setup, remembered), (false, Some(Runtime::Kiro)));
}

#[test]
fn runtime_settings_keeps_only_the_remembered_agent_when_switched_off() {
    let mut ui = Harness::start("experimental-runtime-settings", Script::default());
    scale_window(&mut ui, 100, (1200., 1600.));
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Runtimes");
    let (devin, kiro) = ("runtime-status-devin", "runtime-status-kiro");
    ui.wait_for_label("runtime-status-antigravity", "Installed");
    ui.act(|window, _| assert!(!is_visible(window, devin) && !is_visible(window, kiro)));
    offer(&mut ui, Runtime::Devin);
    offer(&mut ui, Runtime::Kiro);
    ui.wait_for_label(devin, "Installed");
    ui.wait_for_label(kiro, "Installed");
    ui.cx
        .update(|cx| SetupAgents::set(&MachineId::local(), Some(Runtime::Kiro), cx));
    withdraw(&mut ui, Runtime::Kiro);
    withdraw(&mut ui, Runtime::Devin);
    ui.wait_until("only the remembered agent remains", |window, _, _| {
        is_visible(window, kiro) && !is_visible(window, devin)
    });
}
