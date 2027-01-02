//! What a text's links and pictures name: a web page, a pull request's, a
//! file. The transcript opens and draws them by it, and [`crate::shared`]
//! lists them by it.

use std::num::NonZeroU32;

use markdown::mdast::Node;

use crate::PullRequestId;

/// `url` if it is a web page, `http:` or `https:` in any case.
pub fn web_url(url: &str) -> Option<&str> {
    let (scheme, _) = url.split_once("://")?;
    let web = scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http");
    web.then_some(url)
}

/// Whether web addresses `a` and `b` name the same page, as a pull
/// request's link and its address in a message may: in any case, and with
/// or without a `/`, query or fragment after it.
pub fn same_page(a: &str, b: &str) -> bool {
    let page = |url: &str| {
        let url = url.split(['?', '#']).next().unwrap_or(url);
        url.trim_end_matches('/').to_ascii_lowercase()
    };
    page(a) == page(b)
}

/// The pull request whose own page is at `page`, as [`PrPart::split`] gives
/// it: `/pull/N` on GitHub, `/pulls/N` on Gitea and `/-/merge_requests/N` on
/// GitLab, whose groups nest. Whether a forge serves its host is not said.
pub fn pull_request_at(page: &str) -> Option<PullRequestId> {
    let (_, rest) = web_url(page)?.split_once("://")?;
    let (host, path) = rest.split_once('/')?;
    let (path, number) = path.rsplit_once('/')?;
    let (repo, is_nested) = match path.strip_suffix("/-/merge_requests") {
        Some(repo) => (repo, true),
        None => (
            path.strip_suffix("/pull").or(path.strip_suffix("/pulls"))?,
            false,
        ),
    };
    let (owner, name) = repo.rsplit_once('/')?;
    let number = number.parse().ok().filter(|number| *number > 0)?;
    let is_named = !name.is_empty() && !owner.split('/').any(str::is_empty);
    (is_named && (is_nested || !owner.contains('/')))
        .then(|| PullRequestId::new(host.to_ascii_lowercase(), owner, name, number))
}

/// A part of a pull request that has an address of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrPart {
    /// Its checks.
    Checks,
    /// The files it changes.
    Changes,
    /// Its artifacts, or one of them.
    Artifacts,
    /// A comment, a review or one of a thread, by its address's fragment.
    Post(String),
}

impl PrPart {
    /// The address of the pull request's own page in `url`, and the part of
    /// it that `url` leads to. A page the panel has no place for, as that of
    /// one commit's files or of a line in them, stays an address of its own.
    pub fn split(url: &str) -> (&str, Option<Self>) {
        let (address, fragment) = url.split_once('#').unwrap_or((url, ""));
        let page = address.split('?').next().unwrap_or(address);
        let page = page.trim_end_matches('/');
        let changes = || {
            let page = (page.strip_suffix("/files")).or_else(|| page.strip_suffix("/changes"));
            page.filter(|_| fragment.is_empty())
        };
        let artifacts = || {
            page.strip_suffix("/artifacts").or_else(|| {
                let (page, number) = page.rsplit_once('/')?;
                number.parse::<u64>().ok()?;
                page.strip_suffix("/artifacts")
            })
        };
        if let Some(page) = page.strip_suffix("/checks") {
            (page, Some(Self::Checks))
        } else if let Some(page) = artifacts() {
            (page, Some(Self::Artifacts))
        } else if let Some(page) = changes() {
            (page, Some(Self::Changes))
        } else if fragment.is_empty() {
            (page, None)
        } else {
            (page, Some(Self::Post(fragment.to_owned())))
        }
    }
}

/// Where a Markdown link to a file goes, by its destination.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileUrl {
    /// As written, but for its `%` escapes.
    pub path: String,
    /// Counted from 1.
    pub line: Option<NonZeroU32>,
    /// Likewise, in its line.
    pub column: Option<NonZeroU32>,
}

impl FileUrl {
    /// The file link destination `url` names, its line after it as `:12` or
    /// a forge's `#L12`; `None` for one that names none: a web page, a
    /// heading of the text itself, or a file on another host.
    pub fn parse(url: &str) -> Option<Self> {
        let (path, fragment) = url.split_once('#').unwrap_or((url, ""));
        // A number after these isn't a line's.
        let no_file = |head: &str| ["tel", "sms", "localhost"].contains(&head);
        if path.split_once(':').is_some_and(|(head, _)| no_file(head)) {
            return None;
        }
        let (path, line, column) = split_position(path);
        let path = file_path(path).ok()?;
        let (line, column) = split_fragment(fragment).unwrap_or((line, column));
        Some(Self { path, line, column })
    }
}

