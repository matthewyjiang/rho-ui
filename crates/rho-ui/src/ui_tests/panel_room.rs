//! The session settings panel in a short window (`session_settings/panel.rs`,
//! `Room`): its list gives up height so both of its bars stay on screen.

use super::*;

/// At 150% in a 720x480 window, the panel's scope tabs and its reasoning
/// bar both show, above the button that opened it; the list between them
/// takes what room is left.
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
    ui.shot("150-720x480");
    ui.act(|window, _| {
        let tabs = window.find("config-scope-own").bounds();
        let fast = window.find("config-fast_mode").bounds();
        let button = window.find("config-panel").bounds();
        assert!(tabs.top() >= px(0.), "the tabs start at {:?}", tabs.top());
        assert!(
            fast.bottom() <= button.top(),
            "the reasoning bar ends at {:?}, the button starts at {:?}",
            fast.bottom(),
            button.top()
        );
    });
}
