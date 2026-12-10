//! A Rust file read just far enough for the check: its text with
//! comments and literals masked, where its comments are, and its items'
//! attributes.

use std::ops::Range;

/// A file's text and its [`mask`]ed twin, which has the same bytes at the
/// same offsets except that comments and literals are spaces.
pub(super) struct Source {
    pub(super) raw: String,
    pub(super) masked: String,
    /// The byte offset each line starts at.
    starts: Vec<usize>,
    /// Every comment, `//` or `/* */`.
    comments: Vec<Range<usize>>,
}

impl Source {
    pub(super) fn new(raw: String) -> Self {
        let (masked, comments) = mask(&raw);
        let starts = std::iter::once(0)
            .chain(raw.match_indices('\n').map(|(at, _)| at + 1))
            .filter(|at| *at == 0 || *at < raw.len())
            .collect();
        Self {
            raw,
            masked,
            starts,
            comments,
        }
    }

    pub(super) fn lines(&self) -> usize {
        self.starts.len()
    }

    /// The byte range of line `line` (0-based), without its newline.
    pub(super) fn span(&self, line: usize) -> Range<usize> {
        let end = self
            .starts
            .get(line + 1)
            .map_or(self.raw.len(), |next| next - 1);
        self.starts[line]..end
    }

    /// The 0-based line of byte offset `at`.
    pub(super) fn line_of(&self, at: usize) -> usize {
        self.starts.partition_point(|start| *start <= at) - 1
    }

    /// The comments on line `line`, as text, and whether the line holds
    /// nothing but them.
    pub(super) fn comments_on(&self, line: usize) -> (Vec<&str>, bool) {
        let span = self.span(line);
        let on: Vec<&Range<usize>> = self
            .comments
            .iter()
            .filter(|comment| comment.start < span.end && span.start < comment.end)
            .collect();
        let alone = span.clone().all(|at| {
            self.raw.as_bytes()[at].is_ascii_whitespace() || on.iter().any(|c| c.contains(&at))
        });
        let texts = on
            .iter()
            .map(|c| &self.raw[c.start.max(span.start)..c.end.min(span.end)])
            .collect();
        (texts, alone && !on.is_empty())
    }

    /// `raw[range]` with comments left out.
    fn uncommented(&self, range: Range<usize>) -> String {
        range
            .filter(|at| !self.comments.iter().any(|c| c.contains(at)))
            .map(|at| self.raw.as_bytes()[at])
            .map(char::from)
            .collect()
    }
}

/// `source` with every comment, string, raw string and char literal turned
/// to spaces, newlines kept, so offsets and lines are unchanged; and where
/// its comments are.
pub(super) fn mask(source: &str) -> (String, Vec<Range<usize>>) {
    let bytes = source.as_bytes();
    let mut out = bytes.to_vec();
    let mut comments = Vec::new();
    let after_ident = |at: usize| at > 0 && is_ident(bytes[at - 1]);
    let mut at = 0;
    while at < bytes.len() {
        let end = match &bytes[at..] {
            [b'/', b'/', ..] => {
                let end = source[at..].find('\n').map_or(bytes.len(), |n| at + n);
                comments.push(at..end);
                end
            }
            [b'/', b'*', ..] => {
                let end = block_comment_end(bytes, at);
                comments.push(at..end);
                end
            }
            [b'r', b'"' | b'#', ..] | [b'b', b'r', b'"' | b'#', ..] if !after_ident(at) => {
                raw_string_end(source, at).unwrap_or(at + 1)
            }
            [b'"', ..] => {
                let mut i = at + 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                (i + 1).min(bytes.len())
            }
            [b'\'', b'\\', ..] => source
                .get(at + 3..)
                .and_then(|rest| rest.find('\''))
                .map_or(bytes.len(), |n| at + 3 + n + 1),
            [b'\'', ..] => {
                let width = source[at + 1..].chars().next().map_or(0, char::len_utf8);
                if width > 0 && bytes.get(at + 1 + width) == Some(&b'\'') {
                    at + 2 + width
                } else {
                    at + 1
                }
            }
            _ => at + 1,
        };
        if end > at + 1 {
            for byte in &mut out[at..end] {
                if *byte != b'\n' {
                    *byte = b' ';
                }
            }
        }
        at = end;
    }
    let masked = String::from_utf8(out).expect("masking writes only ASCII over whole characters");
    (masked, comments)
}

