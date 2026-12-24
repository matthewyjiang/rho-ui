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
    Some((video_path(raw)?, raw, start.line))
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
