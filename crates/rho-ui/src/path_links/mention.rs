//! What reads as a file path in a message, and the message as Kit is
//! given it once some of those paths are known to be files.
//!
//! [`scan`] finds the mentions in a text's Markdown: a bare path in prose,
//! or an `inline code` span that holds nothing but one, never code blocks,
//! links, images or HTML. [`mark`] writes each confirmed one as a link
//! whose destination is [`SCHEME`], which the plugin draws as a path link
//! ([`super::Plugin`]); the others stay as written, so a text draws as it
//! did until its paths are checked.

use std::{collections::HashMap, num::NonZeroU32, ops::Range, sync::LazyLock};

use markdown::mdast::Node;
use regex::Regex;

/// The destination of a link [`mark`] writes: the path follows it, then
/// `?l=` and `&c=` with its line and column, if any.
pub(crate) const SCHEME: &str = "rho-ui-path:";

/// A word that may be a path, perhaps from a Windows drive, as `C:\`,
/// and with `:line` or `:line:column` after it. Its characters are those
/// a path link can carry in its text unescaped: no spaces, quotes,
/// brackets or parentheses. Its destination holds the path as
/// [`Target::parse`] writes it, with `/` between names.
static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:[A-Za-z]:[\\/])?[\w.\-/\\+@~]+(?::\d+(?::\d+)?)?")
        .expect("the path pattern compiles")
});

/// A file a text names, and where in it to look.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Target {
    /// `/` between names, with no `.` or `..`: absolute, from `/` or from a
    /// Windows drive, its letter upper case, as `C:/`; or relative to the
    /// session's folder or one of its added directories, which
    /// [`super::PathLinks::resolve`] finds.
    pub(crate) path: String,
    pub(crate) line: Option<NonZeroU32>,
    pub(crate) column: Option<NonZeroU32>,
}

/// How a mention was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Written {
    /// In the text's own words.
    Prose,
    /// As `inline code`.
    Code,
}

/// A path a text mentions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mention {
    /// Where in the text's Markdown it is written, with an inline code
    /// span's backticks.
    pub(crate) range: Range<usize>,
    pub(crate) target: Target,
    pub(crate) written: Written,
}

impl Target {
    /// The file `token` names, a path with perhaps `:line` or
    /// `:line:column` after it, if it reads as one: relative, kept within
    /// the folder it is from, or absolute, `/` or `\` between its names. It
    /// names a file if its name has an extension, as `main.rs`, or it has a
    /// folder, as `src/main`; a word such as `and/or` reads as one too, and
    /// is left to the check. A Windows network path, as `\\host\share`,
    /// doesn't read as one.
    pub(crate) fn parse(token: &str) -> Option<Self> {
        let token = token.trim_end_matches('.');
        let (path, line, column) = split_position(token);
        let path = path.trim_end_matches('.');
        if path.contains("://") || path.starts_with(['~', '\\']) {
            return None;
        }
        let (root, rest) = split_root(path);
        let names = names(rest)?;
        let name = *names.last()?;
        let extension = name
            .rsplit_once('.')
            .map(|(_, extension)| extension)
            .filter(|extension| extension.chars().any(char::is_alphabetic));
        if names.len() < 2 && extension.is_none() {
            return None;
        }
        Some(Self {
            path: format!("{root}{}", names.join("/")),
            line,
            column,
        })
    }

    /// The file `text` names, if it is one path and nothing else, as
    /// [`Self::parse`] reads it.
    pub(crate) fn whole(text: &str) -> Option<Self> {
        let whole = TOKEN
            .find(text)
            .is_some_and(|token| token.start() == 0 && token.len() == text.len());
        whole.then(|| Self::parse(text)).flatten()
    }

    /// The path, then `:line` and `:column` if it has them.
    pub(crate) fn display(&self) -> String {
        match (self.line, self.column) {
            (Some(line), Some(column)) => format!("{}:{line}:{column}", self.path),
            (Some(line), None) => format!("{}:{line}", self.path),
            _ => self.path.clone(),
        }
    }

    /// The destination [`mark`] gives its link.
    fn url(&self) -> String {
        match (self.line, self.column) {
            (Some(line), Some(column)) => format!("{SCHEME}{}?l={line}&c={column}", self.path),
            (Some(line), None) => format!("{SCHEME}{}?l={line}", self.path),
            _ => format!("{SCHEME}{}", self.path),
        }
    }

