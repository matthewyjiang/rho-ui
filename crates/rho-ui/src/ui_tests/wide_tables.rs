//! Tables wider than their place, in a window with room for the sides.

use gpui_kit::{point, InputEvent as _, ScrollDelta, ScrollEvent};

use super::{narrow_transcript::delivered, *};
use crate::design::PROSE_WIDTH;

/// Scrolls at the middle of element `id`, by `x` and `y`.
fn scroll(ui: &mut Harness, id: &SharedString, x: f32, y: f32) {
    ui.act(|window, cx| {
        let scroll = ScrollEvent {
            position: window.find(id.clone()).bounds().center(),
            delta: ScrollDelta::Pixels(point(px(x), px(y))),
            ..Default::default()
        };
        window.dispatch_event(scroll.to_platform_input(), cx);
    });
    ui.settle();
}

/// Whether the left and the right edge of the table that is all of reply `id`
/// are shaded, seen above its first row's words.
fn shaded_edges(ui: &mut Harness, id: &SharedString) -> (bool, bool) {
    let reply = ui.bounds_of(id.clone());
    let rem = ui.cx.update(|cx| cx.theme().font_size);
    let right = f64::from(reply.left() + PROSE_WIDTH.to_pixels(rem));
    let [left, top] = [reply.left(), reply.top()].map(f64::from);
    // Under the round corners.
    let rows = top + 9.0..top + 11.;
    let mut is_shaded = |strip| !ui.drawn_rows(left + 20., strip, rows.clone()).is_empty();
    (
        is_shaded(left + 2.0..left + 3.),
        is_shaded(right - 3.0..right - 2.),
    )
}

/// `columns` columns, the last of which holds "zulu".
fn table(columns: usize) -> String {
    let row =
        |cell: &str, last: &str| format!("|{}{last}|", format!("{cell}|").repeat(columns - 1));
    [
        row("Component", "Last"),
        row("---", "---"),
        row("transcript", "zulu"),
    ]
    .join("\n")
}

/// The columns a table has no room for are reached by scrolling it sideways,
/// or by a find that matches there, and an edge with more beyond it is shaded.
/// The transcript still scrolls up and down over it.
#[test]
fn a_wide_table_scrolls_sideways_to_its_last_column() {
    let mut ui = Harness::start("wide-table", Script::default());
    replied(&mut ui);
    let (_, narrow) = delivered(&mut ui, &table(3));
    ui.settle();
    assert_eq!(shaded_edges(&mut ui, &narrow), (false, false), "it fits");
    let (_, wide) = delivered(&mut ui, &table(12));
    ui.settle();
    shots(&mut ui, "start");
    assert_eq!(shaded_edges(&mut ui, &wide), (false, true), "at its start");

    scale_window(&mut ui, 100, (1100., 300.));
    let was = ui.bounds_of(wide.clone());
    scroll(&mut ui, &wide, 0., 60.);
    assert!(ui.bounds_of(wide.clone()).top() > was.top());
    assert_eq!(shaded_edges(&mut ui, &wide), (false, true), "scrolled up");
    let was = ui.bounds_of(wide.clone());
    scroll(&mut ui, &wide, -5000., 0.);
    assert_eq!(shaded_edges(&mut ui, &wide), (true, false), "at its end");
    scroll(&mut ui, &wide, 5000., 0.);
    assert_eq!(shaded_edges(&mut ui, &wide), (false, true), "back");
    assert_eq!(ui.bounds_of(wide.clone()), was);

    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("zulu", cx));
    let count = |ui: &mut Harness, count: &str| {
        ui.wait_until(count, |window, _, _| {
            label_of(window, "find-count").as_deref() == Some(count)
        });
    };
    // The table above has a match too.
    count(&mut ui, "1 of 2");
    ui.act(|window, cx| window.press("enter", cx));
    count(&mut ui, "2 of 2");
    ui.settle();
    shots(&mut ui, "found");
    assert_eq!(shaded_edges(&mut ui, &wide), (true, false), "at the match");
}
