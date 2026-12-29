//! A Markdown file as [`super::FilesSurface`] previews it: Kit's text view,
//! which starts from the top on new text, kept at the reader's place.

use std::{collections::HashSet, sync::Arc};

use gpui_kit::component::text::{markdown_ast::Node, CaretAffinity, TextViewState};
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ListOffset, Pixels, Render, Subscription, Window,
};

use super::super::{
    follow::{follow_offset, Followed},
    links::TabLinks,
};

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
/// lists one for each, the footnotes that are referenced together after the
/// rest. Text the parser can't read shows as one paragraph.
fn blocks(source: &str) -> Vec<usize> {
    // `markdown` 1.0.0 panics on some text (wooorm/markdown-rs#275).
    let parsed =
        std::panic::catch_unwind(|| markdown::to_mdast(source, &crate::figures::parse_options()));
    let Ok(Ok(root)) = parsed else {
        return vec![0];
    };
    let mut blocks: Vec<usize> = root
        .children()
        .into_iter()
        .flatten()
        .filter(|node| !matches!(node, Node::FootnoteDefinition(_)))
        .filter_map(|node| Some(node.position()?.start.line - 1))
        .collect();
    let mut notes = Footnotes::default();
    notes.collect(&root);
    if !notes.defined.is_disjoint(&notes.referenced) {
        blocks.push(source.split('\n').count());
    }
    blocks
}

/// The footnotes a document defines, at any depth, and those its text
/// outside them references.
#[derive(Default)]
struct Footnotes<'a> {
    defined: HashSet<&'a str>,
    referenced: HashSet<&'a str>,
}

impl<'a> Footnotes<'a> {
    fn collect(&mut self, tree: &'a Node) {
        let children = tree.children().into_iter().flatten();
        match tree {
            Node::FootnoteReference(note) => {
                self.referenced.insert(&note.identifier);
            }
            Node::FootnoteDefinition(note) => {
                self.defined.insert(&note.identifier);
                let mut inside = Footnotes::default();
                children.for_each(|child| inside.collect(child));
                self.defined.extend(inside.defined);
            }
            _ => children.for_each(|child| self.collect(child)),
        }
    }
}

/// A place in the source, and how far below the top of the view it is
/// drawn, or above it if negative.
#[derive(Clone, Copy)]
struct Spot {
    offset: usize,
    affinity: CaretAffinity,
    below: Pixels,
    /// Where the list was scrolled to. Kit places no text of an HTML block,
    /// so inside a tall one this is an earlier place than the list's.
    scrolled: ListOffset,
}

/// The preview of one Markdown file.
pub(super) struct MarkdownPreview {
    view: Entity<TextViewState>,
    /// The file's folder, which its links are from: from the session's
    /// folder, or absolute.
    folder: String,
    links: TabLinks,
    /// The text the view shows.
    shown: Arc<Markdown>,
    /// Text given to the view, which it parses in its own time.
    pending: Option<Arc<Markdown>>,
    /// What of [`Self::shown`] belongs at the top of the view: what the last
    /// paint had there, followed through any text that came since.
    top: Option<Spot>,
    /// Whether the last paint had [`Self::top`] there. The next one may only
    /// have its block there, and then the view scrolls by the rest.
    settled: bool,
    _parsed: Subscription,
}

impl MarkdownPreview {
    pub(super) fn new(
        text: Arc<Markdown>,
        folder: String,
        links: TabLinks,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let view = cx.new(|cx| TextViewState::markdown(&text.source, cx).hit_testable(true));
        let parsed = cx.observe(&view, |this, _, cx| this.parsed(cx));
        Self {
            view,
            folder,
            links,
            shown: text,
            pending: None,
            top: None,
            settled: true,
            _parsed: parsed,
        }
    }

    /// Shows `text` instead, with the line at the top of the view where it
    /// was.
    pub(super) fn set_text(&mut self, text: Arc<Markdown>, cx: &mut Context<'_, Self>) {
        self.view
            .update(cx, |view, cx| view.set_text(&text.source, cx));
        self.pending = Some(text);
    }

