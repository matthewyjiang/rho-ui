//! The composer's footer in a pane too narrow for it at its ease.

use rho_ui_core::fake_daemon::McpStartup;

use super::*;

/// A model name as long as a local server's tags make them.
const LONG_MODEL: &str = "inkling-2-mini-uncensored:latest";

/// [`LONG_MODEL`]'s row in the model list.
const LONG_MODEL_ROW: &str = "model-fake/inkling-2-mini-uncensored:latest";

/// The footer's controls, left to right: none hides or overlaps the next,
/// and the last ends inside the composer.
const FOOTER: [&str; 4] = [
    "composer-attach",
    "config-mode",
    "config-panel",
    "composer-stop",
];

/// Beside the right panel, at its default width and dragged as wide as it
/// goes, the composer's footer stays in the box during a turn, with its
/// widest mode, the MCP mark and the context ring: the model's long name
/// gives way, and attach, the mode and Stop keep their place.
#[test]
fn the_composer_footer_fits_a_narrow_pane() {
    let script = Script {
        mcp: McpStartup::Connecting,
        ..Script::default()
    };
    let mut ui = Harness::start("composer-footer", script);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_until("the session settings", |window, _, _| {
        is_visible(window, "config-panel") && is_visible(window, "config-mode")
    });
    ui.fake().add_models("fake", &[(LONG_MODEL, LONG_MODEL)]);
    ui.click("config-panel");
    ui.wait_until("the long model", |window, _, _| {
        is_visible(window, LONG_MODEL_ROW)
    });
    ui.click(LONG_MODEL_ROW);
    ui.wait_for_session("the long model in use", |session| {
        session
            .options()
            .is_some_and(|options| options.model().current() == &ModelRef::new("fake", LONG_MODEL))
    });
    ui.click("config-mode");
    click_label(&mut ui, "Supervised");
    ui.wait_for_session("the widest mode", |session| {
        permission_mode(session) == Some(PermissionMode::Supervised)
    });
    // A turn's usage brings the context ring.
    ui.send("list files");
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.click("approval-allow-once");
    ui.wait_until("the context ring and the MCP mark", |window, _, _| {
        is_visible(window, "composer-usage") && is_visible(window, "mcp-status-button")
    });
    ui.send("list files");
    ui.wait_until("the turn, which Stop ends", |window, _, _| {
        is_visible(window, "approval-allow-once") && is_visible(window, "composer-stop")
    });
    ui.act(|window, cx| window.press("secondary-alt-b", cx));
    ui.wait_until("the right panel", |window, _, _| {
        is_visible(window, "right-panel")
    });
    ui.shot("wide");
    let wide = ui.bounds_of("composer").size.width;
    ui.act(|window, _| footer_fits(window));

    // The panel dragged as wide as it goes leaves the pane its narrowest.
    ui.act(|window, cx| {
        let panel = window.find("right-panel").bounds();
        let from = gpui_kit::point(panel.left() + px(2.), panel.center().y);
        window.drag(from, gpui_kit::point(px(0.), from.y), cx);
    });
    ui.shot("narrow");
    assert!(
        ui.bounds_of("composer").size.width < wide,
        "a narrower pane"
    );
    ui.act(|window, _| footer_fits(window));
}

/// Asserts the [`FOOTER`] controls sit in order inside the composer, none
/// over the next.
fn footer_fits(window: &Window) {
    let composer = window.find("composer").bounds();
    let shown = FOOTER.map(|id| (id, window.find(id).bounds()));
    let mut left = composer.left();
    for (id, bounds) in shown {
        assert!(
            bounds.left() >= left && bounds.size.width > px(0.),
            "{id} at {bounds:?}, left of {left:?} in {composer:?}"
        );
        left = bounds.right();
    }
    assert!(left <= composer.right(), "{shown:?} past {composer:?}");
}
