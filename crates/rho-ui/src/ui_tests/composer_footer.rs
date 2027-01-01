//! The composer's footer in a pane too narrow for it at its ease, a side
//! chat's in the right panel, and the sidebar and right panel giving way to
//! the main pane in a narrow window.

use rho_ui_core::fake_daemon::McpStartup;

use super::*;
use crate::right_panel::MIN_PANE_REMS;

/// A model name as long as a local server's tags make them.
const LONG_MODEL: &str = "inkling-2-mini-uncensored:latest";

/// [`LONG_MODEL`]'s row in the model list.
const LONG_MODEL_ROW: &str = "model-fake/inkling-2-mini-uncensored:latest";

/// The footer's controls before its last, left to right: none hides or
/// overlaps the next.
const FOOTER: [&str; 3] = ["composer-attach", "config-mode", "config-panel"];

/// A session whose footer holds all it can: the widest mode, a long model
/// name, the MCP mark and the context ring.
pub(super) fn full_footer(name: &'static str) -> Harness {
    let script = Script {
        mcp: McpStartup::Connecting,
        ..Script::default()
    };
    let mut ui = Harness::start(name, script);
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
    confirm_switch(&mut ui);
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
    // A gauge is in the ring's place until then, so its id says nothing.
    ui.wait_for_session("the turn's end and its usage", |session| {
        session.usage().is_some() && !session.state().is_busy()
    });
    ui.wait_until("the context ring and the MCP mark", |window, _, _| {
        is_visible(window, "composer-usage") && is_visible(window, "mcp-status-button")
    });
    ui
}

/// Beside the right panel, at its default width and dragged as wide as it
/// goes, the composer's footer stays in the box during a turn, with its
/// widest mode, the MCP mark and the context ring: the model's long name
/// gives way, and attach, the mode and Stop keep their place.
#[test]
fn the_composer_footer_fits_a_narrow_pane() {
    let mut ui = full_footer("composer-footer");
    ui.send("list files");
    ui.wait_until("the turn, which Stop ends", |window, _, _| {
        is_visible(window, "approval-allow-once") && is_visible(window, "composer-stop")
    });
    ui.toggle_panel_key();
    ui.wait_until("the right panel", |window, _, _| {
        is_visible(window, "right-panel")
    });
    ui.shot("wide");
    let wide = ui.bounds_of("composer").size.width;
    ui.act(|window, _| footer_fits(window, px(0.), "composer-stop"));

    // The panel dragged as wide as it goes leaves the pane its narrowest.
    ui.act(|window, cx| {
        let panel = window.find("right-panel").bounds();
        let from = gpui_kit::point(panel.left() + px(2.), panel.center().y);
        window.drag(from, gpui_kit::point(px(0.), from.y), cx);
    });
    shots(&mut ui, "narrow");
    let model = ui.bounds_of("config-panel-name");
    ui.act(|window, _| {
        let prefix = crate::design::text_width("ink…", gpui_kit::rems(0.875), window);
        assert!(
            model.size.width >= prefix,
            "no model prefix: {model:?}, needs {prefix:?}"
        );
    });
    assert!(
        ui.bounds_of("composer").size.width < wide,
        "a narrower pane"
    );
    ui.act(|window, _| footer_fits(window, px(0.), "composer-stop"));
    scale_window(&mut ui, 150, (1800., 1200.));
    ui.shot("large");
    ui.act(|window, _| footer_fits(window, px(0.), "composer-stop"));
}

/// A side chat's footer stays in its box with all it can hold, at the
/// panel's default width, its narrowest and its widest: Stop during a turn,
/// and Send after it.
#[test]
fn a_side_chats_footer_fits_the_panel() {
    let mut ui = full_footer("side-chat-footer");
    ui.send("/side list files");
    ui.wait_for_panel();
    ui.wait_until("the side chat's turn and marks", |window, _, _| {
        let panel = window.find("right-panel").bounds().left();
        [
            "approval-allow-once",
            "composer-stop",
            "composer-usage",
            "mcp-status-button",
        ]
        .iter()
        .all(|&id| right_of(window, panel, id).is_some())
    });
    side_footer_fits(&mut ui, "composer-stop");

    ui.act(|window, cx| {
        window
            .within("right-panel")
            .click("approval-allow-once", cx);
    });
    ui.wait_until("the side chat's answer", |_, cx, app| {
        app.side_chat(cx).is_some_and(|view| {
            let view = view.read(cx);
            view.session().state() == &RunState::Idle && !view.awaits_answer()
        })
    });
    side_footer_fits(&mut ui, "composer-send");
}

/// Asserts the side chat's footer, which `last` ends, fits at the panel's
/// default width, dragged as narrow as it goes, and as wide; then puts the
/// panel back.
fn side_footer_fits(ui: &mut Harness, last: &str) {
    let window = ui.bounds_of("right-panel").right();
    let default = ui.bounds_of("right-panel").left();
    let mut check = |edge: Pixels, step: &str| {
        ui.act(|window, cx| {
            let panel = window.find("right-panel").bounds();
            let grip = panel.left() + px(2.);
            let from = gpui_kit::point(grip, panel.center().y);
            window.drag(from, gpui_kit::point(edge + px(2.), from.y), cx);
        });
        ui.settle();
        shots(ui, &format!("{last}-{step}"));
        let panel = ui.bounds_of("right-panel");
        ui.act(|window, _| {
            footer_fits(window, panel.left(), last);
            let model = right_of(window, panel.left(), "config-panel-name").expect("side model");
            let prefix = crate::design::text_width("ink…", gpui_kit::rems(0.875), window);
            assert!(
                model.size.width >= prefix,
                "{step}: {model:?}, needs {prefix:?}"
            );
        });
        panel.size.width
    };
    let narrowest = check(window, "narrowest");
    let widest = check(px(0.), "widest");
    let default = check(default, "default");
    assert!(
        narrowest < default && default < widest,
        "checked at {narrowest:?}, {default:?} and {widest:?}"
    );
}

