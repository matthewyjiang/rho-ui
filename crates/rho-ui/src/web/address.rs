//! Keeps the page's address on the session it shows, and opens the one that
//! a link, or going back or forward, puts there ([`crate::address`]).

use gpui_kit::App;
use wasm_bindgen::JsValue;
use web_sys::{Event, Window};

use super::files::{listen_to, page_app};
use crate::{address::Address, app::SessionLink};

pub(super) fn read(window: &Window) -> Address {
    Address::read(&window.location().hash().unwrap_or_default())
}

/// Takes the server's token out of the address, so the address bar doesn't
/// show it.
pub(super) fn take_token(window: &Window) -> Option<String> {
    let mut address = read(window);
    let token = address.token.take()?;
    put(window, &address);
    Some(token)
}

/// Has the address name `session`, in place of the one it named: the page
/// itself adds nothing to the browser's history.
pub(super) fn show(window: &Window, session: Option<SessionLink>) {
    put(
        window,
        &Address {
            session,
            ..read(window)
        },
    );
}

fn put(window: &Window, address: &Address) {
    let fragment = address.fragment();
    let url = if fragment.is_empty() {
        "/".to_owned()
    } else {
        format!("/#{fragment}")
    };
    if let Ok(history) = window.history() {
        let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&url));
    }
}

/// Opens the session of each new address, for as long as the page is open.
/// One with a token loads the page anew instead
/// ([`super::reload_on_new_token`]).
pub(super) fn listen(cx: &App) {
    let Some(page) = web_sys::window() else {
        return;
    };
    let (target, app) = (page.clone(), cx.to_async());
    listen_to(&target, "hashchange", move |_: Event| {
        let address = read(&page);
        if address.token.is_some() {
            return;
        }
        app.update(|cx| {
            let window = cx.windows().first().copied();
            let (Some(window), Some(app)) = (window, page_app(cx)) else {
                return;
            };
            let _ = window.update(cx, |_, window, cx| {
                app.update(cx, |app, cx| {
                    app.open_link(address.session, window, cx);
                });
            });
        });
    });
}
