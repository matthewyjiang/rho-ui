//! Settings → Rho: a number setting that also takes no cap.

use rho_ui_core::{agent_settings::no_cap, fake_daemon::AgentCap};

use super::*;

const CAP: &str = "behavior.agent_concurrency";
const NO_CAP: &str = "setting-behavior.agent_concurrency-no-cap";
const LABEL: &str = "Concurrent agents";

/// Settings → Rho on a daemon whose cap takes `agent_cap` and is `value`,
/// narrowed to the cap.
fn open_cap(name: &'static str, agent_cap: AgentCap, value: SettingValue) -> Harness {
    let daemon = FakeDaemon::start(Script {
        agent_cap,
        ..Script::default()
    });
    daemon.edit_agent_setting(CAP, value);
    let mut ui = Harness::open(name, daemon.target(), Some(daemon), Projects::default());
    // GPUI tells a field it lost the keyboard only in an active window.
    ui.act(|window, _| window.activate_window());
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Rho");
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("concurrent", cx));
    ui.wait_until("the cap", |window, _, _| {
        window.try_find_by_label(LABEL).is_some()
    });
    ui
}

fn wait_cap(ui: &mut Harness, value: &SettingValue) {
    ui.wait_for_daemon(&format!("{value:?} saved"), |fake| {
        fake.agent_setting(CAP).as_ref() == Some(value)
    });
    ui.settle();
}

fn checked(ui: &mut Harness) -> Option<bool> {
    ui.cx
        .update_window(ui.window, |_, window, _| window.find(NO_CAP).checked())
        .expect("window is open")
}

/// No cap goes on over a number half typed, which must not come back at the
/// next Enter or as the box loses the keyboard. Off again, from the
/// keyboard, the cap is the last number saved.
#[test]
fn no_cap_goes_back_to_the_last_number() {
    let mut ui = open_cap("no-cap", AgentCap::Unlimited, SettingValue::Integer(40));
    assert_eq!(checked(&mut ui), Some(false));
    shots(&mut ui, "number");
    click_label(&mut ui, LABEL);
    ui.act(|window, cx| window.input("7", cx));
    ui.click(NO_CAP);
    wait_cap(&mut ui, &no_cap());
    assert_eq!(checked(&mut ui), Some(true));
    ui.act(|window, cx| window.press("enter", cx));
    ui.act(|window, cx| window.press("up", cx));
    ui.act(|window, cx| window.input("8", cx));
    ui.act(|window, cx| window.press("tab", cx));
    ui.settle();
    wait_cap(&mut ui, &no_cap());
    shots(&mut ui, "on");

    ui.act(|window, cx| window.press("space", cx));
    wait_cap(&mut ui, &SettingValue::Integer(40));
    assert_eq!(checked(&mut ui), Some(false));
}

/// A cap that was off before Settings opened goes back to the default. A
/// refused change says why and leaves the box its number.
#[test]
fn a_cap_found_off_goes_back_to_its_default() {
    let mut ui = open_cap("no-cap-default", AgentCap::Unlimited, no_cap());
    assert_eq!(checked(&mut ui), Some(true));
    scale_window(&mut ui, 100, (390., 844.));
    // A narrow window shows the list of pages first.
    open_settings_page(&mut ui, "Rho");
    ui.settle();
    shots(&mut ui, "phone");
    ui.click(NO_CAP);
    wait_cap(&mut ui, &SettingValue::Integer(10));

    click_label(&mut ui, LABEL);
    ui.act(|window, cx| window.press("tab", cx));
    // Changed by hand, which this app has yet to hear.
    ui.fake().move_agent_settings_revision();
    ui.act(|window, cx| window.press("space", cx));
    // The box goes back once the settings are read again, after it says why.
    ui.wait_until("why, and the box with its number", |window, _, _| {
        is_visible(window, "setting-behavior.agent_concurrency-problem")
            && window.find(NO_CAP).checked() == Some(false)
    });
    ui.settle();
    shots(&mut ui, "phone-refused");
    // Its text, tried again, is the number.
    click_label(&mut ui, LABEL);
    ui.act(|window, cx| window.press("enter", cx));
    wait_cap(&mut ui, &SettingValue::Integer(10));
    ui.act(|window, _| {
        assert!(!is_visible(
            window,
            "setting-behavior.agent_concurrency-problem"
        ));
    });
}

/// A rho before 3.29 refuses no cap, so it is a number alone there.
#[test]
fn an_older_rho_takes_only_a_number() {
    let mut ui = open_cap("no-cap-older", AgentCap::Numbers, SettingValue::Integer(40));
    ui.act(|window, _| assert!(window.try_find(NO_CAP).is_none()));
}
