//! Dialogs in a window much shorter than they are, a phone's under its
//! keyboard: Kit cuts off what it doesn't scroll.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::{point, ScrollDelta};

use super::{configured, *};
use crate::confirm::{Confirmation, Stakes};

/// As high as a phone held on its side, and as narrow as a phone's layout
/// needs it.
const SHORT: (f32, f32) = (700., 320.);
/// The same above its keyboard.
pub(super) const STRIP: (f32, f32) = (700., 149.);
/// A phone's held upright, above its keyboard.
const UPRIGHT: (f32, f32) = (402., 432.);

/// The palette's last command is reached, and all a question says, with its
/// buttons in view throughout.
#[test]
fn a_palette_and_a_question_reach_their_end_in_a_short_window() {
    let mut ui = Harness::start("short-dialogs", Script::default());
    for (page, name) in [(SHORT, "short"), (STRIP, "strip")] {
        scale_window(&mut ui, 100, page);
        ui.act(|window, cx| window.dispatch_action(Box::new(crate::ShowCommands), cx));
        ui.settle();
        ui.act(|window, cx| window.press("up", cx));
        ui.settle();
        shots(&mut ui, &format!("{name}-commands"));
        assert!(last_is_whole(&mut ui, "command-list"), "{name}");
        ui.act(|window, cx| window.press("escape", cx));
        ui.settle();
    }

    for (page, name) in [(STRIP, "strip"), (UPRIGHT, "upright")] {
        scale_window(&mut ui, 100, page);
        ui.act(|window, cx| {
            let question = Confirmation {
                icon: Lucide::Trash,
                stakes: Stakes::Loss,
                title: "Remove box?".into(),
                // More than either has room for.
                consequence: "Its sessions stay on the machine. ".repeat(30).into(),
                confirm: "Remove".into(),
            };
            question.ask(window, cx, |_, _| {});
        });
        ui.settle();
        shots(&mut ui, &format!("{name}-question"));
        assert!(is_in_dialog(&mut ui, "confirm-ok"), "{name}");
        assert!(!says_all(&mut ui), "{name}: the text is short");
        let down = ScrollDelta::Pixels(point(px(0.), px(-1000.)));
        ui.act(|window, cx| window.scroll("surface", down, cx));
        ui.settle();
        assert!(says_all(&mut ui), "{name}: cut off");
        ui.act(|window, cx| window.press("escape", cx));
        ui.settle();
    }
}

/// The project window's list gives way to a short window, and the ways to
/// go on under it stay in the dialog.
#[test]
fn the_project_window_keeps_its_ways_on_in_a_short_window() {
    let daemon = FakeDaemon::start(Script::default());
    let projects = [
        "/w/a", "/w/b", "/w/c", "/w/d", "/w/e", "/w/f", "/w/g", "/w/h",
    ];
    let mut ui = Harness::open(
        "short-projects",
        daemon.target(),
        Some(daemon),
        Projects::of(projects),
    );
    ui.choose_new("Session");
    ui.wait_until("the window", |window, _, _| {
        is_visible(window, "project-picker")
    });
    scale_window(&mut ui, 100, SHORT);
    shots(&mut ui, "short");
    for id in ["project-none", "project-add"] {
        assert!(is_in_dialog(&mut ui, id), "{id} is cut off");
    }
}

/// Element `id` is drawn whole, inside the dialog it is part of.
pub(super) fn is_in_dialog(ui: &mut Harness, id: &'static str) -> bool {
    let mut inside = false;
    ui.act(|window, _| {
        let elements = window.elements();
        inside = window.try_find(id).is_some_and(|it| {
            let dialog = elements
                .iter()
                .find(|dialog| {
                    dialog.path().last() == Some(&"surface".into())
                        && it.path().starts_with(dialog.path())
                })
                .expect("a dialog around it")
                .bounds();
            let at = it.bounds();
            dialog.contains(&at.origin) && dialog.contains(&at.bottom_right())
        });
    });
    inside && is_whole(ui, id)
}

/// The end of a question's text shows, above its buttons.
fn says_all(ui: &mut Harness) -> bool {
    let mut all = false;
    ui.act(|window, _| {
        let end = window.find("confirm-ok").bounds().top();
        all = (window.try_find("confirm-says")).is_some_and(|says| says.bounds().bottom() <= end);
    });
    all
}

/// A form longer than the window scrolls to its buttons.
#[test]
fn a_form_scrolls_to_its_buttons_in_a_short_window() {
    let mut ui = configured::open_with_s1("short-form", Script::default());
    click_label(&mut ui, "Hooks");
    scale_window(&mut ui, 100, SHORT);
    configured::reveal(&mut ui, "hooks-add");
    ui.click("hooks-add");
    ui.wait_until("the form", |window, _, _| {
        is_visible(window, "hooks-command")
    });
    ui.settle();
    shots(&mut ui, "form");

    assert!(
        !is_in_dialog(&mut ui, "hooks-save"),
        "a form longer than the page"
    );
    for _ in 0..4 {
        let down = ScrollDelta::Pixels(point(px(0.), px(-400.)));
        // Settings is the dialog under it.
        ui.act(|window, cx| window.within("dialog-1").scroll("surface", down, cx));
        ui.settle();
    }
    shots(&mut ui, "form-end");
    assert!(is_in_dialog(&mut ui, "hooks-save"));
}