    /// The view changed: once it has parsed the text it was given, scrolls
    /// it to the reader's place before it draws.
    fn parsed(&mut self, cx: &mut Context<'_, Self>) {
        let view = self.view.read(cx);
        let Some(text) = self
            .pending
            .take_if(|text| view.rendered_text().source() == text.source)
        else {
            return;
        };
        let list = view.list_state().clone();
        let at = list.logical_scroll_top();
        let old = std::mem::replace(&mut self.shown, Arc::clone(&text));
        let top = self.top.take().filter(|top| top.scrolled == at);
        // At the start of the file, the reader stays there.
        if self.settled && at.item_ix == 0 && at.offset_in_item <= Pixels::ZERO {
            return;
        }
        let went = |offset| follow_offset(&old.source, &text.source, offset);
        let line = |offset: usize| text.source[..offset].matches('\n').count();
        let start = old
            .blocks
            .get(at.item_ix)
            .map_or(old.source.len(), |&line| {
                let lines = old.source.split('\n').take(line);
                lines.map(|line| line.len() + 1).sum()
            });
        let start = start.min(old.source.len());
        let Some(place) = went(top.map_or(start, |top| top.offset)) else {
            return;
        };
        let block = text.block_at(line(place.at()));
        // The rest of a block it was partway through is where it was.
        let same_block =
            went(start).and_then(Followed::same).map(line) == text.blocks.get(block).copied();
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
        let scrolled = list.logical_scroll_top();
        // Lines may have come or gone inside the block, above the reader's.
        self.top = top.map(|top| Spot {
            offset: place.at(),
            affinity: match place {
                Followed::Same(_) => top.affinity,
                Followed::Near(_) => CaretAffinity::Downstream,
            },
            scrolled,
            ..top
        });
        self.settled = false;
        cx.notify();
    }

    /// The view painted: scrolls it by however far [`Self::top`] is from its
    /// place, or else notes what is there.
    fn painted(&mut self, cx: &mut Context<'_, Self>) {
        let view = self.view.read(cx);
        let list = view.list_state();
        let corner = list.viewport_bounds().origin;
        let at = list.logical_scroll_top();
        let drawn = |offset, affinity| {
            let drawn = view.bounds_for_source_offset(offset, affinity)?;
            Some(drawn.top() - corner.y)
        };
        // The view's text is about to change, and with it what is there.
        if self.pending.is_some() {
            return;
        }
        // There is none once the view has left the window.
        let Some(hit) = view.source_offset_for_point(corner) else {
            return;
        };
        if !std::mem::replace(&mut self.settled, true) {
            let off = self
                .top
                .and_then(|top| Some(drawn(top.offset, top.affinity)? - top.below));
            if let Some(off) = off.filter(|off| *off != Pixels::ZERO) {
                list.scroll_by(off);
                cx.notify();
                return;
            }
        }
        self.top = drawn(hit.offset(), hit.affinity()).map(|below| Spot {
            offset: hit.offset(),
            affinity: hit.affinity(),
            below,
            scrolled: at,
        });
    }

    /// The text selected in it.
    pub(super) fn selected_text(&self, cx: &gpui_kit::App) -> String {
        self.view.read(cx).selected_text()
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

impl Render for MarkdownPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        // Runs once this frame has painted.
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, Self::painted);
        });
        let (folder, links) = (self.folder.clone(), self.links.clone());
        crate::decoded::text_view(&self.view)
            .scrollable(true)
            .on_link_click(move |url, event, window, cx| {
                links.open_from(&folder, url, event, window, cx);
            })
            .selectable(true)
    }
}

#[cfg(test)]
mod tests {
    use super::blocks;

    /// Footnotes add one block to the view's list only where one is
    /// referenced, wherever it is defined. A count that differs from Kit's
    /// sends the reader to the top.
    #[test]
    fn referenced_footnotes_are_one_block() {
        for (source, want) in [
            ("a\n\n[^1]: unused\n", vec![0]),
            ("a[^1]\n\n[^1]: note\n\n[^2]: unused\n", vec![0, 6]),
            ("a[^1]\n\n> [^1]: note\n", vec![0, 2, 4]),
            ("a\n\n[^1]: note[^2]\n\n[^2]: note\n", vec![0]),
        ] {
            assert_eq!(blocks(source), want, "{source:?}");
        }
    }
}
