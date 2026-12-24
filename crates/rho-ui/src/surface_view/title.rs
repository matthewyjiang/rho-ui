//! A section title is one button, including any Markdown link labels.

use std::ops::Range;

use gpui_kit::{
    FontStyle, FontWeight, HighlightStyle, Pixels, Rems, SharedString, StyledText, Window,
};
use markdown::mdast::Node;

use crate::design;

/// Reads only inline Markdown. As a block, the number of "1. Which one?"
/// would be a list marker, and not shown.
fn inline() -> markdown::ParseOptions {
    let mut options = markdown::ParseOptions::gfm();
    options.constructs = markdown::Constructs {
        block_quote: false,
        code_fenced: false,
        code_indented: false,
        definition: false,
        gfm_footnote_definition: false,
        gfm_label_start_footnote: false,
        gfm_table: false,
        heading_atx: false,
        heading_setext: false,
        html_flow: false,
        list_item: false,
        thematic_break: false,
        ..options.constructs
    };
    options
}

#[derive(Default)]
pub(super) struct Title {
    pub text: SharedString,
    styles: Vec<(Range<usize>, HighlightStyle)>,
    code: Vec<Range<usize>>,
}

impl Title {
    pub(super) fn parse(source: &str) -> Self {
        let mut title = Self::default();
        let mut text = String::new();
        if let Ok(Ok(root)) = std::panic::catch_unwind(|| markdown::to_mdast(source, &inline())) {
            for block in root.children().into_iter().flatten() {
                if !text.is_empty() {
                    text.push(' ');
                }
                title.append(&mut text, block, HighlightStyle::default());
            }
        }
        title.text = if text.trim().is_empty() {
            source.to_owned().into()
        } else {
            text.into()
        };
        title
    }

    fn append(&mut self, text: &mut String, node: &Node, mut style: HighlightStyle) {
        match node {
            Node::Strong(_) => style.font_weight = Some(FontWeight::BOLD),
            Node::Emphasis(_) => style.font_style = Some(FontStyle::Italic),
            _ => (),
        }
        if let Some(children) = node.children() {
            for child in children {
                self.append(text, child, style);
            }
            return;
        }
        let start = text.len();
        match node {
            Node::Image(image) => text.push_str(&image.alt),
            Node::Break(_) => text.push(' '),
            _ => text.push_str(&node.to_string()),
        }
        let range = start..text.len();
        if !range.is_empty() {
            if matches!(node, Node::InlineCode(_)) {
                self.code.push(range.clone());
            }
            self.styles.push((range, style));
        }
    }

    /// How wide it draws on one line at `size`.
    pub(super) fn width(&self, size: Rems, mono: &SharedString, window: &Window) -> Pixels {
        let base = window.text_style();
        let mut runs = Vec::new();
        let mut at = 0;
        for (range, style) in &self.styles {
            let mut run = base.clone().highlight(*style).to_run(range.len());
            if self.code.contains(range) {
                run.font.family = mono.clone();
            }
            runs.extend([base.to_run(range.start - at), run]);
            at = range.end;
        }
        runs.push(base.to_run(self.text.len().saturating_sub(at)));
        runs.retain(|run| run.len > 0);
        design::runs_width(&self.text, &runs, size, window)
    }

    pub(super) fn styled(&self, mono: &SharedString) -> StyledText {
        // Kit's Markdown view makes links interactive; no label supports
        // mixed emphasis and code fonts inside one accessible button.
        StyledText::new(self.text.clone())
            .with_highlights(self.styles.iter().cloned())
            .with_font_family_overrides(
                self.code.iter().cloned().map(|range| (range, mono.clone())),
            )
    }
}
