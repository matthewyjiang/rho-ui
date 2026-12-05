//! Links in text that anyone may have written, a model's reply, a tool's
//! output or a pull request's description: only a web page opens, in the
//! system's browser. Kit opens any link a `TextView` has no handler for
//! with the system's opener, which would hand a `file:` link, or one of a
//! scheme some app registered, to that app.

use gpui_kit::{App, ClickEvent, MouseButton, SharedString, Window};

/// `url` if it is a web page, `http:` or `https:` in any case.
pub(crate) fn web_url(url: &str) -> Option<&str> {
    let (scheme, _) = url.split_once("://")?;
    let web = scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http");
    web.then_some(url)
}

/// Whether `event` opens a link: a primary or middle click, a key, or a
/// tap; not a right click or a long press.
pub(crate) fn opens(event: &ClickEvent) -> bool {
    match event {
        ClickEvent::Mouse(click) => {
            matches!(click.up.button, MouseButton::Left | MouseButton::Middle)
        }
        ClickEvent::Keyboard(_) => true,
        ClickEvent::Touch(click) => !click.long_press,
    }
}

/// A `TextView`'s link handler: opens `url` in the system's browser if it
/// is a web page and `event` opens links.
pub(crate) fn open(url: &SharedString, event: &ClickEvent, _: &mut Window, cx: &mut App) {
    if let Some(url) = web_url(url).filter(|_| opens(event)) {
        crate::desktop::hand(crate::desktop::Handed::Page(url.to_owned()), cx);
    }
}

/// Whether web addresses `a` and `b` name the same page, as a pull
/// request's link and its address in a message may: in any case, and with
/// or without a `/`, query or fragment after it.
pub(crate) fn same_page(a: &str, b: &str) -> bool {
    let page = |url: &str| {
        let url = url.split(['?', '#']).next().unwrap_or(url);
        url.trim_end_matches('/').to_ascii_lowercase()
    };
    page(a) == page(b)
}

#[cfg(test)]
mod tests {
    use super::web_url;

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
}
