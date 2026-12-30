//! WebP images, which the browser decodes for the page: a still, or an
//! animation's first frame.

use std::{future::Future, sync::Arc};

use futures::channel::oneshot;
use gpui_kit::{ImageCacheError, RenderImage};
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, ImageBitmap, ImageData, OffscreenCanvas, OffscreenCanvasRenderingContext2d};

use super::save::blob_of;
use crate::decoded::INPUT_PIXELS;

/// Has the browser decode the WebP `bytes`. Fails if the browser refuses it,
/// or refuses to give its pixels.
pub(crate) fn decode(
    bytes: &[u8],
) -> impl Future<Output = Result<Arc<RenderImage>, ImageCacheError>> + Send + use<> {
    let (done, decoded) = oneshot::channel();
    let blob = blob_of(bytes);
    wasm_bindgen_futures::spawn_local(async move {
        let drawn = draw(blob).await.map_err(|why| format!("{why:?}"));
        if let Err(why) = &drawn {
            log::warn!("rho-ui: a WebP doesn't draw: {why}");
        }
        // Else nobody waits for it any more.
        let _ = done.send(drawn);
    });
    async move {
        let drawn = decoded.await.unwrap_or_else(|gone| Err(gone.to_string()));
        drawn.map_err(|why| ImageCacheError::Asset(why.into()))
    }
}

async fn draw(blob: Result<Blob, JsValue>) -> Result<Arc<RenderImage>, JsValue> {
    let (canvas, context) = canvas(blob).await?;
    read(&context, canvas.width(), canvas.height())
}

/// The image `blob`, as the browser decodes it, on a canvas of its size.
pub(super) async fn canvas(
    blob: Result<Blob, JsValue>,
) -> Result<(OffscreenCanvas, OffscreenCanvasRenderingContext2d), JsValue> {
    let window = web_sys::window().ok_or("no browser window")?;
    let bitmap = JsFuture::from(window.create_image_bitmap_with_blob(&blob?)?).await?;
    let bitmap: ImageBitmap = bitmap.dyn_into()?;
    let (width, height) = (bitmap.width(), bitmap.height());
    if u64::from(width) * u64::from(height) > INPUT_PIXELS {
        bitmap.close();
        return Err(format!("it is {width} × {height} px").into());
    }
    let canvas = OffscreenCanvas::new(width, height)?;
    let context = canvas.get_context("2d")?.ok_or("no canvas to draw on")?;
    let context: OffscreenCanvasRenderingContext2d = context.dyn_into()?;
    context.draw_image_with_image_bitmap(&bitmap, 0., 0.)?;
    bitmap.close();
    Ok((canvas, context))
}

/// The picture on a canvas, from its top left corner.
pub(super) fn read(
    context: &OffscreenCanvasRenderingContext2d,
    width: u32,
    height: u32,
) -> Result<Arc<RenderImage>, JsValue> {
    // An extension that guards canvases may give something else.
    let read: JsValue = context
        .get_image_data(0., 0., width.into(), height.into())?
        .into();
    let mut pixels = read.dyn_into::<ImageData>()?.data().0;
    // GPUI draws BGRA.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let pixels = image::RgbaImage::from_raw(width, height, pixels).ok_or("too few pixels")?;
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
}
