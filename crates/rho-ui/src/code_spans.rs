//! Inline code in a line of text: names and commands between backticks,
//! which show in the code font, without the backticks.

use std::ops::Range;
use std::sync::LazyLock;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, HighlightStyle, SharedString, StyledText};

/// `text` without the backticks around its code, and where that code is.
/// Rho marks names and commands with single backticks. Keep unmatched
/// ticks literal, including when another line of `text` has one.
pub(crate) fn parse(text: &str) -> (SharedString, Vec<Range<usize>>) {
    static CODE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"``+|`[^`\r\n]+`+").expect("valid inline code pattern")
    });
    let mut plain = String::with_capacity(text.len());
    let mut code = Vec::new();
    let mut end = 0;
    for span in CODE.find_iter(text) {
        // Consume repeated ticks as a whole so none opens or closes a span.
        if span.as_str().ends_with("``") {
            continue;
        }
        plain.push_str(&text[end..span.start()]);
        let start = plain.len();
        plain.push_str(span.as_str().trim_matches('`'));
        code.push(start..plain.len());
        end = span.end();
    }
    plain.push_str(&text[end..]);
    (plain.into(), code)
}

/// `text` with each range of `code` in the code font ([`parse`]).
pub(crate) fn styled(text: SharedString, code: Vec<Range<usize>>, cx: &App) -> StyledText {
    let font = &cx.theme().mono_font_family;
    // Kit has no mixed-font label. An empty highlight splits the text into
    // runs, so the font applies to the code alone.
    StyledText::new(text)
        .with_highlights(
            code.iter()
                .cloned()
                .map(|span| (span, HighlightStyle::default())),
        )
        .with_font_family_overrides(code.into_iter().map(|span| (span, font.clone())))
}

/// `text` with its code in the code font, without the backticks.
pub(crate) fn line(text: &str, cx: &App) -> StyledText {
    let (plain, code) = parse(text);
    styled(plain, code, cx)
}

#[test]
fn only_paired_backticks_on_one_line_mark_code() {
    let (plain, code) = parse("clé `署名`; ``name``; empty ``; run `rho mcp` or `\n`url");
    assert_eq!(
        plain.as_ref(),
        "clé 署名; ``name``; empty ``; run rho mcp or `\n`url"
    );
    let marked: Vec<_> = code.into_iter().map(|span| &plain[span]).collect();
    assert_eq!(marked, ["署名", "rho mcp"]);
}
