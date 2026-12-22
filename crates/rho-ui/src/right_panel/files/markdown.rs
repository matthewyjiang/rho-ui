//! A Markdown file as [`super::FilesSurface`] previews it: Kit's text view,
//! which starts from the top on new text, kept at the reader's place.

use std::sync::Arc;

use gpui_kit::component::text::{markdown_ast::Node, CaretAffinity, TextView, TextViewState};
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ListOffset, Pixels, Render, Subscription, Window,
};

use super::super::follow::{follow, Followed};

/// A Markdown file's text, and where its blocks start.
#[derive(Debug)]
pub(super) struct Markdown {
    pub(super) source: String,
    /// The line, from 0, each block that Kit's text view lists starts on.
    blocks: Vec<usize>,
}

impl Markdown {
    /// Parses `source`, so call it off the UI thread.
    pub(super) fn new(source: String) -> Self {
        let blocks = blocks(&source);
        Self { source, blocks }
    }

    /// The block that line `line` is in, or the one before it.
    fn block_at(&self, line: usize) -> usize {
        let after = self.blocks.partition_point(|&start| start <= line);
        after.saturating_sub(1)
    }
}

/// The line each top-level block of `source` starts on. Kit's text view
/// lists one for each, the footnotes together after the rest. Text the
/// parser can't read shows as one paragraph.
fn blocks(source: &str) -> Vec<usize> {
    // `markdown` 1.0.0 panics on some text (wooorm/markdown-rs#275).
    let parsed =
        std::panic::catch_unwind(|| markdown::to_mdast(source, &crate::figures::parse_options()));
    let Ok(Ok(Node::Root(root))) = parsed else {
        return vec![0];
    };
    let is_footnote = |node: &Node| matches!(node, Node::FootnoteDefinition(_));
    let footnotes = root.children.iter().any(is_footnote);
    let mut blocks: Vec<usize> = root
        .children
        .iter()
        .filter(|node| !is_footnote(node))
        .filter_map(|node| Some(node.position()?.start.line - 1))
        .collect();
    if footnotes {
        blocks.push(source.split('\n').count());
    }
    blocks
}

/// A place in the source, and how far below the top of the view it is
/// drawn, or above it if negative.
#[derive(Clone, Copy)]
struct Spot {
    offset: usize,
    affinity: CaretAffinity,
    below: Pixels,
}

/// Text given to the view, which it parses in its own time.
struct Pending {
    text: Arc<Markdown>,
    /// What was at the top of the view as the text was given, if the view
    /// was drawn.
    top: Option<Spot>,
}

/// The preview of one Markdown file.
pub(super) struct MarkdownPreview {
    view: Entity<TextViewState>,
    /// The text the view shows.
    shown: Arc<Markdown>,
    pending: Option<Pending>,
    /// Where to have the view exactly, once it has drawn new text at the
    /// right block.
    settle: Option<Spot>,
    _parsed: Subscription,
}

impl MarkdownPreview {
    pub(super) fn new(text: Arc<Markdown>, cx: &mut Context<'_, Self>) -> Self {
        let view = cx.new(|cx| TextViewState::markdown(&text.source, cx).hit_testable(true));
        let parsed = cx.observe(&view, |this, _, cx| this.parsed(cx));
        Self {
            view,
            shown: text,
            pending: None,
            settle: None,
            _parsed: parsed,
        }
    }

    /// Shows `text` instead, with the line at the top of the view where it
    /// was.
    pub(super) fn set_text(&mut self, text: Arc<Markdown>, cx: &mut Context<'_, Self>) {
        let top = match self.pending.take() {
            Some(pending) => pending.top,
            None => self.top(cx),
        };
        self.view
            .update(cx, |view, cx| view.set_text(&text.source, cx));
        self.pending = Some(Pending { text, top });
    }

    /// What is drawn at the top of the view.
    fn top(&self, cx: &Context<'_, Self>) -> Option<Spot> {
        let view = self.view.read(cx);
        let corner = view.list_state().viewport_bounds().origin;
        let hit = view.source_offset_for_point(corner)?;
        let drawn = view.bounds_for_source_offset(hit.offset(), hit.affinity())?;
        Some(Spot {
            offset: hit.offset(),
            affinity: hit.affinity(),
            below: drawn.top() - corner.y,
        })
    }

