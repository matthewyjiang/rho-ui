//! Resource icons for named web links in conversation Markdown.

use crate::{
    link_menu,
    path_links::{LinksEvent, PathLinks},
    web_link,
};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::text::{
    markdown_ast as mdast, InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext,
    MarkdownPlugin,
};
use gpui_kit::component::{h_flex, link::Link, tooltip::Tooltip, Icon, Sizable as _};
use gpui_kit::{
    App, Entity, InteractiveElement as _, MouseButton, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};

// Outline marks from Lucide 0.468.0, licensed in assets/providers/LICENSE.
const PROVIDERS: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/providers.rs"));

enum LinkIcon {
    Resource(Lucide),
    Provider(&'static [u8]),
}

fn icon(url: &str) -> Option<LinkIcon> {
    let url = url::Url::parse(web_link::web_url(url)?).ok()?;
    if let Some(icon) = resource_icon(&url) {
        return Some(LinkIcon::Resource(icon));
    }
    let host = url.domain()?;
    PROVIDERS
        .iter()
        .find_map(|&(domain, svg)| (domain == host).then_some(LinkIcon::Provider(svg)))
}

fn resource_icon(url: &url::Url) -> Option<Lucide> {
    let path = url.path().trim_end_matches('/');
    let parts: Vec<_> = path.split('/').skip(1).collect();
    let numbered = |id: &str| id.parse::<u64>().is_ok();
    match parts.as_slice() {
        [.., "pull" | "pull-requests" | "merge_requests", id] if numbered(id) => {
            Some(Lucide::GitPullRequest)
        }
        [.., "issues", id] if numbered(id) => Some(Lucide::CircleDot),
        [.., "commit" | "commits", hash] if hash.bytes().all(|b| b.is_ascii_hexdigit()) => {
            Some(Lucide::GitCommitHorizontal)
        }
        [.., "releases", "tag", _] => Some(Lucide::Tag),
        ["docs" | "documentation", ..] => Some(Lucide::BookOpen),
        ["package" | "packages" | "crates", _, ..] => Some(Lucide::Package),
        _ if path.to_ascii_lowercase().ends_with(".pdf") => Some(Lucide::FileText),
        _ if path.to_ascii_lowercase().ends_with(".git") => Some(Lucide::GitBranch),
        _ if url.domain()?.starts_with("docs.") => Some(Lucide::BookOpen),
        _ => None,
    }
}

pub(super) struct Plugin {
    pub(super) links: Entity<PathLinks>,
}

struct Resource {
    url: SharedString,
    icon: LinkIcon,
}

impl MarkdownPlugin for Plugin {
    fn name(&self) -> &'static str {
        "web-icon"
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let mdast::Node::Link(link) = node else {
            return None;
        };
        let [mdast::Node::Text(label)] = link.children.as_slice() else {
            return None;
        };
        // Kit lays plugin nodes out atomically. Leave URLs and prose to its wrapping text.
        if label.value.contains(char::is_whitespace)
            || label.value.contains('/')
            || label.value.is_empty()
        {
            return None;
        }
        let resource = Resource {
            icon: icon(&link.url)?,
            url: link.url.clone().into(),
        };
        Some(
            MarkdownNode::new(self.name(), resource)
                .text(label.value.clone())
                .markdown(cx.node_source(node)?.to_owned())
                .accessibility_label(label.value.clone()),
        )
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        _: &mut Window,
        _: &mut App,
    ) -> Option<InlineElement> {
        let resource = node.data::<Resource>()?;
        let icon = match resource.icon {
            LinkIcon::Resource(name) => Icon::new(name),
            LinkIcon::Provider(svg) => Icon::default().data(svg),
        };
        let size = context.font_size();
        let start = node.source_range()?.start;
        let url = resource.url.clone();
        let menu = url.clone();
        let links = self.links.clone();
        let open = link_menu::on_url_click(&links);
        let tip = url.clone();
        let link = gpui_kit::div()
            .id(SharedString::from(format!("web-icon-{start}")))
            .test_support()
            .aria_label(node.as_text().to_owned())
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_mouse_down(MouseButton::Right, move |event, _, cx| {
                cx.stop_propagation();
                links.update(cx, |_, cx| {
                    cx.emit(LinksEvent::UrlMenu {
                        url: menu.to_string(),
                        at: event.position,
                    });
                });
            })
            .child(
                Link::new("link")
                    .text_decoration_none()
                    .text_size(size)
                    .on_click(move |event, window, cx| {
                        cx.stop_propagation();
                        open(&url, event, window, cx);
                    })
                    .child(
                        h_flex()
                            .gap(size * 0.2)
                            .child(icon.with_size(size * 0.9).flex_shrink_0())
                            .child(node.as_text().to_owned()),
                    ),
            );
        Some(InlineElement::new(link))
    }
}