    /// The target a link [`mark`] wrote goes to, from its destination.
    pub(crate) fn from_url(url: &str) -> Option<Self> {
        let rest = url.strip_prefix(SCHEME)?;
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let mut target = Self {
            path: path.to_owned(),
            line: None,
            column: None,
        };
        for pair in query.split('&').filter(|pair| !pair.is_empty()) {
            let (key, value) = pair.split_once('=')?;
            let value = value.parse().ok();
            match key {
                "l" => target.line = value,
                "c" => target.column = value,
                _ => return None,
            }
        }
        (!target.path.is_empty()).then_some(target)
    }
}

/// Where a Markdown link to a file goes, by its destination.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileUrl {
    /// As written, but for its `%` escapes.
    pub(crate) path: String,
    pub(crate) line: Option<NonZeroU32>,
    pub(crate) column: Option<NonZeroU32>,
}

impl FileUrl {
    /// The file link destination `url` names, its line after it as `:12` or
    /// a forge's `#L12`; `None` for one that names none: a web page, a
    /// heading of the text itself, or a file on another host.
    pub(crate) fn parse(url: &str) -> Option<Self> {
        let (path, fragment) = url.split_once('#').unwrap_or((url, ""));
        let elsewhere = path
            .strip_prefix("file://")
            .is_some_and(|rest| !rest.starts_with('/') && !rest.starts_with("localhost/"));
        // A number after these isn't a line's.
        let no_file = |head: &str| ["tel", "sms", "localhost"].contains(&head);
        if elsewhere || path.split_once(':').is_some_and(|(head, _)| no_file(head)) {
            return None;
        }
        let (path, line, column) = split_position(path);
        let path = crate::pictures::file_path(path).ok()?;
        if path.starts_with("//") || path.starts_with(r"\\") {
            return None;
        }
        let (line, column) = split_fragment(fragment).unwrap_or((line, column));
        Some(Self { path, line, column })
    }

    /// Its path from folder `from`, absolute, as [`Target::path`] writes an
    /// absolute one; `None` if it climbs past the top.
    pub(super) fn path_from(&self, from: &str) -> Option<String> {
        if !split_root(&self.path).0.is_empty() {
            return normal(&self.path);
        }
        normal(&format!("{from}/{}", self.path))
    }
}

/// Absolute `path` with no `.` or `..`; `None` if it climbs past the top.
fn normal(path: &str) -> Option<String> {
    let (root, rest) = match path.strip_prefix("//") {
        // A Windows share.
        Some(rest) => ("//".to_owned(), rest),
        None => split_root(path),
    };
    Some(format!("{root}{}", names(rest)?.join("/")))
}

/// The line and column a forge's `#L12`, `#L12C3` or `#L12-L20` starts at.
fn split_fragment(fragment: &str) -> Option<(Option<NonZeroU32>, Option<NonZeroU32>)> {
    let start = fragment.strip_prefix('L')?;
    let start = start.split('-').next().unwrap_or(start);
    let (line, column) = start.split_once('C').unwrap_or((start, ""));
    Some((Some(line.parse().ok()?), column.parse().ok()))
}

/// The names of `path`, `/` or `\` between them, with no `.` or `..`;
/// `None` if it climbs out of where it starts.
fn names(path: &str) -> Option<Vec<&str>> {
    let mut names = Vec::new();
    for name in path.split(['/', '\\']) {
        match name {
            "" | "." => {}
            ".." => {
                names.pop()?;
            }
            name => names.push(name),
        }
    }
    Some(names)
}

