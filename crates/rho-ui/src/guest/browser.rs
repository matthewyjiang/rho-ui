//! Browser side of a guest link. One request at a time, with no replay:
//! even a same-origin redirect must not forward a prompt or the key.

use std::time::Duration;

use gpui_kit::{App, AppContext as _, WindowOptions};
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Headers, RequestInit, RequestMode, RequestRedirect, Response};

use super::{
    view::{self, Guest},
    Snapshot,
};

pub(crate) fn take_token(window: &web_sys::Window) -> Option<String> {
    let hash = window.location().hash().ok()?;
    window
        .history()
        .ok()?
        .replace_state_with_url(&JsValue::NULL, "", Some("/guest"))
        .ok()?;
    hash.strip_prefix('#')
        .filter(|key| !key.is_empty())
        .map(str::to_owned)
}

pub(crate) fn open(token: Option<String>, cx: &mut App) {
    view::init(cx);
    let opening = gpui_kit::open_window(WindowOptions::default(), cx, Guest::new);
    cx.spawn(async move |cx| {
        let Ok((window, guest)) = opening.await else {
            log::error!("rho-ui: couldn't open the guest window");
            return;
        };
        let Some(token) = token else {
            guest.update(cx, |guest, cx| {
                guest.close("Open the original guest link in a new tab.", cx);
            });
            return;
        };
        let mut prompt: Option<String> = None;
        loop {
            let reply = feed(&token, prompt.as_deref()).await;
            let sending = prompt.is_some();
            let connected = cx.update_window(window, |_, window, cx| {
                guest.update(cx, |guest, cx| match reply {
                    Ok(snapshot) => {
                        guest.show(snapshot, window, cx);
                        true
                    }
                    Err(409) if !sending => true,
                    Err(status @ (409 | 413)) if sending => {
                        guest.reject(
                            if status == 409 {
                                "Prompt not accepted. Try again when the session is idle."
                            } else {
                                "Prompt too large. Shorten it before sending."
                            },
                            cx,
                        );
                        true
                    }
                    Err(status) => {
                        guest.close(
                            match status {
                                403 => "This guest link is no longer active.",
                                _ if sending => "Delivery unknown. Open the original link in a new tab to check.",
                                _ => "Disconnected. Open the original guest link in a new tab.",
                            },
                            cx,
                        );
                        false
                    }
                })
            });
            if !matches!(connected, Ok(true)) {
                break;
            }
            cx.background_executor().timer(Duration::from_secs(1)).await;
            prompt = guest.update(cx, |guest, _| guest.take_prompt());
        }
    })
    .detach();
}

/// Only status codes cross into the UI. A transport or decoding failure
/// has no HTTP status, like a browser response with status zero.
async fn feed(token: &str, prompt: Option<&str>) -> Result<Snapshot, u16> {
    let window = web_sys::window().ok_or(0_u16)?;
    let headers = Headers::new().map_err(|_| 0_u16)?;
    headers
        .set("Content-Type", "application/json")
        .map_err(|_| 0_u16)?;
    let request = RequestInit::new();
    request.set_method("POST");
    request.set_mode(RequestMode::SameOrigin);
    request.set_redirect(RequestRedirect::Error);
    request.set_headers_headers(&headers);
    let body = serde_json::json!({"token": token, "prompt": prompt});
    request.set_body_opt_str(Some(&body.to_string()));
    let response = JsFuture::from(window.fetch_with_str_and_init("/guest/feed", &request))
        .await
        .map_err(|_| 0_u16)?
        .dyn_into::<Response>()
        .map_err(|_| 0_u16)?;
    if response.status() != 200 {
        return Err(response.status());
    }
    let text = JsFuture::from(response.text().map_err(|_| 0_u16)?)
        .await
        .map_err(|_| 0_u16)?
        .as_string()
        .ok_or(0_u16)?;
    serde_json::from_str(&text).map_err(|_| 0_u16)
}