/// The line and column a forge's `#L12`, `#L12C3` or `#L12-L20` starts at.
fn split_fragment(fragment: &str) -> Option<(Option<NonZeroU32>, Option<NonZeroU32>)> {
    let start = fragment.strip_prefix('L')?;
    let start = start.split('-').next().unwrap_or(start);
    let (line, column) = start.split_once('C').unwrap_or((start, ""));
    Some((Some(line.parse().ok()?), column.parse().ok()))
}

/// `token` without its `:line` or `:line:column`, and those numbers; a
/// zero, which names no line, is none.
pub fn split_position(token: &str) -> (&str, Option<NonZeroU32>, Option<NonZeroU32>) {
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

/// The path of the file a link or a picture's `src` names: itself, or a `file://`
/// URL's path, with `%` escapes decoded. It is on the session's machine: one
/// that names another computer, as `//host/share` does with either slash, is
/// refused whatever this platform, as the session's may be Windows.
///
/// # Errors
///
/// Says why when `src` is a link of another kind or names another computer.
pub fn file_path(src: &str) -> Result<String, String> {
    let elsewhere =
        || "Rho UI shows images from the session's machine, not another computer.".to_owned();
    let path = match src.strip_prefix("file://") {
        // `file://localhost/x` is `/x` on this host, as `file:///x` is,
        // and `file:///C:/x` is Windows' `C:/x`.
        Some(path) => {
            let path = path
                .strip_prefix("localhost")
                .filter(|path| path.starts_with(['/', '\\']))
                .unwrap_or(path);
            match path.as_bytes() {
                [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => &path[1..],
                [] | [b'/' | b'\\', ..] => path,
                [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic() => path,
                // Its host.
                _ => return Err(elsewhere()),
            }
        }
        None => match scheme(src) {
            Some(scheme) => {
                return Err(format!(
                    "Rho UI shows images from files, not {scheme}: links."
                ))
            }
            None => src,
        },
    };
    let path = percent_decoded(path).ok_or_else(|| "Its path isn't text.".to_owned())?;
    if path.is_empty() {
        return Err("It names no file.".to_owned());
    }
    // Windows reads `\??\UNC\host` as it does `\\?\UNC\host`.
    if matches!(
        path.as_bytes(),
        [b'/' | b'\\', b'/' | b'\\', ..] | [b'/' | b'\\', b'?', b'?', b'/' | b'\\', ..]
    ) {
        return Err(elsewhere());
    }
    Ok(path)
}

/// The scheme `src` starts with, as in `https:`, if it is a URL.
pub fn scheme(src: &str) -> Option<&str> {
    let (scheme, _) = src.split_once(':')?;
    let mut chars = scheme.chars();
    let starts = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
    let rest = chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    // One letter is a Windows drive, as in `C:\plot.png`.
    (starts && rest && scheme.len() > 1).then_some(scheme)
}

/// `path` with each `%XX` escape decoded; `None` if that isn't UTF-8.
pub fn percent_decoded(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let escaped = (byte == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .filter(|hex| hex.iter().all(u8::is_ascii_hexdigit))
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        let (byte, read) = escaped.map_or((byte, 1), |escaped| (escaped, 3));
        decoded.push(byte);
        at += read;
    }
    String::from_utf8(decoded).ok()
}

/// One picture a text shows.
#[derive(Clone, Debug, PartialEq)]
pub struct TextPicture {
    /// Its address as written.
    pub src: String,
    /// What it shows, or nothing.
    pub alt: String,
    /// The widest it shows, in pixels, as an `<img>`'s `width` says: an
    /// image GitHub's site uploads has its width over the screen's scale,
    /// so a screenshot from a 2x screen shows at the size it was on it.
    pub width: Option<f32>,
}

impl TextPicture {
    /// What names it: its alt text, or its address without one.
    pub fn name(&self) -> &str {
        if self.alt.is_empty() {
            &self.src
        } else {
            &self.alt
        }
    }
}

impl From<&markdown::mdast::Image> for TextPicture {
    fn from(image: &markdown::mdast::Image) -> Self {
        Self {
            src: image.url.clone(),
            alt: image.alt.clone(),
            width: None,
        }
    }
}

/// The pictures `node` is, if it is a block of nothing else: a paragraph of
/// only images or `<img>` tags, or a block of `<img>` tags.
pub fn pictures_of(node: &Node) -> Option<Vec<TextPicture>> {
    let pictures = match node {
        Node::Paragraph(paragraph) => {
            let mut pictures = Vec::new();
            for child in &paragraph.children {
                match child {
                    Node::Image(image) => pictures.push(image.into()),
                    // Each tag in a paragraph is a node of its own.
                    Node::Html(html) => pictures.extend(img_tags(&html.value)?),
                    Node::Text(text) if text.value.trim().is_empty() => {}
                    Node::Break(_) => {}
                    _ => return None,
                }
            }
            pictures
        }
        Node::Html(html) => img_tags(&html.value)?,
        _ => return None,
    };
    (!pictures.is_empty()).then_some(pictures)
}

/// The pictures `html` holds when it is nothing but `<img>` tags, as
/// GitHub writes an upload (`<img width="1262" alt="image" src="…" />`),
/// each with a `src`.
fn img_tags(html: &str) -> Option<Vec<TextPicture>> {
    let mut rest = html.trim_start();
    let mut wanted = Vec::new();
    while !rest.is_empty() {
        let tag = rest.strip_prefix('<')?;
        let name = tag
            .get(..3)
            .filter(|name| name.eq_ignore_ascii_case("img"))?;
        let (attributes, after) = attributes(&tag[name.len()..])?;
        let attribute = |key: &str| {
            attributes
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(key))
                .map(|(_, value)| value.as_str())
        };
        let src = attribute("src").filter(|src| !src.is_empty())?;
        wanted.push(TextPicture {
            src: src.to_owned(),
            alt: attribute("alt").unwrap_or_default().to_owned(),
            width: attribute("width")
                .map(|width| width.strip_suffix("px").unwrap_or(width))
                .and_then(|width| width.parse::<f32>().ok())
                .filter(|width| width.is_finite() && *width > 0.),
        });
        rest = after.trim_start();
    }
    (!wanted.is_empty()).then_some(wanted)
}

/// The attributes of the tag `tag` starts inside of, after its name, with
/// what follows its `>`: `None` if it isn't a whole tag. A value's
/// character references are decoded.
fn attributes(tag: &str) -> Option<(Vec<(&str, String)>, &str)> {
    // The name ends here: `<imgx` is another tag.
    if !tag.starts_with(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>') {
        return None;
    }
    let mut attributes = Vec::new();
    let mut rest = tag;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        if let Some(after) = rest.strip_prefix('>') {
            return Some((attributes, after));
        }
        let end = rest.find(|c: char| c.is_ascii_whitespace() || matches!(c, '=' | '>' | '/'))?;
        let (name, after) = rest.split_at(end);
        if name.is_empty() {
            return None;
        }
        rest = after.trim_start();
        let value = if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let quote = after.chars().next()?;
            let (value, after) = if quote == '"' || quote == '\'' {
                let close = after[1..].find(quote)? + 1;
                (&after[1..close], &after[close + 1..])
            } else {
                let end = after
                    .find(|c: char| c.is_ascii_whitespace() || c == '>')
                    .unwrap_or(after.len());
                after.split_at(end)
            };
            rest = after;
            decoded(value)
        } else {
            String::new()
        };
        attributes.push((name, value));
    }
}

