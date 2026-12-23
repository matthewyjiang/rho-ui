//! A `video` block in a reply: which file it names, and how a page shows
//! it. A page has no player, so it names the file and offers to download
//! it.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    h_flex,
    text::{markdown_ast as mdast, MarkdownNode, MarkdownParseContext, MarkdownPlugin},
    ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window,
};

use crate::{
    design::space,
    link_menu::{self, Act},
    path_links::PathLinks,
    web_gaps::Gap,
};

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
    Some((video_path(raw)?, raw, start.line))
}

/// Draws the video blocks of a page's message, whose files `links` finds.
pub(super) struct InPage {
    pub(super) links: Entity<PathLinks>,
}

impl MarkdownPlugin for InPage {
    fn name(&self) -> &'static str {
        "video"
    }

    fn is_block(&self) -> bool {
        true
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let (path, raw, _) = parse(node, cx)?;
        Some(
            MarkdownNode::new(self.name(), SharedString::from(path.to_owned()))
                .text(path.to_owned())
                .markdown(raw.to_owned())
                .accessibility_label(path.to_owned()),
        )
    }

    fn render(&self, node: &MarkdownNode, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(path) = node.data::<SharedString>() else {
            return div().into_any_element();
        };
        let name = path.rsplit('/').next().unwrap_or_default().to_owned();
        let start = node.source_range().map_or(0, |range| range.start);
        let theme = cx.theme();
        let (links, whole) = (self.links.clone(), self.links.read(cx).absolute(path));
        h_flex()
            .id(SharedString::from(format!("video-{start}")))
            .test_support()
            .w_full()
            .my_2()
            .gap(space::SIBLING)
            .p_3()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .text_sm()
            .child(
                Icon::new(Lucide::Film)
                    .small()
                    .text_color(theme.muted_foreground),
            )
            .child(
                div().flex_1().min_w_0().child(name.clone()).child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(Gap::Video.why()),
                ),
            )
            .child(
                Button::new("video-download")
                    .outline()
                    .small()
                    .icon(Icon::new(Lucide::Download))
                    .label("Download")
                    .accessibility_label(format!("Download {name}"))
                    .on_click(move |_, window, cx| {
                        link_menu::act(Act::Download(whole.clone()), &links, window, cx);
                    }),
            )
            .into_any_element()
    }
}

/// A literal, portable relative spelling. Don't unescape it or let a Windows
/// device name, stream or drive acquire meaning on the session's machine.
fn video_path(raw: &str) -> Option<&str> {
    let mut lines = raw.lines();
    let (Some("```video"), Some(path), Some("```"), None) =
        (lines.next(), lines.next(), lines.next(), lines.next())
    else {
        return None;
    };
    if !std::path::Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
    {
        return None;
    }
    for part in path.split('/') {
        if part.is_empty()
            || part.trim() != part
            || part.ends_with('.')
            || !part
                .chars()
                .all(|c| c.is_alphanumeric() || " ._-()".contains(c))
        {
            return None;
        }
        let stem = part.split('.').next()?.trim_end().to_ascii_uppercase();
        if matches!(stem.as_str(), "NUL" | "CON" | "PRN" | "AUX")
            || stem
                .strip_prefix("COM")
                .or_else(|| stem.strip_prefix("LPT"))
                .is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s))
        {
            return None;
        }
    }
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::video_path;

    #[test]
    fn only_literal_relative_mp4_names() {
        let block = |path: &str| format!("```video\n{path}\n```");
        let path = "demos/試作 1.MP4";
        assert_eq!(video_path(&block(path)), Some(path));
        for bad in [
            "/tmp/a.mp4",
            "~/a.mp4",
            "a/./b.mp4",
            "../a.mp4",
            "a//b.mp4",
            "c:a.mp4",
            "a\\b.mp4",
            "x.mp4:s.mp4",
            "a./b.mp4",
            "NUL.mp4",
            "Com¹.txt/a.mp4",
            "file:///a.mp4",
            "https://site/a.mp4",
            "a?x.mp4",
            "a#x.mp4",
            "a%2fb.mp4",
            "a\u{202e}.mp4",
            "a\nb.mp4",
            "a.mov",
        ] {
            assert_eq!(video_path(&block(bad)), None, "{bad}");
        }
    }
}
