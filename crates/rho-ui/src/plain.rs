//! The lead of a Markdown text as plain text, for a line that stands in
//! for it at a glance: a child's card, or a message's row on the rail.

use gpui_kit::SharedString;
use markdown::mdast::Node;

/// Which top-level block of a text leads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lead {
    /// The first paragraph of prose, past headings, lists and code.
    Paragraph,
    /// The first block that reads as words: a paragraph, a heading, a
    /// quote, or a list's first item, past code.
    Words,
}

/// The block of Markdown `text` that `which` names, as plain text on one
/// line, read as Kit reads it; none when no block is one. Text that panics
/// the parser has none (see [`crate::figures::diagram_sources`]).
pub(crate) fn lead(text: &str, which: Lead) -> Option<SharedString> {
    let parsed =
        std::panic::catch_unwind(|| markdown::to_mdast(text, &crate::figures::parse_options()));
    let Ok(Ok(root)) = parsed else {
        return None;
    };
    let block = root
        .children()?
        .iter()
        .find_map(|node| match (which, node) {
            (_, Node::Paragraph(_)) | (Lead::Words, Node::Heading(_) | Node::Blockquote(_)) => {
                Some(node)
            }
            (Lead::Words, Node::List(list)) => list.children.first(),
            _ => None,
        })?;
    let plain = block
        .to_string()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!plain.is_empty()).then(|| plain.into())
}

#[cfg(test)]
mod tests {
    use super::{lead, Lead};

    /// A lead reads as words, whatever comes first: inline marks, links
    /// and code read as noise at a glance. A child's card wants prose; a
    /// message's row, the first words, a heading or a list's included.
    #[test]
    fn a_lead_is_the_first_words_of_a_text() {
        use Lead::{Paragraph as P, Words as W};
        let cases = [
            (
                "Found it.\nIn two files.\n\nMore.",
                P,
                Some("Found it. In two files."),
            ),
            (
                "## Summary\n\n**14** callers in `src/`.",
                P,
                Some("14 callers in src/."),
            ),
            (
                "```rust\nfn a() {}\n```\nIt compiles.",
                P,
                Some("It compiles."),
            ),
            (
                "#12 is ready, see `__init__.py`.",
                P,
                Some("#12 is ready, see __init__.py."),
            ),
            ("## Only a heading\n", P, None),
            ("## Status: _green_\n\nmore", W, Some("Status: green")),
            (
                "- `check_clips.py` passes\n- more",
                W,
                Some("check_clips.py passes"),
            ),
            ("> See [PR 1](https://example.com/1)", W, Some("See PR 1")),
            ("```\ncode\n```\n**Done:** merged", W, Some("Done: merged")),
            ("", W, None),
        ];
        for (text, which, want) in cases {
            assert_eq!(lead(text, which).as_deref(), want, "{text:?} {which:?}");
        }
    }
}