/// In windows too narrow for the open sidebar, the right panel and the main
/// pane at its narrowest, the sidebar and the panel give way, the pane keeps
/// [`MIN_PANE_REMS`] and the composer's footer fits. The sidebar the user
/// opens again stays open, until the window narrows. Widened again, the
/// window brings both back. A side that gives way for one the user opens
/// or hides moves with it.
#[test]
fn a_narrow_window_keeps_the_pane_its_room() {
    let mut ui = Harness::start("narrow-window", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    // Until the attach answers, the composer loads and keeps what is sent.
    ui.wait_for_session("old attached", |session| {
        session.id().as_str() == "old" && !session.is_replaying()
    });
    ui.send("list files");
    ui.wait_until("the turn, which Stop ends", |window, _, _| {
        is_visible(window, "approval-allow-once") && is_visible(window, "composer-stop")
    });
    ui.toggle_panel_key();
    ui.wait_until("the right panel", |window, _, _| {
        is_visible(window, "right-panel")
    });

    resize_window(&mut ui, 900.);
    ui.shot("900");
    ui.act(|window, _| {
        assert_pane_fits(window);
        assert!(is_visible(window, "sidebar-rail"), "the sidebar goes first");
        assert!(is_visible(window, "right-panel"), "the panel stays");
    });
    // Opened again, the sidebar stays; the panel goes instead, as it opens:
    // they move together and leave the pane its room all the way.
    ui.act(|window, cx| window.press("secondary-b", cx));
    ui.halfway();
    ui.act(|window, _| assert_pane_fits(window));
    ui.settle();
    ui.act(|window, _| {
        assert_pane_fits(window);
        assert!(
            !is_visible(window, "sidebar-rail"),
            "the sidebar stays open"
        );
        assert!(!is_visible(window, "right-panel"), "the panel goes");
    });

    resize_window(&mut ui, 720.);
    ui.shot("720");
    ui.act(|window, _| {
        assert_pane_fits(window);
        assert!(
            is_visible(window, "sidebar-rail"),
            "narrower, the sidebar goes"
        );
    });

    resize_window(&mut ui, 1200.);
    ui.act(|window, _| {
        assert!(is_visible(window, "right-panel"), "the panel is back");
        assert!(!is_visible(window, "sidebar-rail"), "the sidebar is open");
    });
    ui.shot("widened");

    // The panel the user hides lets the sidebar open again: they move
    // together, leaving the pane its room all the way.
    resize_window(&mut ui, 900.);
    ui.act(|window, cx| window.press("secondary-alt-b", cx));
    ui.halfway();
    ui.act(|window, _| assert_pane_fits(window));
    let halfway = ui.bounds_of("session-view").left();
    ui.settle();
    let open = ui.bounds_of("session-view").left();
    assert!(halfway < open, "the sidebar opens as the panel goes");
    ui.act(|window, _| {
        assert!(!is_visible(window, "sidebar-rail"), "the sidebar is open");
    });
}

/// Makes the window `width` px wide.
fn resize_window(ui: &mut Harness, width: f32) {
    ui.act(|window, cx| {
        window.resize(size(px(width), px(600.)));
        window.bounds_changed(cx);
    });
}

/// Asserts the main pane keeps [`MIN_PANE_REMS`], and the composer's footer
/// fits in it.
fn assert_pane_fits(window: &Window) {
    let pane = window.find("session-view").bounds().size.width;
    assert!(
        pane >= window.rem_size() * MIN_PANE_REMS,
        "the pane is {pane:?}"
    );
    footer_fits(window, px(0.), "composer-stop");
}

/// Asserts the controls of the composer right of `from` sit in order inside
/// it, none over the next: [`FOOTER`], then `last`.
pub(super) fn footer_fits(window: &Window, from: Pixels, last: &str) {
    let find = |id: &str| {
        right_of(window, from, id).unwrap_or_else(|| panic!("no {id} right of {from:?}"))
    };
    let composer = find("composer");
    let shown = FOOTER.into_iter().chain([last]).map(|id| (id, find(id)));
    let mut left = composer.left();
    for (id, bounds) in shown {
        assert!(
            bounds.left() >= left && bounds.size.width > px(0.),
            "{id} at {bounds:?}, left of {left:?} in {composer:?}"
        );
        left = bounds.right();
    }
    assert!(left <= composer.right(), "{last} past {composer:?}");
}

/// Where the first `id` that starts right of `from` is drawn.
fn right_of(window: &Window, from: Pixels, id: &str) -> Option<Bounds<Pixels>> {
    window
        .find_all(SharedString::from(id.to_owned()))
        .iter()
        .map(gpui_kit::test::ElementSnapshot::bounds)
        .find(|bounds| bounds.left() >= from)
}

/// Permission mode stays beside Attach before the first message, too.
#[test]
fn draft_mode_sits_in_the_composer() {
    let mut ui = Harness::start("draft-mode", Script::default());
    ui.open_draft();
    for (scale, width) in [(150, 1200.), (100, 1200.), (100, 390.)] {
        scale_window(&mut ui, scale, (width, 844.));
        shots(&mut ui, &format!("{width}-{scale}"));
        assert_eq!(ui.label("config-mode").as_deref(), Some("Mode, Auto"));
    }
    let mode = ui.bounds_of("config-mode");
    assert!(
        ui.bounds_of("composer").contains(&mode.center()),
        "{mode:?}"
    );
}
