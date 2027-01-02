//! PR screenshots side by side. Kit measures inline objects at their
//! intrinsic width, before the cell width is known. A block can give the
//! pictures real flex cells, at the cost of selecting the table as a unit.

use gpui_kit::base::{RoundedFrameCover, ScrollableMask};
use gpui_kit::component::text::{
    markdown_ast as mdast, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
};
use gpui_kit::component::{v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, Axis, InteractiveElement as _, IntoElement, ParentElement as _,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled, Window,
};

use super::{Plugin, COLUMN_FLOOR};
use rho_ui_core::text_links::TextPicture;

pub(crate) struct Comparison(pub(crate) Plugin);

enum Cell {
    Text(SharedString),
    Picture { start: usize, wanted: TextPicture },
}

struct Table {
    rows: Vec<Vec<Cell>>,
    columns: usize,
}

impl MarkdownPlugin for Comparison {
    fn name(&self) -> &'static str {
        "picture-comparison"
    }

    fn is_block(&self) -> bool {
        true
    }

    // Only plain rectangular tables with a row of pictures. Decline the
    // whole table rather than losing even one link, mark or alignment.
    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let mdast::Node::Table(table) = node else {
            return None;
        };
        let columns = table.align.len();
        if columns < 2 || table.align.iter().any(|a| *a != mdast::AlignKind::None) {
            return None;
        }
        let mut rows = Vec::new();
        let mut text = String::new();
        let mut comparison = false;
        for row in &table.children {
            let mdast::Node::TableRow(row) = row else {
                return None;
            };
            if row.children.len() != columns {
                return None;
            }
            if !rows.is_empty() {
                text.push('\n');
            }
            let mut cells = Vec::new();
            for cell in &row.children {
                let mdast::Node::TableCell(cell) = cell else {
                    return None;
                };
                if !cells.is_empty() {
                    text.push('\t');
                }
                cells.push(match cell.children.as_slice() {
                    [mdast::Node::Text(label)] => {
                        text.push_str(&label.value);
                        Cell::Text(label.value.clone().into())
                    }
                    [mdast::Node::Image(image)] if !rows.is_empty() => {
                        let wanted = self.0.data.take(TextPicture::from(image))?;
                        text.push_str(wanted.name());
                        Cell::Picture {
                            start: cx.offset() + image.position.as_ref()?.start.offset,
                            wanted,
                        }
                    }
                    _ => return None,
                });
            }
            comparison |= cells
                .iter()
                .all(|cell| matches!(cell, Cell::Picture { .. }));
            rows.push(cells);
        }
        if !comparison {
            return None;
        }
        Some(
            MarkdownNode::new(self.name(), Table { rows, columns })
                .text(text)
                .markdown(cx.node_source(node)?.to_owned()),
        )
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "match Kit's table column floor and 7px vertical cell padding"
    )]
    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(table) = node.data::<Table>() else {
            return div();
        };
        let start = node.source_range().map_or(0, |span| span.start);
        let id = ("picture-comparison", start);
        let scroll = window
            .use_keyed_state(id, cx, |_, _| ScrollHandle::default())
            .read(cx)
            .clone();
        let theme = cx.theme();
        let radius = theme.radius_tokens().md;
        let border = theme.border;
        let hover = theme.table_hover;
        let head = theme.table_head;
        let foreground = theme.table_head_foreground;
        let font = window.text_style().font_size.to_pixels(window.rem_size());
        let frame = div()
            .id(id)
            .w_full()
            .overflow_hidden()
            .track_scroll(&scroll)
            .border_1()
            .border_color(border)
            .rounded(radius)
            .bg(theme.semantic_tokens().colors.surface)
            .text_size(font * (14. / 15.));
        let mut track = v_flex().min_w_full().w(px(COLUMN_FLOOR) * table.columns);
        for (r, cells) in table.rows.iter().enumerate() {
            let mut row = div()
                .id(("row", r))
                .flex()
                .w_full()
                .border_color(border)
                .when(r + 1 < table.rows.len(), Styled::border_b_1)
                .when(r == 0, |row| row.bg(head).text_color(foreground))
                .when(r > 0, |row| row.hover(|style| style.bg(hover)));
            for (i, cell) in cells.iter().enumerate() {
                if i > 0 {
                    row = row.child(div().border_r_1().border_color(border).flex_shrink_0());
                }
                let content: AnyElement = match cell {
                    Cell::Text(label) => div().child(label.clone()).into_any_element(),
                    Cell::Picture { start, wanted } => {
                        self.0.picture(*start, 0, wanted, window, cx)
                    }
                };
                row = row.child(div().flex_1().min_w_0().px_3().py(px(7.)).child(content));
            }
            track = track.child(row);
        }
        // Keep the gesture mask stationary as the row track scrolls, like
        // Kit's native tables. Vertical gestures still scroll the PR page.
        div()
            .w_full()
            .relative()
            .child(frame.child(track))
            .child(ScrollableMask::new(Axis::Horizontal, &scroll).id(id))
            .child(RoundedFrameCover::uniform(radius))
    }
}