/// The root `path` is absolute from, as [`Target::path`] writes it, `/`
/// or a drive's, as `C:/`, or none, and the rest of it.
fn split_root(path: &str) -> (String, &str) {
    let bytes = path.as_bytes();
    match bytes {
        [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic() => (
            format!("{}:/", char::from(drive.to_ascii_uppercase())),
            &path[3..],
        ),
        [b'/', ..] => ("/".to_owned(), &path[1..]),
        _ => (String::new(), path),
    }
}

/// `token` without its `:line` or `:line:column`, and those numbers; a
/// zero, which names no line, is none.
fn split_position(token: &str) -> (&str, Option<NonZeroU32>, Option<NonZeroU32>) {
    let number = |text: &str| -> Option<Option<NonZeroU32>> {
        (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| text.parse().ok())
    };
    let Some((rest, last)) = token.rsplit_once(':') else {
        return (token, None, None);
    };
    let Some(last) = number(last) else {
        return (token, None, None);
    };
    match rest.rsplit_once(':') {
        Some((path, line)) => match number(line) {
            Some(line) => (path, line, last.filter(|_| line.is_some())),
            None => (rest, last, None),
        },
        None => (rest, last, None),
    }
}

/// The paths `source`, a text's Markdown, mentions, in order. Kit's
/// parser reads it as [`crate::figures::parse_options`] has it, so the
/// mentions are where Kit draws text.
pub(crate) fn scan(source: &str) -> Vec<Mention> {
    let Ok(root) = markdown::to_mdast(source, &crate::figures::parse_options()) else {
        return Vec::new();
    };
    let mut mentions = Vec::new();
    visit(&root, source, &mut mentions);
    mentions
}

fn visit(node: &Node, source: &str, mentions: &mut Vec<Mention>) {
    let Some(at) = node.position().map(|at| at.start.offset..at.end.offset) else {
        return;
    };
    match node {
        Node::Text(_) => {
            // Its words as written, escapes and all: a Windows path's `\.`,
            // as in `C:\Users\me\.rho`, is an escape to Markdown.
            let Some(text) = source.get(at.clone()) else {
                return;
            };
            for token in TOKEN.find_iter(text) {
                // As in `https:x/y.rs` or `a:b/c.rs`.
                let after_colon = text[..token.start()].ends_with(':');
                if after_colon {
                    continue;
                }
                if let Some(target) = Target::parse(token.as_str()) {
                    let written = token.as_str().trim_end_matches('.');
                    let start = at.start + token.start();
                    mentions.push(Mention {
                        range: start..start + written.len(),
                        target,
                        written: Written::Prose,
                    });
                }
            }
        }
        Node::InlineCode(code) => {
            if let Some(target) = Target::whole(code.value.trim()) {
                mentions.push(Mention {
                    range: at,
                    target,
                    written: Written::Code,
                });
            }
        }
        // What isn't a text's own words, or is a link already.
        Node::Code(_)
        | Node::Math(_)
        | Node::InlineMath(_)
        | Node::Html(_)
        | Node::Link(_)
        | Node::LinkReference(_)
        | Node::Image(_)
        | Node::ImageReference(_)
        | Node::Definition(_)
        | Node::Yaml(_)
        | Node::Toml(_) => {}
        node => {
            for child in node.children().into_iter().flatten() {
                visit(child, source, mentions);
            }
        }
    }
}

/// What each of `paths` shows as: its file's name, or where two different
/// paths share a name, as many of its folders as tell them apart, as
/// `ui/mod.rs` and `core/mod.rs`.
pub(crate) fn labels<'a>(paths: impl IntoIterator<Item = &'a str>) -> HashMap<&'a str, String> {
    let mut paths: Vec<&str> = paths.into_iter().collect();
    paths.sort_unstable();
    paths.dedup();
    let names = |path: &'a str| -> Vec<&'a str> { path.split('/').collect() };
    paths
        .iter()
        .map(|&path| {
            let mine = names(path);
            let others: Vec<Vec<&str>> = paths
                .iter()
                .filter(|&&other| other != path)
                .map(|&other| names(other))
                .collect();
            let shared = |count: usize| {
                others.iter().any(|other| {
                    other.len() >= count && other.ends_with(&mine[mine.len() - count..])
                })
            };
            let count = (1..=mine.len())
                .find(|&count| !shared(count))
                .unwrap_or(mine.len());
            (path, mine[mine.len() - count..].join("/"))
        })
        .collect()
}

