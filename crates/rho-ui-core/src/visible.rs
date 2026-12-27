//! Text a person must see all of before they allow it.

use std::path::{Path, PathBuf};

/// `text` with each character that shows nothing, or changes how others are
/// shown, written as its code, such as `\u{202e}`, as rho's terminal UI does.
/// Line breaks and tabs stay, and so do the joiners (U+200C and U+200D)
/// between letters that aren't ASCII: Persian words and emoji are written
/// with them.
pub(crate) fn visible(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut before = None;
    while let Some(c) = chars.next() {
        let next = chars.peek().copied();
        let joins = matches!(c, '\u{200c}' | '\u{200d}')
            && [before, next]
                .iter()
                .all(|side| side.is_some_and(|side| !side.is_ascii() && !hides(side)));
        match c {
            '\n' | '\t' => shown.push(c),
            '\r' if next == Some('\n') => shown.push(c),
            c if hides(c) && !joins => shown.extend(c.escape_unicode()),
            c => shown.push(c),
        }
        before = Some(c);
    }
    shown
}

/// [`visible`] on one line, so what it holds can't look like a line of the
/// app's or of rho's.
pub(crate) fn visible_line(text: &str) -> String {
    visible(text)
        .replace('\r', r"\r")
        .replace('\n', r"\n")
        .replace('\t', r"\t")
}

/// `path` as [`visible_line`] shows it; one that isn't UTF-8 as it is.
pub(crate) fn visible_path(path: &Path) -> PathBuf {
    path.to_str()
        .map_or_else(|| path.to_owned(), |path| visible_line(path).into())
}

/// Whether `c` shows nothing itself, or changes how others are shown: the
/// list rho's terminal UI has (`control_chars.rs`), with the blank Braille
/// pattern.
fn hides(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{70f}'
                | '\u{890}'..='\u{891}'
                | '\u{8e2}'
                | '\u{115f}'..='\u{1160}'
                | '\u{17b4}'..='\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{2800}'
                | '\u{3164}'
                // Not U+FE0F, which emoji have.
                | '\u{fe00}'..='\u{fe0e}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{110bd}'
                | '\u{110cd}'
                | '\u{13430}'..='\u{1343f}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}
