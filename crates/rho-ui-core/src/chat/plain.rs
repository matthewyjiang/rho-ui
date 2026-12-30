//! Plain text for quotes in chat.

use markdown::mdast::Node;

/// Read Markdown as Kit does. Treat a parser panic (wooorm/markdown-rs#275)
/// like a parse error so callers can show the original text instead.
pub fn parse_markdown(text: &str) -> Option<Node> {
    std::panic::catch_unwind(|| {
        let mut options = markdown::ParseOptions::gfm();
        options.constructs.math_text = true;
        options.constructs.math_flow = true;
        markdown::to_mdast(text, &options)
    })
    .ok()?
    .ok()
}

/// All the words of a message, including code, on one line. If Markdown
/// parsing fails, quote the text as written, still on one line.
pub fn quote_text(text: &str) -> String {
    let mut plain = String::new();
    if let Some(root) = parse_markdown(text) {
        // Node::to_string joins even separate paragraphs without a space.
        // Keep inline runs together, but separate blocks and hard breaks.
        let mut nodes = vec![&root];
        while let Some(node) = nodes.pop() {
            match node {
                Node::Paragraph(_) | Node::Heading(_) | Node::TableCell(_) | Node::Break(_) => {
                    plain.push(' ');
                }
                Node::Code(code) => {
                    plain.push(' ');
                    plain.push_str(&code.value);
                }
                Node::Math(math) => {
                    plain.push(' ');
                    plain.push_str(&math.value);
                }
                Node::Image(image) => plain.push_str(&image.alt),
                Node::ImageReference(image) => plain.push_str(&image.alt),
                Node::Text(text) => plain.push_str(&text.value),
                Node::InlineCode(code) => plain.push_str(&code.value),
                Node::InlineMath(math) => plain.push_str(&math.value),
                _ => {}
            }
            if let Some(children) = node.children() {
                nodes.extend(children.iter().rev());
            }
        }
    } else {
        plain.push_str(text);
    }
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::quote_text;

    /// A quote keeps later blocks and code without running words together
    /// or inserting spaces before punctuation around inline marks.
    #[test]
    fn a_quote_reads_as_one_line() {
        for (text, want) in [
            (
                "## **Status**\n\nSee [this](https://example.org).",
                "Status See this.",
            ),
            ("- Try `a_b`.\n- Then  \n  retry.", "Try a_b. Then retry."),
            ("```sh\ngit  status\n```\nDone.", "git status Done."),
            ("", ""),
        ] {
            assert_eq!(quote_text(text), want, "{text:?}");
        }
    }
}