fn block_comment_end(bytes: &[u8], at: usize) -> usize {
    let (mut depth, mut i) = (0_usize, at);
    loop {
        match bytes.get(i..i + 2) {
            Some(b"/*") => (depth, i) = (depth + 1, i + 2),
            Some(b"*/") => {
                (depth, i) = (depth - 1, i + 2);
                if depth == 0 {
                    return i;
                }
            }
            Some(_) => i += 1,
            None => return bytes.len(),
        }
    }
}

/// The end of the raw string starting at `at` (`r"`, `r#"`, `br"`..), if
/// one does.
fn raw_string_end(source: &str, at: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let open = at + if bytes[at] == b'b' { 2 } else { 1 };
    let hashes = bytes[open..].iter().take_while(|b| **b == b'#').count();
    if bytes.get(open + hashes) != Some(&b'"') {
        return None;
    }
    let body = open + hashes + 1;
    let close = format!("\"{}", "#".repeat(hashes));
    Some(
        source[body..]
            .find(&close)
            .map_or(bytes.len(), |n| body + n + close.len()),
    )
}

pub(super) fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The offset of the bracket that closes the one at `open` in masked text.
pub(super) fn matching(masked: &str, open: usize) -> Option<usize> {
    let (opener, closer) = match masked.as_bytes().get(open)? {
        b'(' => (b'(', b')'),
        b'{' => (b'{', b'}'),
        b'[' => (b'[', b']'),
        _ => return None,
    };
    let mut depth = 0_usize;
    for (at, byte) in masked.bytes().enumerate().skip(open) {
        if byte == opener {
            depth += 1;
        } else if byte == closer {
            depth -= 1;
            if depth == 0 {
                return Some(at);
            }
        }
    }
    None
}

/// `list` split at its top-level commas.
pub(super) fn split_top(list: &str) -> Vec<&str> {
    let (mut parts, mut depth, mut from) = (Vec::new(), 0_i64, 0);
    for (at, c) in list.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&list[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&list[from..]);
    parts
}

/// An item that has outer attributes, as far as the check cares.
pub(super) struct Item {
    /// Its attributes, comments and whitespace left out:
    /// `#[cfg(all(test,unix))]`.
    pub(super) attrs: Vec<String>,
    /// The name of a `mod`.
    pub(super) module: Option<String>,
    /// Its body, `{` to `}`; none for `mod x;`.
    pub(super) body: Option<Range<usize>>,
    /// At the top level of the file, not inside another item.
    pub(super) top: bool,
}

impl Item {
    /// Its `#[path = ".."]`.
    pub(super) fn path(&self) -> Option<&str> {
        self.attrs.iter().find_map(|attr| {
            attr.strip_prefix("#[path=\"")?
                .split_once('"')
                .map(|(path, _)| path)
        })
    }
}

/// Every item in `source` that has outer attributes, and every `mod`.
pub(super) fn items(source: &Source) -> Vec<Item> {
    let code = source.masked.as_bytes();
    let mut items = Vec::new();
    let mut attrs = Vec::new();
    let mut depth = 0_i64;
    let mut at = 0;
    while at < code.len() {
        let byte = code[at];
        if byte.is_ascii_whitespace() {
            at += 1;
            continue;
        }
        if code[at..].starts_with(b"#[") || code[at..].starts_with(b"#![") {
            let open = at + if code[at + 1] == b'!' { 2 } else { 1 };
            let close = matching(&source.masked, open).unwrap_or(code.len() - 1);
            if open == at + 1 {
                let attr: String = source.uncommented(at..close + 1);
                attrs.push(attr.split_whitespace().collect());
            }
            at = close + 1;
            continue;
        }
        if is_ident(byte) && !(at > 0 && is_ident(code[at - 1])) {
            let rest = strip_visibility(&source.masked[at..]);
            let word = |text: &str| -> String {
                text.bytes()
                    .take_while(|b| is_ident(*b))
                    .map(char::from)
                    .collect()
            };
            let keyword = word(rest);
            if ITEM_KEYWORDS.contains(&keyword.as_str()) {
                let module = (keyword == "mod").then(|| word(rest["mod".len()..].trim_start()));
                let end = header_end(&source.masked, at);
                let body = (code.get(end) == Some(&b'{'))
                    .then(|| end..matching(&source.masked, end).unwrap_or(code.len() - 1));
                if module.is_some() || !attrs.is_empty() {
                    items.push(Item {
                        attrs: std::mem::take(&mut attrs),
                        module,
                        body,
                        top: depth == 0,
                    });
                }
                attrs.clear();
                // On to the `{` of its body, to read the items in it, or
                // past its `;`.
                at = if code.get(end) == Some(&b'{') {
                    end
                } else {
                    end + 1
                };
                continue;
            }
        }
        attrs.clear();
        match byte {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }
        at += 1;
        while at < code.len() && is_ident(code[at]) && is_ident(code[at - 1]) {
            at += 1;
        }
    }
    items
}