/// `value` with the character references a URL or alt text is likely to
/// hold decoded: `&amp;` between a query's parameters, and quotes. Other
/// numeric references stay as written.
fn decoded(value: &str) -> String {
    const REFERENCES: [(&str, &str); 6] = [
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&apos;", "'"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        // Last, so `&amp;lt;` is `&lt;`.
        ("&amp;", "&"),
    ];
    REFERENCES
        .into_iter()
        .fold(value.to_owned(), |value, (reference, character)| {
            value.replace(reference, character)
        })
}

/// The host and port of web page `url`, to name it by.
pub fn host_of(url: &str) -> String {
    let Ok(parsed) = url::Url::parse(url) else {
        return url.to_owned();
    };
    let host = parsed.host_str().unwrap_or_default();
    match parsed.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only `http:` and `https:` links are web pages; every other scheme,
    /// and a link with none, opens nothing.
    #[test]
    fn only_web_pages_open() {
        let cases = [
            ("https://gpui-kit.com/docs", true),
            ("http://localhost:5173/", true),
            ("HTTPS://example.com", true),
            ("file:///etc/passwd", false),
            ("ssh://box/home", false),
            ("vscode://file/src/main.rs", false),
            ("mailto:me@example.com", false),
            ("javascript:alert(1)", false),
            ("src/main.rs", false),
            ("httpx://example.com", false),
        ];
        for (url, web) in cases {
            assert_eq!(web_url(url).is_some(), web, "{url}");
        }
    }

    /// Each forge's own address of a pull request names it; other pages, and
    /// what only looks like one, don't.
    #[test]
    fn a_pull_requests_own_page_names_it() {
        let cases = [
            ("https://github.com/o/rho/pull/12", Some("o/rho#12")),
            ("HTTPS://GitHub.com/o/rho/pull/12", Some("o/rho#12")),
            ("https://git.example/o/rho/pulls/3", Some("o/rho#3")),
            (
                "https://gitlab.com/a/b/c/-/merge_requests/7",
                Some("a/b/c#7"),
            ),
            ("https://github.com/o/rho/pull/12/commits", None),
            ("https://github.com/o/rho/pull/12/artifacts/1", None),
            ("https://github.com/o/rho/issues/12", None),
            ("https://github.com/o/rho/pull/0", None),
            ("https://github.com/o/rho/pull/new", None),
            ("https://github.com/x/o/rho/pull/12", None),
            ("https://github.com/rho/pull/12", None),
            ("https://github.com//rho/pull/12", None),
            ("file:///o/rho/pull/12", None),
        ];
        for (page, id) in cases {
            let found = pull_request_at(page);
            assert_eq!(found.map(|id| id.to_string()).as_deref(), id, "{page}");
        }
    }

    /// The page of a pull request's artifacts, or of one, is a part of it;
    /// what only looks like one stays an address of its own.
    #[test]
    fn an_artifacts_page_is_a_part_of_its_pull_request() {
        let pr = "https://github.com/o/rho/pull/12";
        for part in [
            "/artifacts",
            "/artifacts/",
            "/artifacts/3",
            "/artifacts/3?w=1",
        ] {
            let url = format!("{pr}{part}");
            assert_eq!(PrPart::split(&url), (pr, Some(PrPart::Artifacts)));
        }
        for part in ["/artifacts/new", "/artifacts/3/raw", "/commits/3"] {
            let url = format!("{pr}{part}");
            assert_eq!(PrPart::split(&url), (url.as_str(), None));
        }
    }

    /// A picture names a file by its path or a `file://` URL, with `%`
    /// escapes, on the session's machine; an address on another computer or
    /// a link of another kind is refused with why.
    #[test]
    fn a_picture_names_a_file() {
        let elsewhere =
            Err("Rho UI shows images from the session's machine, not another computer.");
        let cases = [
            ("plot.png", Ok("plot.png")),
            ("out/my%20plot.png", Ok("out/my plot.png")),
            ("file:///tmp/a%25b.png", Ok("/tmp/a%b.png")),
            ("file://localhost/tmp/a.png", Ok("/tmp/a.png")),
            ("C:\\plots\\a.png", Ok("C:\\plots\\a.png")),
            ("file:///C:/plots/a.png", Ok("C:/plots/a.png")),
            ("100%.png", Ok("100%.png")),
            ("100%+5.png", Ok("100%+5.png")),
            (
                "https://example.com/a.png",
                Err("Rho UI shows images from files, not https: links."),
            ),
            ("file://", Err("It names no file.")),
            ("file://C:/plots/a.png", Ok("C:/plots/a.png")),
            (r"\plots\a.png", Ok(r"\plots\a.png")),
            ("//server/share/a.png", elsewhere),
            (r"\\server\share\a.png", elsewhere),
            (r"/\server\share\a.png", elsewhere),
            ("%5C%5Cserver/share/a.png", elsewhere),
            (r"\\?\UNC\server\share\a.png", elsewhere),
            (r"\??\UNC\server\share\a.png", elsewhere),
            ("file://server/share/a.png", elsewhere),
            ("file:////server/share/a.png", elsewhere),
            ("file:///%5Cserver/share/a.png", elsewhere),
            ("file://localhost//server/share/a.png", elsewhere),
            ("file://localhosts/share/a.png", elsewhere),
        ];
        for (src, want) in cases {
            let want = want.map(str::to_owned).map_err(str::to_owned);
            assert_eq!(file_path(src), want, "{src}");
        }
    }

    /// HTML of nothing but `<img>` tags, as GitHub's site writes an
    /// upload, names its pictures, their alt text and width; HTML of
    /// anything else names none.
    #[test]
    fn img_tags_name_pictures() {
        let picture = |src: &str, alt: &str, width: Option<f32>| TextPicture {
            src: src.to_owned(),
            alt: alt.to_owned(),
            width,
        };
        let cases = [
            (
                r#"<img width="1262" height="636" alt="image" src="https://github.com/user-attachments/assets/a1" />"#,
                Some(vec![picture(
                    "https://github.com/user-attachments/assets/a1",
                    "image",
                    Some(1262.),
                )]),
            ),
            (
                "<IMG SRC='a.png?x=1&amp;y=2' width=50% alt=\"&quot;A&quot;\">\n<img src=b.png width=40px>",
                Some(vec![
                    picture("a.png?x=1&y=2", "\"A\"", None),
                    picture("b.png", "", Some(40.)),
                ]),
            ),
            ("<img alt=\"no source\">", None),
            ("<imgx src=\"a.png\">", None),
            ("<img src=\"a.png\"> and text", None),
            ("<p>text</p>", None),
            ("<img src=\"a.png", None),
        ];
        for (html, want) in cases {
            assert_eq!(img_tags(html), want, "{html}");
        }
    }
}
