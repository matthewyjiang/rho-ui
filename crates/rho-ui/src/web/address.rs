//! The page's address names the session on screen after its `#`, which a
//! browser sends to no server: `session=ID`, and `machine=ID`, as its Rho
//! names itself, if that isn't the server's. A link to one opens it.

use gpui_kit::App;
use rho_ui_core::DaemonId;
use url::form_urlencoded::{parse, Serializer};
use wasm_bindgen::JsValue;
use web_sys::{Event, Window};

use super::files::{listen_to, page_app};
use crate::machines::{MachineId, SessionKey};

/// The server's token, as `rho-ui serve` prints it, and the session.
pub(super) fn read(window: &Window) -> (Option<String>, Option<SessionKey>) {
    let hash = window.location().hash().unwrap_or_default();
    let value = |name: &str| {
        parse(hash.trim_start_matches('#').as_bytes())
            .find(|(key, value)| key == name && !value.is_empty())
            .map(|(_, value)| value.into_owned())
    };
    let session = value("session").map(|id| {
        let machine = value("machine").map_or_else(MachineId::local, |id| {
            DaemonId::new(id.as_str()).map_or_else(
                |_| MachineId::from(id.as_str()),
                |daemon| MachineId::linked(&daemon),
            )
        });
        SessionKey::new(machine, id.as_str().into())
    });
    (value("token"), session)
}

/// Has the address hold `session` alone. It replaces the one before, so the
/// page adds nothing to the browser's history.
pub(super) fn show(window: &Window, session: Option<&SessionKey>) {
    let url = session.map_or_else(
        || "/".to_owned(),
        |SessionKey { machine, id }| {
            let mut fragment = Serializer::for_suffix("/#".to_owned(), 2);
            fragment.append_pair("session", id.as_str());
            if let Some(daemon) = machine.linked_daemon() {
                fragment.append_pair("machine", daemon.as_str());
            } else if !machine.is_local() {
                fragment.append_pair("machine", &machine.to_string());
            }
            fragment.finish()
        },
    );
    if let Ok(history) = window.history() {
        let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&url));
    }
}

/// Opens the session of each new address. One with a token loads the page
/// anew instead ([`super::reload_on_new_token`]).
pub(super) fn listen(cx: &App) {
    let Some(page) = web_sys::window() else {
        return;
    };
    let app = cx.to_async();
    listen_to(&page.clone(), "hashchange", move |_: Event| {
        let (None, session) = read(&page) else {
            return;
        };
        app.update(|cx| {
            let Some(app) = page_app(cx) else {
                return;
            };
            app.update(cx, |app, cx| app.open_link(session, cx));
        });
    });
}
