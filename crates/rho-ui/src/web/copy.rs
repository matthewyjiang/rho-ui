//! Copying on an insecure address. A browser gives a page
//! `navigator.clipboard` only over https or on localhost, and GPUI's copy
//! calls it regardless, which throws inside the app and freezes it. So
//! where the browser has none, this puts one there for GPUI to call, which
//! copies through the browser's `copy` event: that works on any address.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    component::{notification::Notification, WindowExt as _},
    App, AsyncApp,
};
use js_sys::{Error, Object, Promise, Reflect};
use wasm_bindgen::{closure::Closure, JsCast as _, JsValue};

use crate::keys::couldnt_paste;

/// Gives the page a `navigator.clipboard` if the browser didn't.
pub(super) fn init(cx: &App) {
    let Some(window) = web_sys::window().filter(|window| !window.is_secure_context()) else {
        return;
    };
    let app = cx.to_async();
    let write = Closure::<dyn Fn(String) -> Promise>::new({
        let app = app.clone();
        move |text: String| {
            if !copy(&text) {
                notify(&app, Notification::error("Couldn't copy"));
            }
            Promise::resolve(&JsValue::UNDEFINED)
        }
    });
    // Nothing reads the clipboard here but the browser's own paste.
    let read = Closure::<dyn Fn() -> Promise>::new(move || {
        notify(&app, couldnt_paste());
        let refused = Error::new("a page on an insecure address can't read the clipboard");
        refused.set_name("NotAllowedError");
        Promise::reject(&refused)
    });
    let clipboard = Object::new();
    let set = |on: &JsValue, name: &str, value: &JsValue| {
        if let Err(error) = Reflect::set(on, &name.into(), value) {
            log::error!("rho-ui: copying won't work: {error:?}");
        }
    };
    set(&clipboard, "writeText", &write.into_js_value());
    set(&clipboard, "read", &read.into_js_value());
    set(&window.navigator(), "clipboard", &clipboard);
}

/// Copies `text` through a `copy` event the page asks for, which browsers
/// allow inside a key press or a click. Whether it did.
fn copy(text: &str) -> bool {
    let document = web_sys::window().and_then(|window| window.document());
    let Some(document) = document else {
        return false;
    };
    let copied = Rc::new(Cell::new(false));
    let on_copy = Closure::<dyn Fn(web_sys::ClipboardEvent)>::new({
        let (text, copied) = (text.to_owned(), Rc::clone(&copied));
        move |event: web_sys::ClipboardEvent| {
            // `beforecopy`, which has no data to set, asks whether there is
            // something to copy: cancelling it says yes.
            event.prevent_default();
            event.stop_propagation();
            if event.type_() == "copy" {
                let set = event
                    .clipboard_data()
                    .map(|data| data.set_data("text/plain", &text));
                copied.set(matches!(set, Some(Ok(()))));
            }
        }
    });
    let on_copy = on_copy.as_ref().unchecked_ref();
    let events = ["beforecopy", "copy"];
    for event in events {
        let _ = document.add_event_listener_with_callback_and_bool(event, on_copy, true);
    }
    let asked = document
        .unchecked_ref::<web_sys::HtmlDocument>()
        .exec_command("copy");
    for event in events {
        let _ = document.remove_event_listener_with_callback_and_bool(event, on_copy, true);
    }
    asked == Ok(true) && copied.get()
}

/// Shows `note` once the app is done with the copy or paste it is in.
fn notify(app: &AsyncApp, note: Notification) {
    let app = app.clone();
    wasm_bindgen_futures::spawn_local(async move {
        app.update(|cx| {
            let Some(window) = cx.windows().first().copied() else {
                return;
            };
            let _ = window.update(cx, |_, window, cx| {
                window.push_notification(note, cx);
            });
        });
    });
}
