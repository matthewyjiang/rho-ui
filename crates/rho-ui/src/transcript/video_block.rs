//! A `video` block in a reply: which file it names.

use gpui_kit::component::text::{markdown_ast as mdast, MarkdownParseContext};

/// The path a `video` block names, the block as written, and the line it
/// starts on; `None` for any other node.
pub(super) fn parse<'a>(
    node: &mdast::Node,
    cx: &'a MarkdownParseContext<'_>,
) -> Option<(&'a str, &'a str, usize)> {
    let mdast::Node::Code(code) = node else {
        return None;
    };
    let start = &code.position.as_ref()?.start;
    if code.lang.as_deref() != Some("video") || start.column != 1 {
        return None;
    }
    let raw = cx.node_source(node)?;
    Some((rho_ui_core::video_path(raw)?, raw, start.line))
}
