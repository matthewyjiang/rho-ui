//! How the panel's selected tab, the model panel and the sidebar move.

use gpui_kit::{component::ActiveTheme as _, px};
use rho_ui_core::fake_daemon::Script;

use super::{click_label, is_visible, open_pr_surface, Harness};

/// A mark slides from the tab the selection left to the one clicked,
/// which shows its own selected look once the mark is there.
#[test]
fn the_selected_tabs_mark_slides_to_it() {
    let (mut ui, _) = open_pr_surface("tab-mark", None);
    ui.click("panel-surfaces");
    click_label(&mut ui, "Files");
    ui.settle();
    ui.act(|window, _| assert!(!is_visible(window, "panel-tab-mark"), "at rest"));
    let files = ui.bounds_of("panel-tab-files");

    ui.click("panel-tab-pull-request");
    assert_eq!(ui.bounds_of("panel-tab-mark"), files, "it leaves Files");
    ui.halfway();
    let pr = ui.bounds_of("panel-tab-pull-request");
    let sliding = ui.bounds_of("panel-tab-mark").left();
    assert!(
        pr.left() < sliding && sliding < files.left(),
        "on its way: {sliding:?} between {:?} and {:?}",
        pr.left(),
        files.left()
    );
    ui.settle();
    ui.act(|window, _| {
        assert!(!is_visible(window, "panel-tab-mark"), "there");
        assert!(is_visible(window, "pull-request-body"), "the PR shows");
    });
}

/// The model panel rises the theme's short distance, 4 px, into place as
/// it opens.
#[test]
fn the_model_panel_rises_into_place() {
    let mut ui = Harness::start("model-panel-enter", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_until("the session settings", |window, _, _| {
        is_visible(window, "config-panel")
    });
    ui.click("config-panel");
    ui.wait_until("the model list", |window, _, _| {
        is_visible(window, "model-fake/large")
    });
    let coming = ui.bounds_of("model-fake/large").top();
    ui.settle();
    let rest = ui.bounds_of("model-fake/large").top();
    assert!(
        (coming - rest - px(4.)).abs() < px(0.5),
        "it rises 4 px into place: {coming:?} became {rest:?}"
    );
}

/// The sidebar's rail fades in over its fading list as it shuts, rather
/// than taking the list's place in one frame at the end.
#[test]
fn the_sidebars_rail_and_list_cross_as_it_shuts() {
    let mut ui = Harness::start("sidebar-cross", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    let motion = ui
        .cx
        .update(|cx| cx.theme().motion_tokens().duration_normal);
    ui.click("toggle-sidebar");
    ui.cx.advance_clock(motion * 3 / 4);
    ui.frame();
    ui.act(|window, _| assert!(is_visible(window, "sidebar-rail"), "the rail comes in"));
    ui.settle();
    ui.act(|window, _| {
        assert!(is_visible(window, "sidebar-rail"), "shut");
        assert!(!is_visible(window, "session-local-old"), "the list is gone");
    });
}
