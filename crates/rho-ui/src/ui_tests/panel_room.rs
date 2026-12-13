//! The session settings panel in a short window (`session_settings/panel.rs`,
//! `Room`): its list gives way so both of its bars stay on screen, above
//! the button that opened it.

use super::*;

/// At 150% in a 720x480 window, the panel's scope tabs and the band under
/// its list both show, on either tab, and the panel ends above its button.
#[test]
fn the_settings_panel_keeps_both_bars_in_a_short_window() {
    let mut ui = Harness::start("panel-room", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_until("the session settings, open to change", |window, _, _| {
        is_usable(window, "config-panel")
    });
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.ui_scale = UiScale::from_percent(150).expect("150% is on offer");
        settings.apply(cx);
    });
    ui.act(|window, cx| {
        window.resize(size(px(720.), px(480.)));
        window.bounds_changed(cx);
    });

    ui.click("config-panel");
    ui.wait_until("the panel", |window, _, _| {
        is_visible(window, "model-fake/small") && is_visible(window, "config-reasoning-high")
    });
    shoot_settled(&mut ui, "own");
    ui.act(|window, _| assert_above_button(window, "config-reasoning-high"));

    ui.click("config-scope-started");
    ui.wait_until("the child sessions' band", |window, _, _| {
        is_visible(window, "config-started-mode")
    });
    shoot_settled(&mut ui, "child");
    ui.act(|window, _| assert_above_button(window, "config-started-mode"));

    // Room for the 22-rem list, but not for both it and the scope switch.
    ui.act(|window, cx| {
        let footer = window.viewport_size().height - window.find("config-panel").bounds().top();
        let rem = window.rem_size();
        window.resize(size(rem * 62., footer + rem * 24.));
        window.bounds_changed(cx);
    });
    ui.wait_until("the two columns", |window, _, _| {
        is_visible(window, "config-adjustment-target")
    });
    ui.settle();
    ui.act(|window, _| {
        let browser = window.find("config-browser").bounds();
        let panel = window.find("config-panel-content").bounds();
        assert!(
            browser.bottom() <= panel.bottom(),
            "browser {browser:?} overflows {panel:?}"
        );
        assert_above_button(window, "config-started-mode");
    });
}

/// Asserts the panel, with its surface's padding and the popover's gap
/// (a quarter rem each), ends above its button, and its tabs and `band`
/// control show.
fn assert_above_button(window: &Window, band: &'static str) {
    let panel = window.find("config-panel-content").bounds();
    let button = window.find("config-panel").bounds();
    assert!(
        panel.bottom() + window.rem_size() * 0.5 <= button.top(),
        "the panel ends at {:?}, its button starts at {:?}",
        panel.bottom(),
        button.top()
    );
    assert!(is_visible(window, "config-scope-own"));
    assert!(is_visible(window, band));
}
