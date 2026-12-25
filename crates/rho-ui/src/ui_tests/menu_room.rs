//! Menus and pickers in a window shorter than they are, a phone's under its
//! keyboard.

use gpui_kit::{point, InputEvent as _, MouseMoveEvent, ScrollDelta};
use rho_ui_core::fake_daemon::{export::Exports, Pose};

use super::*;
use crate::right_panel::Surface;

/// As high as a phone held on its side, and as narrow as a phone's layout
/// needs it.
const SHORT: (f32, f32) = (700., 320.);
/// The same above its keyboard.
const STRIP: (f32, f32) = (700., 149.);
/// Lower still: less than the mode's menu, which has a cap of its own, and
/// enough to show its button.
const LOW: (f32, f32) = (700., 124.);

/// Opens the session `old`.
fn start(name: &'static str) -> Harness {
    let script = Script {
        // For a menu longer than the strip.
        exports: Exports::Held,
        ..Script::default()
    };
    let mut ui = Harness::start(name, script);
    scale_window(&mut ui, 100, SHORT);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "toggle-sidebar")
    });
    ui.toggle_pane("toggle-sidebar");
    ui.click("session-local-old");
    ui.wait_until("the session, open to change", |window, _, _| {
        is_usable(window, "config-panel")
    });
    ui.settle();
    ui
}

/// Kit lets a menu run off a short window. Its last item is still reached.
#[test]
fn a_menu_fits_a_short_window() {
    let mut ui = start("menu-room");
    for (page, name) in [(SHORT, "short"), (STRIP, "strip"), (LOW, "low")] {
        scale_window(&mut ui, 100, page);
        for menu in ["session-menu", "config-mode"] {
            ui.click(menu);
            ui.settle();
            ui.act(|window, cx| {
                let down = ScrollDelta::Pixels(point(px(0.), px(-1000.)));
                window.scroll("popup-menu", down, cx);
            });
            ui.settle();
            shots(&mut ui, &format!("{name}-{menu}"));
            assert!(is_whole(&mut ui, "popup-menu"), "{name} {menu}");
            assert!(last_is_whole(&mut ui, "popup-menu"), "{name} {menu}");
            ui.act(|window, cx| window.press("escape", cx));
            ui.settle();
        }
    }
}

/// A menu open as a phone's keyboard comes up gives way to it, hands the
/// keyboard back as ever, and does what its items say.
#[test]
fn an_open_menu_fits_a_page_that_gets_shorter() {
    let mut ui = start("menu-shorter");
    let mut before = None;
    ui.act(|window, cx| before = window.focused(cx));
    ui.click("session-menu");
    ui.settle();
    scale_window(&mut ui, 100, STRIP);
    shots(&mut ui, "strip");
    assert!(is_whole(&mut ui, "popup-menu"));
    ui.act(|window, cx| {
        let down = ScrollDelta::Pixels(point(px(0.), px(-1000.)));
        window.scroll("popup-menu", down, cx);
    });
    ui.settle();
    shots(&mut ui, "strip-end");
    assert!(last_is_whole(&mut ui, "popup-menu"));
    ui.act(|window, cx| window.press("escape", cx));
    ui.settle();
    ui.act(|window, cx| {
        assert!(!is_visible(window, "popup-menu"));
        assert_eq!(window.focused(cx), before);
    });

    scale_window(&mut ui, 100, SHORT);
    ui.click("session-menu");
    ui.settle();
    scale_window(&mut ui, 100, STRIP);
    click_label(&mut ui, "History");
    ui.wait_until("History's tab", |_, cx, app| {
        app.panel_tabs(cx) == [Surface::History]
    });
}

