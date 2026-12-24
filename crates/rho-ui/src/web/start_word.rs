//! Has a word an input method starts, whose keys don't reach the app, go on
//! in the field that a first letter goes to ([`crate::view_focus`]).

use gpui_kit::App;
use wasm_bindgen::{closure::Closure, JsCast as _};

use crate::view_focus::StartWord;

pub(super) fn init(cx: &App) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let app = cx.to_async();
    let on_start = Closure::<dyn Fn()>::new(move || {
        app.update(|cx| {
            let Some(window) = cx.windows().first().copied() else {
                return;
            };
            let _ = window.update(cx, |_, window, cx| {
                window.dispatch_action(Box::new(StartWord), cx);
                // After that, which waits as well.
                window.defer(cx, |window, cx| {
                    super::typing::note_focus(window, cx);
                });
            });
        });
    });
    let on_start = on_start.into_js_value();
    let listening =
        document.add_event_listener_with_callback("compositionstart", on_start.unchecked_ref());
    if let Err(error) = listening {
        log::error!("rho-ui: a word won't start a message: {error:?}");
    }
}
