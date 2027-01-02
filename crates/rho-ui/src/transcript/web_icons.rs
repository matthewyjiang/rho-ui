//! Resource icons for named web links in conversation Markdown.

use crate::{link_menu, path_links::PathLinks, site_icon};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::text::{
    markdown_ast as mdast, InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext,
    MarkdownPlugin,
};
use gpui_kit::component::{h_flex, tooltip::Tooltip, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{
    AnyElement, App, Entity, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::text_links;

#[derive(Clone, Copy)]
enum LinkIcon {
    Resource(Lucide),
    Provider(&'static [u8]),
}

fn icon(url: &str) -> Option<LinkIcon> {
    let url = url::Url::parse(text_links::web_url(url)?).ok()?;
    if let Some(icon) = resource_icon(&url) {
        return Some(LinkIcon::Resource(icon));
    }
    site_icon::outline(url.domain()?).map(LinkIcon::Provider)
}

impl From<LinkIcon> for Icon {
    fn from(icon: LinkIcon) -> Self {
        match icon {
            LinkIcon::Resource(name) => Self::new(name),
            LinkIcon::Provider(svg) => Self::default().data(svg),
        }
    }
}

/// The icon of what web page `url` is, or of its site, if it has one.
pub(crate) fn link_icon(url: &str) -> Option<Icon> {
    icon(url).map(Icon::from)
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
        // Kit can't wrap inside an icon link. Allow short names like “Merged PR #451”
        // and “matthewyjiang/rho-ui#451”, but leave URLs and prose to wrapping text.
        let name = label.value.as_str();
        if name.trim().is_empty()
            || name.contains(['\n', '\r', '\t'])
            || name.contains("//")
            || name.chars().count() > 24
            || name.split_whitespace().count() > 3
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
        cx: &mut App,
    ) -> Option<InlineElement> {
        let resource = node.data::<Resource>()?;
        let icon = Icon::from(resource.icon)
            .with_size(context.font_size() * 0.9)
            .flex_shrink_0()
            .into_any_element();
        let url = resource.url.clone();
        let text = SharedString::from(node.as_text().to_owned());
        let link = IconLink {
            id: format!("web-icon-{}", node.source_range()?.start),
            icon: Some(icon),
            name: text.clone(),
            text,
            tip: url.clone(),
            url,
        };
        Some(link.draw(&self.links, context, cx))
    }
}

/// A link in a line of text, with an icon before it.
pub(super) struct IconLink {
    pub(super) id: String,
    pub(super) icon: Option<AnyElement>,
    /// What it shows.
    pub(super) text: SharedString,
    /// What a screen reader calls it.
    pub(super) name: SharedString,
    pub(super) url: SharedString,
    /// What hovering shows.
    pub(super) tip: SharedString,
}

impl IconLink {
    pub(super) fn draw(
        self,
        links: &Entity<PathLinks>,
        context: &InlineRenderContext,
        cx: &App,
    ) -> InlineElement {
        let size = context.font_size();
        let open = link_menu::on_url_click(links);
        let aux = link_menu::on_url_click(links);
        let (url, aux_url, tip) = (self.url.clone(), self.url, self.tip);
        let color = cx.theme().link;
        let link = gpui_kit::base::Link::new(SharedString::from(self.id))
            .accessibility_label(self.name.clone())
            .tooltip(crate::tooltip::unless_menu(move || {
                Tooltip::new(tip.clone())
            }))
            .text_size(size)
            .text_color(color)
            .cursor_pointer()
            .hover(move |this| this.text_decoration_1().text_decoration_color(color))
            .on_aux_click(move |event, window, cx| {
                cx.stop_propagation();
                aux(&aux_url, event, window, cx);
            })
            .on_activate(move |event, window, cx| {
                cx.stop_propagation();
                if event.click_count() <= 1 {
                    open(&url, event, window, cx);
                }
            })
            .child(
                h_flex()
                    .id("content")
                    .test_support()
                    .aria_label(self.name)
                    .gap(size * 0.2)
                    .children(self.icon)
                    .child(self.text),
            );
        InlineElement::new(link)
    }
}
