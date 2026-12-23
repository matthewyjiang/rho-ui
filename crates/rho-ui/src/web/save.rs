//! Saving bytes from the page as a file on the person's own computer.

use gpui_kit::App;
use js_sys::{Array, Function, Reflect, Uint8Array};
use wasm_bindgen::{closure::Closure, JsCast as _, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, BlobPropertyBag, HtmlAnchorElement, Url};

use crate::download::NoRoom;

/// How long the browser may take to start on a file before its bytes are
/// freed, in ms: what FileSaver.js settled on, as Safari reads them only
/// some time after the click.
const FREED_AFTER: i32 = 40_000;

/// A file's bytes, a piece at a time, each in a blob: the browser holds
/// them, not the page, whose wasm memory never shrinks.
#[derive(Default)]
pub(crate) struct Parts(Array);

impl Parts {
    /// Adds `bytes`.
    ///
    /// # Errors
    ///
    /// [`NoRoom`] if the browser can't take them.
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<(), NoRoom> {
        let piece = blob_of(bytes).map_err(|_| NoRoom)?;
        self.0.push(&piece);
        Ok(())
    }

    /// Makes one file of the pieces, and reads its end back: a browser out
    /// of room takes a blob all the same, and only fails to read it.
    ///
    /// # Errors
    ///
    /// [`NoRoom`] if the browser doesn't hold it.
    pub(crate) async fn sealed(self) -> Result<Sealed, NoRoom> {
        let file = self.blob().map_err(|_| NoRoom)?;
        let size = file.size();
        if size > 0. {
            let last = file.slice_with_f64(size - 1.).map_err(|_| NoRoom)?;
            let read = JsFuture::from(last.array_buffer()).await;
            read.map_err(|_| NoRoom)?;
        }
        Ok(Sealed(file))
    }

    fn blob(&self) -> Result<Blob, JsValue> {
        let kind = BlobPropertyBag::new();
        kind.set_type("application/octet-stream");
        Blob::new_with_blob_sequence_and_options(&self.0, &kind)
    }
}

/// A file the browser holds whole.
pub(crate) struct Sealed(Blob);

impl Sealed {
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
        let url = Url::create_object_url_with_blob(&self.0)?;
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

/// A blob of `bytes`. `Uint8Array::from` would end the page where the browser
/// has no room, as nothing catches what it throws.
pub(super) fn blob_of(bytes: &[u8]) -> Result<Blob, JsValue> {
    let array: Function = Reflect::get(&js_sys::global(), &"Uint8Array".into())?.dyn_into()?;
    let size = u32::try_from(bytes.len()).map_err(|_| "too long a piece")?;
    let copy: Uint8Array = Reflect::construct(&array, &Array::of1(&size.into()))?.dyn_into()?;
    copy.copy_from(bytes);
    Blob::new_with_u8_array_sequence(&Array::of1(&copy))
}
