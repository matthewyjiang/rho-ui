//! Stops the page's animations while the browser asks for reduced motion,
//! as its system's setting has it. GPUI Kit reads that setting on the
//! desktop alone (`gpui-base` 0.13.0's `reduce_motion.rs`, and 1.1.0's);
//! delete this once it asks the browser too.

use gpui_kit::App;
use wasm_bindgen::{closure::Closure, JsCast as _};

/// Follows the browser's setting from now on.
pub(super) fn init(cx: &mut App) {
    let query = web_sys::window().and_then(|window| {
        window
            .match_media("(prefers-reduced-motion: reduce)")
            .ok()?
    });
    let Some(query) = query else {
        return;
    };
    cx.set_reduce_motion(query.matches());
    let (app, asked) = (cx.to_async(), query.clone());
    let changed = Closure::<dyn Fn()>::new(move || {
        app.update(|cx| cx.set_reduce_motion(asked.matches()));
    });
    query.set_onchange(Some(changed.as_ref().unchecked_ref()));
    changed.forget(); // It listens for as long as the page is open.
}