    /// The view changed: once it has parsed the text it was given, scrolls
    /// it to the reader's place before it draws.
    fn parsed(&mut self, cx: &mut Context<'_, Self>) {
        let view = self.view.read(cx);
        let Some(Pending { text, top }) = self
            .pending
            .take_if(|pending| view.rendered_text().source() == pending.text.source)
        else {
            return;
        };
        let list = view.list_state().clone();
        let at = list.logical_scroll_top();
        let old = std::mem::replace(&mut self.shown, Arc::clone(&text));
        // At the start of the file, the reader stays there.
        if at.item_ix == 0 && at.offset_in_item <= Pixels::ZERO {
            return;
        }
        let old_lines: Vec<&str> = old.source.split('\n').collect();
        let new_lines: Vec<&str> = text.source.split('\n').collect();
        let start = old.blocks.get(at.item_ix).copied();
        let start = start.unwrap_or(old_lines.len() - 1);
        let (line, column) = match top {
            Some(top) => position(&old.source, top.offset),
            None => (start, 0),
        };
        let Some(went) = follow(&old_lines, &new_lines, line) else {
            return;
        };
        let block = text.block_at(went.line());
        // The rest of a block it was partway through is where it was.
        let same_block = follow(&old_lines, &new_lines, start).and_then(Followed::same)
            == text.blocks.get(block).copied();
        // The view starts from the top if the list doesn't have as many
        // items as the text has blocks.
        list.reset(text.blocks.len());
        list.scroll_to(ListOffset {
            item_ix: block,
            offset_in_item: if same_block {
                at.offset_in_item
            } else {
                Pixels::ZERO
            },
        });
        // Lines may have come or gone inside the block, above the reader's.
        self.settle = top.map(|top| {
            let start: usize = new_lines[..went.line()].iter().map(|l| l.len() + 1).sum();
            match went {
                Followed::Same(_) => Spot {
                    offset: start + column,
                    ..top
                },
                Followed::Near(_) => Spot {
                    offset: start,
                    affinity: CaretAffinity::Downstream,
                    ..top
                },
            }
        });
        cx.notify();
    }

    /// Scrolls the view by however far `spot` was drawn from its place.
    fn settle(&mut self, spot: Spot, cx: &mut Context<'_, Self>) {
        let view = self.view.read(cx);
        let list = view.list_state();
        let Some(drawn) = view.bounds_for_source_offset(spot.offset, spot.affinity) else {
            return;
        };
        let off = drawn.top() - list.viewport_bounds().top() - spot.below;
        if off != Pixels::ZERO {
            list.scroll_by(off);
            cx.notify();
        }
    }

    /// The text the view shows, for UI tests.
    #[cfg(test)]
    pub(super) fn text(&self) -> &str {
        &self.shown.source
    }

    /// The first line drawn whole, for UI tests.
    #[cfg(test)]
    pub(super) fn top_line(&self, cx: &gpui_kit::App) -> Option<String> {
        let view = self.view.read(cx);
        let top = view.list_state().viewport_bounds().top();
        let mut offset = 0;
        for line in self.shown.source.split('\n') {
            let end = offset + line.len();
            let drawn = view.bounds_for_source_offset(end, CaretAffinity::Upstream);
            if !line.is_empty() && drawn.is_some_and(|drawn| drawn.top() >= top) {
                return Some(line.to_owned());
            }
            offset = end + 1;
        }
        None
    }
}

/// The line `offset` of `text` is on, from 0, and how far into it, in bytes.
fn position(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset];
    let start = before.rfind('\n').map_or(0, |at| at + 1);
    (before.matches('\n').count(), offset - start)
}

impl Render for MarkdownPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        if let Some(spot) = self.settle.take() {
            // Runs after this frame has painted, which finds the spot.
            let this = cx.entity();
            cx.defer(move |cx| this.update(cx, |this, cx| this.settle(spot, cx)));
        }
        TextView::new(&self.view)
            .scrollable(true)
            .on_link_click(crate::web_link::open)
            .selectable(true)
    }
}
