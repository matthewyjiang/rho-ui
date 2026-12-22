//! What the browser test (`tests/browser`) sees of the page. Nothing on a
//! canvas can be found from outside, so the page says what the last frame
//! drew: the elements the headless UI tests find, by the same ids, and the
//! text. Only the page `cargo xtask web --test` builds has this.

use gpui_kit::{base::test_support, App, Bounds, Pixels, Window};
use serde_json::{json, Value};
use wasm_bindgen::{closure::Closure, JsValue};

/// Gives the page two functions. `rhoUiSeen()` returns [`seen`] as JSON, and
/// draws nothing, so a frame the app forgot to draw stays missing.
/// `rhoUiRepaint()` has the next frame paint everything: a view that didn't
/// change is painted from GPUI's cache, which leaves its text out of
/// [`seen`], but not its elements.
pub(super) fn init(cx: &mut App) {
    let app = cx.to_async();
    let ask = Closure::<dyn Fn() -> String>::new(move || app.update(seen).to_string());
    give("rhoUiSeen", &ask.into_js_value());
    let app = cx.to_async();
    let repaint = Closure::<dyn Fn()>::new(move || app.update(App::refresh_windows));
    give("rhoUiRepaint", &repaint.into_js_value());
}

/// Makes `function` the page's global `name`, which keeps it.
fn give(name: &str, function: &JsValue) {
    let page: JsValue = js_sys::global().into();
    js_sys::Reflect::set(&page, &name.into(), function).expect("the page takes a new global");
}

/// The elements and text of the window's last frame; none before it opens.
fn seen(cx: &mut App) -> Value {
    let window = cx.windows().first().copied();
    window
        .and_then(|window| window.update(cx, |_, window, _| drawn(window)).ok())
        .unwrap_or_else(|| json!({ "elements": [], "texts": [] }))
}

fn drawn(window: &mut Window) -> Value {
    let elements: Vec<Value> = test_support::snapshots(window)
        .iter()
        .map(|element| {
            let path: Vec<String> = element.path().iter().map(ToString::to_string).collect();
            json!({
                "path": path,
                "box": corners(element.bounds()),
                "visible": element.visible(),
                "label": element.label(),
                "value": element.value(),
                "selected": element.selected(),
                "disabled": element.disabled(),
            })
        })
        .collect();
    let texts: Vec<Value> = test_support::texts(window)
        .iter()
        .map(|text| {
            json!({
                "text": text.text(),
                "box": corners(text.bounds()),
                "visible": text.visible(),
            })
        })
        .collect();
    json!({ "elements": elements, "texts": texts })
}

/// Left, top, right and bottom, in CSS pixels.
fn corners(bounds: Bounds<Pixels>) -> [f32; 4] {
    [bounds.left(), bounds.top(), bounds.right(), bounds.bottom()].map(f32::from)
}
