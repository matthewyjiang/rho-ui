//! Images pasted in the page. GPUI hands what a browser pastes to the
//! focused text field, and GPUI Kit's fields insert its text and drop its
//! images, so this takes a pasted image first, and gives it to the composer
//! when it has the keyboard.

use gpui_kit::{Action, App, ClipboardItem, Image, ImageFormat};
use js_sys::Uint8Array;
use wasm_bindgen::{closure::Closure, JsCast as _};
use wasm_bindgen_futures::JsFuture;

/// An image the browser pasted.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = rho_ui, no_json)]
pub(crate) struct Pasted(pub(crate) ClipboardItem);

/// Listens for pastes for as long as the page is open.
pub(super) fn listen(cx: &App) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let app = cx.to_async();
    let on_paste = Closure::<dyn FnMut(web_sys::ClipboardEvent)>::new(
        move |event: web_sys::ClipboardEvent| {
            let Some(data) = event.clipboard_data() else {
                return;
            };
            let Some((format, file)) = image(&data) else {
                return;
            };
            // A paste goes where the keyboard was, though reading the image
            // takes a moment.
            let taker = app.update(|cx| {
                let window = cx.windows().first().copied()?;
                let focus = window.update(cx, |_, window, cx| {
                    let empty = Pasted(ClipboardItem {
                        entries: Vec::new(),
                    });
                    let focus = window.focused(cx)?;
                    window.is_action_available(&empty, cx).then_some(focus)
                });
                Some((window, focus.ok()??))
            });
            let Some((window, focus)) = taker else {
                return;
            };
            event.prevent_default();
            event.stop_propagation();
            let app = app.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let bytes = match JsFuture::from(file.array_buffer()).await {
                    Ok(bytes) => Uint8Array::new(&bytes).to_vec(),
                    Err(error) => {
                        log::error!("rho-ui: the pasted image didn't read: {error:?}");
                        return;
                    }
                };
                let image = Image::from_bytes(format, bytes);
                let pasted = Pasted(ClipboardItem::new_image(&image));
                app.update(|cx| {
                    let _ = window.update(cx, |_, window, cx| {
                        focus.dispatch_action(&pasted, window, cx);
                    });
                });
            });
        },
    );
    // Ahead of GPUI's own listener, which is on an element inside.
    let ahead = true;
    let listening = document.add_event_listener_with_callback_and_bool(
        "paste",
        on_paste.as_ref().unchecked_ref::<js_sys::Function>(),
        ahead,
    );
    if let Err(error) = listening {
        log::error!("rho-ui: images won't paste: {error:?}");
    }
    on_paste.forget();
}

/// The image `data` holds, unless it is a picture of the text beside it, as
/// a spreadsheet copies its cells. A file's own name or path isn't such
/// text. The file stays readable after the event, which `data` doesn't.
fn image(data: &web_sys::DataTransfer) -> Option<(ImageFormat, web_sys::File)> {
    let items = data.items();
    let (format, file) = (0..items.length()).find_map(|ix| {
        let item = items.get(ix)?;
        let format = ImageFormat::from_mime_type(&item.type_())?;
        Some((format, item.get_as_file().ok().flatten()?))
    })?;
    let text = data.get_data("text/plain").unwrap_or_default();
    let name = text.rsplit(['/', '\\']).next();
    (text.is_empty() || name == Some(file.name().as_str())).then_some((format, file))
}