/// The words an item starts with, after its visibility.
const ITEM_KEYWORDS: [&str; 13] = [
    "mod", "fn", "impl", "struct", "enum", "trait", "const", "static", "type", "use", "unsafe",
    "async", "extern",
];

/// The offset of the `{` or `;` that ends the header starting at `from` in
/// masked text, outside its `(..)`, `[..]` and `<..>`; the text's end if
/// none does.
pub(super) fn header_end(masked: &str, from: usize) -> usize {
    let code = masked.as_bytes();
    let mut angle = 0_usize;
    let mut at = from;
    while at < code.len() {
        match code[at] {
            b'(' | b'[' => {
                at = matching(masked, at).unwrap_or(code.len());
            }
            b'<' => angle += 1,
            b'>' if code[at - 1] != b'-' => angle = angle.saturating_sub(1),
            b'{' | b';' if angle == 0 => return at,
            _ => {}
        }
        at += 1;
    }
    code.len()
}

fn strip_visibility(code: &str) -> &str {
    let Some(rest) = code.strip_prefix("pub") else {
        return code;
    };
    let rest = rest.trim_start();
    match rest.strip_prefix('(').and_then(|rest| rest.split_once(')')) {
        Some((_, rest)) => rest.trim_start(),
        None => rest,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What survives masking, whitespace collapsed.
    fn kept(source: &str) -> String {
        mask(source)
            .0
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn masking_blanks_comments_and_literals_only() {
        let cases = [
            ("a /* x /* nested */ y */ b", "a b"),
            ("fn f<'a>(x: &'a str) {}", "fn f<'a>(x: &'a str) {}"),
            (r"let c = '\''; d", "let c = ; d"),
            (r#"let s = "a \" } b"; e"#, "let s = ; e"),
            (r##"x(r#"a "} b"#, br"c", b"}")"##, "x( , , b )"),
            ("let c = '}'; // }\nf", "let c = ; f"),
        ];
        for (source, want) in cases {
            assert_eq!(kept(source), want, "{source}");
            assert_eq!(mask(source).0.len(), source.len(), "{source}");
        }
    }

    /// An attribute is read whole, however it wraps, and belongs to the
    /// item after it.
    #[test]
    fn attributes_attach_to_the_next_item() {
        let source = Source::new(
            "#[cfg(test)]\n#[expect(\n    clippy::x,\n    reason = \"y\"\n)]\nmod tests {\n}\n\
             #[cfg(all(\n    test,\n    unix\n))]\nmod b { }\n#[cfg(test)] mod t { fn f() {} }\nmod c;\n"
                .to_owned(),
        );
        let found: Vec<(Vec<String>, Option<String>, bool)> = items(&source)
            .into_iter()
            .map(|item| (item.attrs, item.module, item.body.is_some()))
            .collect();
        let module = |name: &str| Some(name.to_owned());
        assert_eq!(
            found,
            [
                (
                    vec![
                        "#[cfg(test)]".to_owned(),
                        "#[expect(clippy::x,reason=\"y\")]".to_owned()
                    ],
                    module("tests"),
                    true
                ),
                (vec!["#[cfg(all(test,unix))]".to_owned()], module("b"), true),
                (vec!["#[cfg(test)]".to_owned()], module("t"), true),
                (vec![], module("c"), false),
            ]
        );
    }
}
