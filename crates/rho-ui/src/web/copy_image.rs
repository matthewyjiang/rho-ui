//! Copying a picture from the page. A browser gives a page the clipboard
//! for pictures only over https or on localhost; elsewhere, Chromium still
//! copies one that a frame shows ([`copy_frame`]).

use gpui_kit::{App, Task, Window};
use image::RgbaImage;
use js_sys::{Array, Object, Reflect};
use wasm_bindgen::{Clamped, JsCast as _, JsValue};
use wasm_bindgen_futures::{future_to_promise, JsFuture};
use web_sys::{Blob, ClipboardItem, ImageData, OffscreenCanvas, OffscreenCanvasRenderingContext2d};

use super::{copy_frame::Frame, save::blob_of, webp};
use crate::copy_image::Source;

const PNG: &str = "image/png";

/// How this page copies a picture.
pub(crate) enum Ready {
    Clipboard,
    Framed(Frame),
}

impl Ready {
    /// `None` if this browser can't here.
    pub(crate) fn new(source: impl FnOnce() -> Source) -> Option<Self> {
        if web_sys::window()?.is_secure_context() {
            let item = Reflect::has(&js_sys::global(), &"ClipboardItem".into());
            return (item == Ok(true)).then_some(Self::Clipboard);
        }
        if !Frame::works() {
            return None;
        }
        Frame::of(shown(source()))
            .inspect_err(|why| log::error!("rho-ui: no frame to copy from: {why:?}"))
            .ok()
            .map(Self::Framed)
    }

    /// Call it while the click or key press is handled, as Safari lets a
    /// page copy only then: the picture itself may follow.
    pub(crate) fn copy(
        &self,
        source: Source,
        window: &Window,
        cx: &mut App,
    ) -> Task<Result<(), String>> {
        match self {
            Self::Framed(frame) => frame.copy(cx),
            Self::Clipboard => {
                let written = write(source);
                window.spawn(cx, async move |_| {
                    let written = match written {
                        Ok(written) => JsFuture::from(written).await,
                        Err(why) => Err(why),
                    };
                    written.map(|_| ()).map_err(|why| said(&why))
                })
            }
        }
    }
}

/// Has the browser copy `source` as a PNG, the one format each takes.
fn write(source: Source) -> Result<js_sys::Promise, JsValue> {
    let png = future_to_promise(async move { png(source).await.map(JsValue::from) });
    let formats = Object::new();
    Reflect::set(&formats, &PNG.into(), &png)?;
    let item = ClipboardItem::new_with_record_from_str_to_blob_promise(&formats)?;
    let window = web_sys::window().ok_or("no browser window")?;
    Ok(window.navigator().clipboard().write(&Array::of1(&item)))
}

async fn png(source: Source) -> Result<Blob, JsValue> {
    let canvas = match source {
        Source::Image(image) if image.format() == gpui_kit::ImageFormat::Png => {
            return typed(image.bytes(), PNG);
        }
        Source::Image(image) => webp::canvas(blob_of(image.bytes())).await?.0,
        drawing @ Source::Drawing { .. } => painted(&drawing.pixels()?)?,
    };
    JsFuture::from(canvas.convert_to_blob()?).await?.dyn_into()
}

/// A picture for a frame to show: a file's bytes as they are, which the
/// browser reads itself.
async fn shown(source: Source) -> Result<Blob, JsValue> {
    match source {
        Source::Image(image) => typed(image.bytes(), image.format().mime_type()),
        drawing @ Source::Drawing { .. } => png(drawing).await,
    }
}

fn painted(pixels: &RgbaImage) -> Result<OffscreenCanvas, JsValue> {
    let (width, height) = pixels.dimensions();
    let canvas = OffscreenCanvas::new(width, height)?;
    let context = canvas.get_context("2d")?.ok_or("no canvas to draw on")?;
    let context: OffscreenCanvasRenderingContext2d = context.dyn_into()?;
    let data = ImageData::new_with_u8_clamped_array_and_sh(Clamped(pixels), width, height)?;
    context.put_image_data(&data, 0., 0.)?;
    Ok(canvas)
}

/// A blob of `bytes` that says it is a `kind`.
fn typed(bytes: &[u8], kind: &str) -> Result<Blob, JsValue> {
    let blob = blob_of(bytes)?;
    blob.slice_with_f64_and_f64_and_content_type(0., blob.size(), kind)
}

pub(super) fn said(why: &JsValue) -> String {
    let Some(why) = why.dyn_ref::<js_sys::Error>() else {
        let why = why.as_string();
        return why.unwrap_or_else(|| "The browser refused.".to_owned());
    };
    if why.name() == "NotAllowedError" {
        "The browser didn't allow it.".to_owned()
    } else {
        why.message().into()
    }
}