/// `source` with each of `mentions` that `labels` has, the confirmed
/// files, written as a path link titled with its label; `None` when none
/// is. `labels` are those of every confirmed mention of the message
/// ([`labels`]), which may be in parts other than this one.
pub(crate) fn mark(
    source: &str,
    mentions: &[Mention],
    labels: &HashMap<&str, String>,
) -> Option<String> {
    let mut marked = String::with_capacity(source.len());
    let mut at = 0;
    for mention in mentions {
        let range = mention.range.clone();
        let Some(label) = labels.get(mention.target.path.as_str()) else {
            continue;
        };
        if !can_mark(source, range.clone()) {
            continue;
        }
        marked.push_str(&source[at..range.start]);
        // A label may hold a folder of the session's roots, whose name the
        // token never checked.
        let label = label.replace('\\', "\\\\").replace('"', "\\\"");
        let link = format!(
            "[{}]({} \"{label}\")",
            &source[range.clone()],
            mention.target.url()
        );
        marked.push_str(&link);
        at = range.end;
    }
    if at == 0 {
        return None;
    }
    marked.push_str(&source[at..]);
    Some(marked)
}

/// Whether `range` of `source` can be put in brackets and stay its own
/// link: not after `!`, which would make it an image, `]`, which could
/// join it to a link before it, or `\`, which would escape the bracket,
/// nor ending in `\`, which would escape the closing one.
fn can_mark(source: &str, range: Range<usize>) -> bool {
    let before = source[..range.start].chars().next_back();
    let text = &source[range];
    !matches!(before, Some('!' | ']' | '\\')) && !text.contains(['[', ']']) && !text.ends_with('\\')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(path: &str, line: u32, column: u32) -> Target {
        Target {
            path: path.to_owned(),
            line: NonZeroU32::new(line),
            column: NonZeroU32::new(column),
        }
    }

    /// A token reads as a file with its line and column, absolute or
    /// relative, `/` between its names; a Windows one, from a drive and
    /// with `\`, as `/` from the drive's letter upper case. What can't be
    /// one, or climbs out of its folder or drive, doesn't.
    #[test]
    fn a_token_names_a_file() {
        let cases = [
            ("src/fold.rs", Some(target("src/fold.rs", 0, 0))),
            ("src/fold.rs:42", Some(target("src/fold.rs", 42, 0))),
            ("src/fold.rs:42:7", Some(target("src/fold.rs", 42, 7))),
            ("src/fold.rs:0", Some(target("src/fold.rs", 0, 0))),
            ("Cargo.toml.", Some(target("Cargo.toml", 0, 0))),
            ("./a/../b/c.md", Some(target("b/c.md", 0, 0))),
            (
                "/work/repo/./src/../a.rs",
                Some(target("/work/repo/a.rs", 0, 0)),
            ),
            ("src/main", Some(target("src/main", 0, 0))),
            (".gitignore", Some(target(".gitignore", 0, 0))),
            ("/etc/hosts", Some(target("/etc/hosts", 0, 0))),
            ("/hosts", None),
            ("/../a.rs", None),
            ("../outside.rs", None),
            ("~/notes.md", None),
            ("1.2.3", None),
            ("Makefile", None),
            ("e.g.", Some(target("e.g", 0, 0))),
            (
                r"C:\w\api\docs\guide.md",
                Some(target("C:/w/api/docs/guide.md", 0, 0)),
            ),
            ("c:/w/api/a.rs:4", Some(target("C:/w/api/a.rs", 4, 0))),
            (
                r"C:\Users\RUNNER~1\.rho\a.rs",
                Some(target("C:/Users/RUNNER~1/.rho/a.rs", 0, 0)),
            ),
            (r"src\.\fold.rs:42:7", Some(target("src/fold.rs", 42, 7))),
            (r"C:\..\a.rs", None),
            (r"\\host\share\a.rs", None),
        ];
        for (token, want) in cases {
            assert_eq!(Target::parse(token), want, "{token}");
        }
    }

    /// A target survives the trip through its link's destination.
    #[test]
    fn a_link_destination_names_its_target() {
        for target in [
            target("src/fold.rs", 0, 0),
            target("src/fold.rs", 42, 0),
            target("a/b-c+d@e~f.rs", 42, 7),
            target("C:/w/a.rs", 4, 0),
        ] {
            assert_eq!(Target::from_url(&target.url()), Some(target));
        }
        assert_eq!(Target::from_url("https://example.com/a.rs"), None);
    }

    /// Bare paths in prose and inline code spans that are one path count,
    /// with their ranges in the Markdown; code blocks, links, images and
    /// code spans of more than a path don't.
    #[test]
    fn mentions_are_prose_and_code_spans() {
        let source = "See src/a.rs:4, `b/c.toml` and `cargo test b.rs`, C:\\w\\.rho\\x.rs:2.\n\n\
            [link](d.rs) ![img](e.png) https://x.io/f.rs a:g/h.rs\n\n\
            ```\ni.rs\n```\n\n- *j/k.md* \\_l.rs\n";
        let mentions = scan(source);
        let found: Vec<(&str, &str, Written)> = mentions
            .iter()
            .map(|mention| {
                (
                    &source[mention.range.clone()],
                    mention.target.path.as_str(),
                    mention.written,
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                ("src/a.rs:4", "src/a.rs", Written::Prose),
                ("`b/c.toml`", "b/c.toml", Written::Code),
                (r"C:\w\.rho\x.rs:2", "C:/w/.rho/x.rs", Written::Prose),
                ("j/k.md", "j/k.md", Written::Prose),
            ]
        );
    }

    /// Same-named files take as many folders as tell them apart; a file
    /// whose name is its own keeps just the name.
    #[test]
    fn labels_tell_same_named_files_apart() {
        let labels = labels([
            "crates/rho-ui/src/ui/mod.rs",
            "crates/core/src/core/mod.rs",
            "a/src/lib.rs",
            "b/src/lib.rs",
            "mod.rs",
            "fold.rs",
            "fold.rs",
        ]);
        let want = [
            ("crates/rho-ui/src/ui/mod.rs", "ui/mod.rs"),
            ("crates/core/src/core/mod.rs", "core/mod.rs"),
            ("a/src/lib.rs", "a/src/lib.rs"),
            ("b/src/lib.rs", "b/src/lib.rs"),
            ("mod.rs", "mod.rs"),
            ("fold.rs", "fold.rs"),
        ];
        for (path, label) in want {
            assert_eq!(labels[path], label, "{path}");
        }
    }

    /// Confirmed mentions, those labelled, become path links titled with
    /// their labels; the rest, and one after `!`, stay as written.
    #[test]
    fn marking_links_confirmed_mentions() {
        let source = "Open src/a.rs:4 and `b.rs`, not c.rs or !d.rs.";
        let mentions = scan(source);
        let labels = labels(["src/a.rs", "b.rs", "d.rs"]);
        let marked = mark(source, &mentions, &labels);
        assert_eq!(
            marked.as_deref(),
            Some(
                "Open [src/a.rs:4](rho-ui-path:src/a.rs?l=4 \"a.rs\") and \
                 [`b.rs`](rho-ui-path:b.rs \"b.rs\"), not c.rs or !d.rs."
            )
        );
        assert_eq!(mark(source, &mentions, &HashMap::new()), None);
    }

    /// A marked path parses back as one link, with one text in it, as the
    /// plugin takes it, to its target, and titled with its label as it
    /// was: a Windows path whose `\.` is an escape to Markdown, and a
    /// label, which may hold a root's folder name, with quotes and
    /// backslashes.
    #[test]
    fn a_marked_path_parses_back_as_its_link() {
        let cases = [
            ("See src/a.rs.", "src/a.rs", r#"my "app"\src/a.rs"#),
            (r"See C:\w\.rho\a.rs:3 here.", "C:/w/.rho/a.rs", "a.rs"),
        ];
        for (source, path, label) in cases {
            let labels = HashMap::from([(path, label.to_owned())]);
            let mentions = scan(source);
            let marked = mark(source, &mentions, &labels).expect("a path marked");
            let root = markdown::to_mdast(&marked, &crate::figures::parse_options()).unwrap();
            let Some(Node::Paragraph(paragraph)) = root.children().and_then(|nodes| nodes.first())
            else {
                panic!("a paragraph: {marked}");
            };
            let link = paragraph.children.iter().find_map(|node| match node {
                Node::Link(link) => Some(link),
                _ => None,
            });
            let link = link.unwrap_or_else(|| panic!("a link: {marked}"));
            assert!(
                matches!(link.children.as_slice(), [Node::Text(_)]),
                "{marked}: {:?}",
                link.children
            );
            assert_eq!(
                Target::from_url(&link.url),
                Some(mentions[0].target.clone())
            );
            assert_eq!(link.title.as_deref(), Some(label), "{marked}");
        }
    }
}
