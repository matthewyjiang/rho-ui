//! Saving bytes from the page as a file on the person's own computer.

use gpui_kit::App;
use js_sys::{Array, Uint8Array};
use wasm_bindgen::{closure::Closure, JsCast as _, JsValue};
use web_sys::{Blob, BlobPropertyBag, HtmlAnchorElement, Url};

/// How long the browser may take to start on a file before its bytes are
/// freed, in ms: what FileSaver.js settled on, as Safari reads them only
/// some time after the click.
const FREED_AFTER: i32 = 40_000;

/// A file's bytes, a piece at a time. The browser holds them, not the wasm
/// memory, which never shrinks.
#[derive(Default)]
pub(crate) struct Parts(Array);

impl Parts {
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        self.0.push(&Uint8Array::from(bytes));
    }

    /// Has the browser save the file as `name`, a bare file name
    /// ([`crate::download::safe_name`]). It is never opened: a page or a
    /// drawing in it would run as Rho UI. So the link says `download`, and
    /// the type is one no browser shows.
    ///
    /// # Errors
    ///
    /// Says why when the browser refuses.
    pub(crate) fn save(self, name: &str, _: &App) -> Result<(), String> {
        self.try_save(name).map_err(|why| {
            why.dyn_ref::<js_sys::Error>().map_or_else(
                || "The browser refused to save it.".to_owned(),
                |why| String::from(why.message()),
            )
        })
    }

    fn try_save(self, name: &str) -> Result<(), JsValue> {
        let window = web_sys::window().ok_or("no browser window")?;
        let document = window.document().ok_or("no document")?;
        let link: HtmlAnchorElement = document.create_element("a")?.unchecked_into();
        let kind = BlobPropertyBag::new();
        kind.set_type("application/octet-stream");
        let blob = Blob::new_with_u8_array_sequence_and_options(&self.0, &kind)?;
        let url = Url::create_object_url_with_blob(&blob)?;
        link.set_href(&url);
        link.set_download(name);
        link.click();
        let free = Closure::once_into_js(move || {
            let _ = Url::revoke_object_url(&url);
        });
        window.set_timeout_with_callback_and_timeout_and_arguments_0(
            free.unchecked_ref(),
            FREED_AFTER,
        )?;
        Ok(())
    }
}
