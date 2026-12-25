//! The page's files: the web build (`index.html` at `/`, its JS and wasm,
//! and fonts), and at `/assets/` the app's icons, from this binary's own,
//! which a page of an earlier version fetches as it draws each.
//!
//! The browser keeps them, but asks about each on every load and reload
//! (`Cache-Control: no-cache`) by its tag, a hash of its bytes: one that
//! hasn't changed isn't sent again, and one that has always is. Only its
//! Back button shows the page as it kept it, without asking.

use std::{
    borrow::Cow,
    hash::{DefaultHasher, Hash as _, Hasher as _},
    path::{Path, PathBuf},
};

use axum::{
    http::{header, HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{get, MethodRouter},
};
use gpui_kit::AssetSource as _;

use crate::Assets;

/// What the page loads to start, where `cargo xtask web` puts it.
pub(crate) const PAGE: [&str; 3] = ["/", "/rho-ui.js", "/rho-ui_bg.wasm"];

/// Where the web build comes from.
#[derive(Clone, Debug)]
pub(crate) enum Web {
    /// A folder as `cargo xtask web` makes it.
    Dir(PathBuf),
    /// The one `cargo xtask dist` built into this binary, each file
    /// gzipped.
    #[cfg(feature = "web")]
    BuiltIn,
}

/// The web build `cargo xtask dist` gzipped into `target/web-gz`.
#[cfg(feature = "web")]
#[derive(rust_embed::RustEmbed)]
#[folder = "$CARGO_MANIFEST_DIR/../../target/web-gz"]
struct BuiltIn;

impl Web {
    /// The web build this binary has: built in, or in a build without one,
    /// `target/web` of the checkout it was built from, as
    /// `cargo xtask web` makes it.
    ///
    /// # Errors
    ///
    /// Says how to make one if there is none.
    pub(crate) fn built_in() -> Result<Self, String> {
        #[cfg(feature = "web")]
        return Ok(Self::BuiltIn);
        #[cfg(not(feature = "web"))]
        {
            let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/web"));
            Self::dir(dir).map_err(|_| {
                "this Rho UI was built without its web page: run `cargo xtask web` in its \
                 checkout, or make a build that includes it with `cargo xtask dist`"
                    .to_owned()
            })
        }
    }

    /// The web build in `dir`.
    ///
    /// # Errors
    ///
    /// If `dir` has no `index.html`.
    pub(crate) fn dir(dir: PathBuf) -> Result<Self, String> {
        if dir.join("index.html").is_file() {
            Ok(Self::Dir(dir))
        } else {
            Err(format!(
                "no web build in {}: make one with `cargo xtask web`",
                dir.display()
            ))
        }
    }

    /// The file at `relative`, and whether it is gzipped; `None` if there
    /// is none.
    async fn file(&self, relative: &str) -> Option<(Cow<'static, [u8]>, Encoding)> {
        match self {
            Self::Dir(dir) => tokio::fs::read(dir.join(relative))
                .await
                .ok()
                .map(|bytes| (Cow::Owned(bytes), Encoding::Plain)),
            #[cfg(feature = "web")]
            Self::BuiltIn => match relative.split_once(".gz.") {
                // The page unpacks these itself, so they go as plain files.
                Some((name, range)) => {
                    let piece = piece(&BuiltIn::get(name)?.data, range)?.to_vec();
                    Some((Cow::Owned(piece), Encoding::Plain))
                }
                None => BuiltIn::get(relative).map(|file| (file.data, Encoding::Gzip)),
            },
        }
    }
}

/// The bytes `range` names of a packed file, `FROM-TO` as `cargo xtask dist`
/// lists them in the page; the last may name more than there are.
#[cfg(any(feature = "web", test))]
fn piece<'a>(packed: &'a [u8], range: &str) -> Option<&'a [u8]> {
    let (from, to) = range.split_once('-')?;
    let to: usize = to.parse().ok()?;
    packed.get(from.parse().ok()?..to.min(packed.len()))
}

/// How a file's bytes are stored, and so sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Encoding {
    Plain,
    /// Every browser takes gzip, so it goes as it is.
    #[cfg_attr(
        not(feature = "web"),
        expect(dead_code, reason = "only a built-in web build is")
    )]
    Gzip,
}

/// What every answer tells the browser: show the page in no other site's
/// frame, and take each file for the type it is sent as.
const GUARDS: [(&str, &str); 3] = [
    ("content-security-policy", "frame-ancestors 'none'"),
    ("x-frame-options", "DENY"),
    ("x-content-type-options", "nosniff"),
];

/// Serves `web`'s files, `index.html` for `/`, and the icons at
/// `/assets/`. A path with a `..`, or any segment that names no plain file
/// name, gets 404, so nothing outside the web build is served.
pub(crate) fn serve(web: Web) -> MethodRouter {
    get(move |uri: Uri, headers: HeaderMap| {
        let web = web.clone();
        async move { (GUARDS, file(&web, uri.path(), &headers).await) }
    })
}

async fn file(web: &Web, path: &str, headers: &HeaderMap) -> Response {
    let relative = match path.trim_start_matches('/') {
        "" => "index.html",
        relative => relative,
    };
    let plain = relative
        .split('/')
        .all(|segment| !segment.is_empty() && segment != "." && segment != "..");
    if !plain {
        return StatusCode::NOT_FOUND.into_response();
    }
    let found = match relative.strip_prefix("assets/") {
        Some(asset) => Assets
            .load(asset)
            .ok()
            .flatten()
            .map(|bytes| (bytes, Encoding::Plain)),
        None => web.file(relative).await,
    };
    let Some((bytes, encoding)) = found else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let tag = tag(&bytes);
    let known = has(headers, &tag);
    let caching = [
        (header::CACHE_CONTROL, "no-cache".to_owned()),
        (header::ETAG, tag),
    ];
    if known {
        return (StatusCode::NOT_MODIFIED, caching).into_response();
    }
    let kind = (header::CONTENT_TYPE, content_type(Path::new(relative)));
    match encoding {
        Encoding::Plain => (caching, [kind], bytes).into_response(),
        Encoding::Gzip => {
            let gzip = (header::CONTENT_ENCODING, "gzip");
            (caching, [kind, gzip], bytes).into_response()
        }
    }
}

/// The `ETag` of a file with these `bytes`. Hashed anew for each request:
/// the largest, the wasm, takes 3 ms gzipped, 10 ms from a folder.
fn tag(bytes: &[u8]) -> String {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    format!("\"{:016x}\"", hasher.finish())
}

/// Whether the browser that sent `headers` has the file tagged `tag`. A
/// proxy that packs a file anew marks its tag weak, `W/`, which changes
/// nothing here.
fn has(headers: &HeaderMap, tag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|known| known.trim().trim_start_matches("W/") == tag)
}

/// The type a browser needs to use the file: wasm must be
/// `application/wasm` to compile as it streams in.
fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("svg") => "image/svg+xml",
        Some("ttf") => "font/ttf",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::piece;

    /// The page may be of another build, with other ranges.
    #[test]
    fn a_piece_is_cut_where_the_page_says_or_is_none() {
        let cases: [(&str, Option<&[u8]>); 6] = [
            ("0-4", Some(b"0123")),
            ("4-8", Some(b"4567")),
            ("8-12", Some(b"89")),
            ("12-16", None),
            ("8-4", None),
            ("4", None),
        ];
        for (range, cut) in cases {
            assert_eq!(piece(b"0123456789", range), cut, "{range}");
        }
    }
}
