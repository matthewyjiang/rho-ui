//! Markdown tables wider than their place, which scroll sideways in it.
//!
//! Kit scrolls them. It neither shows that more is beyond an edge nor scrolls
//! to a match of find in a column out of view, so [`edges`] does.

use gpui_kit::component::text::{TableData, TextView, TextViewState, TextViewStyle};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    canvas, point, App, Entity, IntoElement, Overflow, Pixels, ScrollHandle, Styled as _, Window,
};

use crate::design::shade_edges;

/// The most columns that share the room there is, however little. Once a table
/// may scroll, Kit gives a column of prose 160 to 480 px, so on a phone a name
/// beside a sentence would scroll though its words have room. In a page 390 px
/// wide, 0.8% of the user guide's words are wider than a third of a table, and
/// 3.5% than a quarter.
const MOST_SHARING: usize = 3;

/// Draws `view` of `text` in `style`, where tables of more than
/// [`MOST_SHARING`] columns scroll sideways if they are too wide. A view has
/// one style, so one such table has the others in it scroll too.
pub(crate) fn draw(
    view: TextView,
    text: &Entity<TextViewState>,
    mut style: TextViewStyle,
    cx: &App,
) -> TextView {
    if !scrolls(text, cx) {
        return view.style(style);
    }
    // The text's width, which is all that Kit scrolls a table over, and its
    // own least width for a column.
    style.table.size.width = None;
    style.table_cell.min_size.width = None;
    scrolling(view, style)
}

/// [`draw`] in a bubble. Kit cuts the round corners of a table that scrolls out
/// in the page's color, which shows on a bubble's, so there they are square.
pub(crate) fn draw_in_bubble(
    view: TextView,
    text: &Entity<TextViewState>,
    mut style: TextViewStyle,
    cx: &App,
) -> TextView {
    if scrolls(text, cx) {
        style.table = style.table.rounded_none();
    }
    draw(view, text, style, cx)
}

fn scrolls(text: &Entity<TextViewState>, cx: &App) -> bool {
    most_columns(text.read(cx).rendered_text().source()) > MOST_SHARING
}

/// The columns of the widest table in `markdown`, by the line under its header,
/// which an HTML table doesn't have.
fn most_columns(markdown: &str) -> usize {
    let columns = |line: &str| {
        let is_rule = line.contains('-')
            && line
                .chars()
                .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '>'));
        let cells = line.split('|').filter(|cell| cell.contains('-'));
        if is_rule {
            cells.count()
        } else {
            0
        }
    };
    markdown.lines().map(columns).max().unwrap_or(0)
}

/// Draws `view` in `style`, where a table too wide for its place scrolls
/// sideways.
pub(crate) fn scrolling(view: TextView, mut style: TextViewStyle) -> TextView {
    style.table.overflow.x = Some(Overflow::Scroll);
    view.style(style).table_actions(edges)
}

/// Shades the edges of `table` that more is beyond, and scrolls it to the text
/// that is to come into view. It takes no room: what Kit draws under a table is
/// 0.25 rem below it.
fn edges(table: &TableData, window: &mut Window, cx: &mut App) -> impl IntoElement {
    // The state Kit keeps the table's scroll position in: it calls this where
    // it reads that itself, so the same key finds it. Not for an HTML table
    // further down its block, whose place in it Kit doesn't tell here.
    let key = ("table-scroll", table.span.clone().unwrap_or_default().start);
    let scroll = window
        .use_keyed_state(key, cx, |_, _| ScrollHandle::default())
        .read(cx)
        .clone();
    let reveals = scroll.clone();
    canvas(
        move |_, window, _| reveal(&reveals, window),
        move |_, (), window, cx| {
            let round = cx.theme().semantic_tokens().radius.md;
            shade_edges(&scroll, scroll.bounds(), round, window, cx);
        },
    )
    .h_0()
    .mt_neg_1()
}

/// Scrolls a table to the text in it that asks to be scrolled to, which the
/// transcript's list does only up and down.
fn reveal(scroll: &ScrollHandle, window: &mut Window) {
    let Some(text) = window.take_autoscroll() else {
        return;
    };
    window.request_autoscroll(text);
    let table = scroll.bounds();
    let is_inside = table.top() <= text.top() && text.bottom() <= table.bottom();
    // Kit tells where a match's first letter is. The rest has a quarter of the
    // table to show in.
    let is_shown =
        table.left() <= text.left() && text.right() <= table.right() - table.size.width / 4.;
    if is_inside && !is_shown {
        let at = scroll.offset();
        let x = at.x + table.center().x - text.center().x;
        scroll.set_offset(point(x.clamp(-scroll.max_offset().x, Pixels::ZERO), at.y));
        window.request_animation_frame();
    }
}