/// The card at the head of a row's menu scrolls away to its last item, long
/// as it is.
#[test]
fn a_rows_menu_fits_a_short_window_under_its_card() {
    let mut ui = start("card-room");
    for id in ["n1", "n2", "n3"] {
        ui.fake().start_session("old", id, id, Started::Idle);
        ui.fake().pose(
            id,
            Pose::Question("Which of the two importers should stay?"),
        );
    }
    ui.toggle_pane("toggle-sidebar");
    ui.wait_for_label("session-local-old-status", "3 need you");
    ui.act(|window, cx| window.right_click("session-local-old", cx));
    ui.settle();
    shots(&mut ui, "head");
    assert!(is_whole(&mut ui, "popup-menu"));
    assert!(!last_is_whole(&mut ui, "popup-menu"), "it scrolls");
    ui.act(|window, cx| {
        let down = ScrollDelta::Pixels(point(px(0.), px(-1000.)));
        window.scroll("popup-menu", down, cx);
    });
    ui.settle();
    shots(&mut ui, "end");
    assert!(last_is_whole(&mut ui, "popup-menu"));
}

/// A capped menu still opens a submenu under a mouse, beside it.
#[test]
fn a_mouse_opens_a_submenu_in_a_short_window() {
    let mut ui = start("submenu-room");
    ui.toggle_pane("toggle-sidebar");
    ui.act(|window, cx| window.right_click("session-local-old", cx));
    ui.settle();
    ui.act(|window, cx| {
        let over = MouseMoveEvent {
            position: window.find_by_label("Copy").bounds().center(),
            ..MouseMoveEvent::default()
        };
        window.dispatch_event(over.to_platform_input(), cx);
    });
    ui.wait_until("Copy's submenu", |window, _, _| {
        window
            .try_find_by_label("Folder path")
            .is_some_and(|it| within(window, &it))
    });
    shots(&mut ui, "short");
}

/// The filter's rows give way under its header, down to the last of them.
#[test]
fn a_popovers_list_gives_way_in_a_short_window() {
    let daemon = FakeDaemon::start(Script::default());
    let machines = Machines {
        projects: Projects::of(["/w/a", "/w/b", "/w/c", "/w/d", "/w/e", "/w/f"]),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("popover-room", daemon.target(), Some(daemon), machines);
    ui.wait_until("the filter", |window, _, _| {
        is_visible(window, "sidebar-filter")
    });
    scale_window(&mut ui, 100, STRIP);
    ui.toggle_pane("toggle-sidebar");
    ui.click("sidebar-filter");
    ui.settle();
    shots(&mut ui, "strip");
    assert!(is_whole(&mut ui, "sidebar-filter-menu"));
    assert!(
        !is_whole(&mut ui, "filter-project-local:/w/f"),
        "it scrolls"
    );
    ui.act(|window, cx| {
        let down = ScrollDelta::Pixels(point(px(0.), px(-1000.)));
        window.scroll("sidebar-filter-menu", down, cx);
    });
    ui.settle();
    shots(&mut ui, "strip-end");
    let end = ui.bounds_of("sidebar-filter-menu").bottom();
    let last = ui.bounds_of("filter-project-local:/w/f");
    assert!(last.bottom() <= end, "{last:?} is under {end}");
}

/// The model picker is whole, with its levels clear of the list, at a large
/// UI scale too, and has a model to pick above the keyboard its search
/// raises.
#[test]
fn the_model_picker_fits_a_short_window() {
    let mut ui = start("model-room");
    ui.click("config-panel");
    ui.settle();
    for (scale, name) in [(100, "short"), (150, "short-150")] {
        scale_window(&mut ui, scale, SHORT);
        shots(&mut ui, name);
        ui.act(|window, _| {
            let panel = window.find("config-panel-content");
            let bar = window.find("config-reasoning-low");
            assert!(within(window, &panel));
            assert!(within(window, &bar), "no levels at {scale}%");
            for row in window.elements() {
                let in_list = row.path().contains(&"config-panel-content".into())
                    && (row.path().iter()).any(|part| part.to_string().starts_with("model-"));
                assert!(
                    !in_list || !row.visible() || row.bounds().top() < bar.bounds().top(),
                    "{:?} is under the levels",
                    row.path().last()
                );
            }
        });
    }
    scale_window(&mut ui, 100, STRIP);
    shots(&mut ui, "strip");
    assert!(is_whole(&mut ui, "config-panel-content"));
    ui.act(|window, _| {
        let panel = window.find("config-panel-content").bounds();
        let model = window.find("model-fake/small").bounds();
        assert!(panel.contains(&model.center()), "no room for a model");
    });
}
