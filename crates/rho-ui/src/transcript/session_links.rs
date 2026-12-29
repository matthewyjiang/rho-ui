//! Links to sessions, as Rho's agents mention one in a message:
//! `[its title](rho:session/ID)`. Each shows what leads the session's row in
//! the sidebar and its title now, and opens it as its row does. One the
//! sidebar doesn't list shows the label the agent wrote.

use gpui_kit::component::text::{
    markdown_ast as mdast, InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext,
    MarkdownPlugin,
};
use gpui_kit::{App, Entity, Rems, SharedString, TruncateFrom, Window};

use super::web_icons::IconLink;
use crate::path_links::PathLinks;

/// Starts such a link's destination: the session's ID follows it.
const SCHEME: &str = "rho:session/";

/// How wide a title gets: with its icon, it fits a list in a bot's message on
/// a phone 390 px wide.
const WIDEST: Rems = Rems(15.);

/// The ID of the session `url` links to. An agent may write it as its tools
/// name another machine's session, after the machine's name and a `:`.
pub(crate) fn linked_id(url: &str) -> Option<&str> {
    let id = url.strip_prefix(SCHEME)?;
    let id = id.rsplit_once(':').map_or(id, |(_, id)| id);
    (!id.is_empty()).then_some(id)
}

/// What [`linked_id`] finds, with its machine's name, if `url` has that.
pub(crate) fn named_id(url: &str) -> Option<&str> {
    url.strip_prefix(SCHEME).filter(|id| id.contains(':'))
}

/// The IDs of the sessions `source`, a message's Markdown, may link to.
pub(super) fn linked_ids(source: &str) -> Vec<String> {
    source
        .match_indices(SCHEME)
        .filter_map(|(at, _)| {
            let url = source[at..]
                .split(|c: char| c.is_whitespace() || matches!(c, ')' | '>'))
                .next()?;
            linked_id(url).map(str::to_owned)
        })
        .collect()
}

pub(super) struct Plugin {
    pub(super) links: Entity<PathLinks>,
}

impl MarkdownPlugin for Plugin {
    fn name(&self) -> &'static str {
        "session-link"
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let mdast::Node::Link(link) = node else {
            return None;
        };
        linked_id(&link.url)?;
        let label = node.to_string();
        Some(
            MarkdownNode::new(self.name(), SharedString::from(link.url.clone()))
                .text(label.clone())
                .markdown(cx.node_source(node)?.to_owned())
                .accessibility_label(label),
        )
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let url = node.data::<SharedString>()?;
        let id = format!("session-link-{}", node.source_range()?.start);
        let row = self.links.read(cx).session(linked_id(url)?, cx);
        let title = row.filter(|(_, row)| row.title.is_some()).map_or_else(
            || node.as_text().to_owned().into(),
            |(_, row)| SharedString::from(row.display_title()),
        );
        let icon = row.and_then(|(sidebar, row)| {
            let side = Rems(context.font_size() / context.rem_size());
            sidebar.inline_mark(format!("{id}-mark"), row, side, cx)
        });
        let link = IconLink {
            id,
            icon,
            text: cut(&title, context, window),
            name: title.clone(),
            url: url.clone(),
            tip: title,
        };
        Some(link.draw(&self.links, context, cx))
    }
}

/// `title` as much as a line on a phone holds beside its icon, since a link
/// can't wrap.
fn cut(title: &SharedString, context: &InlineRenderContext, window: &Window) -> SharedString {
    // The interface can be scaled past what a phone's width holds.
    let room = WIDEST.to_pixels(context.rem_size());
    let room = room.min(window.viewport_size().width * 0.55);
    let font = context.text_style().font();
    let mut line = window.text_system().line_wrapper(font, context.font_size());
    line.truncate_line(title.clone(), room, "…", &[], TruncateFrom::End)
        .0
}
