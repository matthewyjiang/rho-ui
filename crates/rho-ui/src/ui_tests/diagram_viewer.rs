//! A diagram in a message, opened in the lightbox (`lightbox/drawing.rs`).

use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use rho_ui_core::{fake_daemon::Script, Entry, RunState};

use crate::lightbox::drawing::REST;

use super::{is_visible, scale_window, shots, Harness};

/// A diagram scaled down to fit its message opens in the lightbox, by a
/// click or the keyboard, where it shows larger.
#[test]
fn a_wide_diagram_opens_larger() {
    let mut ui = Harness::start("diagram-viewer", Script::default());
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("figures");
    ui.wait_for_session("the reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let wide: &'static str = match ui.session().entries().last() {
        Some(Entry::Agent(message)) => {
            let start = message.text().find("```mermaid\nflowchart LR");
            format!("diagram-{}", start.expect("the wide diagram")).leak()
        }
        other => panic!("the reply is last: {other:?}"),
    };
    ui.wait_until("the diagram", |window, _, _| is_visible(window, wide));

    ui.act(|window, cx| window.within(wide).click("picture", cx));
    ui.wait_until("the lightbox", |window, _, _| {
        is_visible(window, "lightbox-picture")
    });
    // The dialog fades in.
    ui.cx.advance_clock(Duration::from_secs(1));
    let column = ui.bounds_of(wide).size.width;
    shots(&mut ui, "opened");
    ui.act(|window, cx| window.press("1", cx));
    assert!(ui.bounds_of("lightbox-picture").size.width > column);
    let redraw = REST * 2;
    ui.cx.advance_clock(redraw);
    shots(&mut ui, "full-size");
    ui.act(|window, cx| window.press("+", cx));
    ui.act(|window, cx| window.press("+", cx));
    ui.cx.advance_clock(redraw);
    shots(&mut ui, "zoomed");
    ui.act(|window, cx| window.press("0", cx));
    scale_window(&mut ui, 100, (600., 700.));
    ui.cx.advance_clock(redraw);
    ui.settle();
    ui.shot("narrow");
    scale_window(&mut ui, 100, (1200., 800.));
    ui.act(|window, cx| window.press("escape", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the lightbox closed", |window, _, _| {
        !is_visible(window, "lightbox")
    });
    let on_picture = |ui: &mut Harness| {
        let read = ui.cx.update_window(ui.window, |_, window, _| {
            window.within(wide).find("picture").focused()
        });
        read.expect("window is open") == Some(true)
    };
    assert!(
        !on_picture(&mut ui),
        "a click leaves the keyboard where it was"
    );
    let reached = (0..60).any(|_| {
        ui.act(|window, cx| window.press("shift-tab", cx));
        on_picture(&mut ui)
    });
    assert!(reached, "Tab reaches the diagram");
    ui.shot("focused");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the lightbox again", |window, _, _| {
        is_visible(window, "lightbox-picture")
    });
}
