//! How an MCP sign-in's browser comes back to a page of `rho-ui serve`,
//! which can't listen as the desktop app does. The sign-in names an address
//! on the computer the browser runs on. Where that is the server's own, the
//! page it serves there (`serve/oauth_return.rs`) hands its address to the
//! page that asked, inside the browser; anywhere else the person copies it.
//!
//! The address holds the sign-in's code, so nothing here logs or shows it.

use std::rc::Rc;

use futures::stream::LocalBoxStream;
use gpui_kit::Global;
use url::Url;

/// What a page gives its MCP sign-ins; on the desktop there is none.
#[derive(Clone)]
pub(crate) struct ReturnPage {
    /// Where the browser comes back to.
    pub(crate) address: String,
    pub(crate) lands: Lands,
    pub(crate) device: Device,
    /// Hears each address that comes back from now on, until dropped.
    pub(crate) listen: Rc<dyn Fn() -> LocalBoxStream<'static, Returned>>,
}

impl Global for ReturnPage {}

/// Who gets the address a browser came back to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(any(test, target_family = "wasm")),
    expect(dead_code, reason = "only a page has a return")
)]
pub(crate) enum Lands {
    /// This page, by itself.
    Here,
    /// The tab it opened in alone, whatever that shows: the person copies it.
    Elsewhere,
}

/// What the page's browser runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(any(test, target_family = "wasm")),
    expect(dead_code, reason = "only a page has a return")
)]
pub(crate) enum Device {
    Computer,
    /// It may close a page's connections while another tab is in front.
    Phone,
}

/// One address a browser came back to.
pub(crate) struct Returned {
    pub(crate) address: String,
    /// Tells the tab it came from that the daemon took it.
    pub(crate) taken: Box<dyn FnOnce()>,
}

/// `returned` as the daemon takes it, if it is what the browser of the
/// sign-in whose page is `page` comes back to: the address that page names,
/// with its `state`. The daemon checks both too, but this way another
/// sign-in's address, or one another site made up, never reaches it.
pub(crate) fn of_sign_in(page: &str, returned: &str) -> Option<Url> {
    let page = Url::parse(page).ok()?;
    let address = Url::parse(&value(&page, "redirect_uri")?).ok()?;
    let returned = returned.trim();
    // A phone's address bar may copy without the scheme.
    let returned = Url::parse(returned)
        .or_else(|_| Url::parse(&format!("http://{returned}")))
        .ok()?;
    let same = (address.origin(), address.path()) == (returned.origin(), returned.path());
    let state = value(&page, "state")?;
    (same && value(&returned, "state")? == state).then_some(returned)
}

/// The last `name` in `url`'s query, the one rho reads.
fn value(url: &Url, name: &str) -> Option<String> {
    let found = url.query_pairs().filter(|(key, _)| key == name).last();
    found.map(|(_, value)| value.into_owned())
}

#[cfg(test)]
mod tests {
    use super::of_sign_in;

    /// Only the address a sign-in's own page sends the browser back to is
    /// handed on, however it was copied.
    #[test]
    fn only_the_sign_ins_own_address_is_its_return() {
        let page = "https://provider.example/authorize?client_id=rho&state=a%2Bb\
                    &redirect_uri=http%3A%2F%2F127.0.0.1%3A8765%2Foauth%2Fcallback";
        let own = "http://127.0.0.1:8765/oauth/callback?code=c&state=a%2Bb";
        let cases = [
            (own.to_owned(), true),
            (format!(" {own}\n"), true),
            (own.replace("http://", ""), true),
            // The person refused, which ends the sign-in as well.
            (own.replace("code=c", "error=access_denied"), true),
            (own.replace("a%2Bb", "another"), false),
            // The daemon reads the last of two.
            (format!("{own}&state=another"), false),
            (own.replace("&state=a%2Bb", ""), false),
            (own.replace("8765", "8766"), false),
            (own.replace("127.0.0.1", "evil.example"), false),
            (own.replace("http:", "https:"), false),
            (own.replace("/oauth/callback", "/"), false),
            (page.to_owned(), false),
            ("hello".to_owned(), false),
            (String::new(), false),
        ];
        for (returned, is_own) in cases {
            let found = of_sign_in(page, &returned);
            assert_eq!(found.is_some(), is_own, "{returned:?}");
            if let Some(found) = found {
                assert!(
                    found.as_str().starts_with("http://127.0.0.1:8765/"),
                    "{found}"
                );
            }
        }
        // A page that names no return has none.
        assert!(of_sign_in("https://provider.example/?state=a%2Bb", own).is_none());
    }
}
