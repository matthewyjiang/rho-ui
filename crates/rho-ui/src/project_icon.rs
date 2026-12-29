//! A project's icon as a GPUI asset, drawn off the UI thread.

use gpui_kit::{App, Asset, RenderImage, SharedString};
use rho_ui_core::project_icon::{Decode, IconFile, MAX_BYTES, MAX_SIDE};
pub(crate) use rho_ui_core::project_icon::{ProjectIcon, Scheme};
use std::{
    future::Future,
    hash::{Hash, Hasher},
    sync::Arc,
};

pub(crate) fn too_big_bytes(file: &str, size: u64) -> SharedString {
    const MIB: u64 = 1024 * 1024;
    // Rounded up, so a size just over the cap doesn't read as the cap.
    let tenths = size.saturating_mul(10).div_ceil(MIB);
    format!(
        "{file} is {}.{} MiB; project icons are read up to {} MiB",
        tenths / 10,
        tenths % 10,
        MAX_BYTES / MIB
    )
    .into()
}

/// An icon drawn `side` device pixels square at most. Keyed by the file's
/// bytes, so the same icon in many badges is drawn once, and by the theme
/// only for an icon drawn differently for each.
#[derive(Clone)]
pub(crate) struct Drawing {
    file: Arc<IconFile>,
    side: u32,
    scheme: Scheme,
}

impl Drawing {
    pub(crate) fn new(file: Arc<IconFile>, side: u32, scheme: Scheme) -> Self {
        Self { file, side, scheme }
    }

    fn draw(&self) -> Result<Arc<RenderImage>, Undrawn> {
        let file = self.file.file;
        let mut pixels = self.file.decode(self.side, self.scheme).map_err(|error| match error {
            Decode::TooLarge(width, height) => Undrawn::TooLarge(
                format!("{file} is {width}×{height} px; project icons are drawn from up to {MAX_SIDE} px a side")
                    .into(),
            ),
            Decode::Embeds(pixels) => Undrawn::TooLarge(
                format!("{file} holds images of {pixels} px in all; project icons are drawn from up to {MAX_SIDE}×{MAX_SIDE}")
                    .into(),
            ),
            Decode::Broken => Undrawn::Broken,
        })?;
        // GPUI draws BGRA.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        Ok(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
    }
}

impl Hash for Drawing {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (
            self.file.hash,
            self.side,
            self.file.themed.then_some(self.scheme),
        )
            .hash(state);
    }
}

/// Why an icon read doesn't draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Undrawn {
    /// An image over [`MAX_SIDE`] pixels a side: its badge says so.
    TooLarge(SharedString),
    /// Not an image of its kind: its badge shows the initials, as T3
    /// Code's does.
    Broken,
}

impl Asset for Drawing {
    type Source = Self;
    type Output = Result<Arc<RenderImage>, Undrawn>;

    #[expect(
        clippy::manual_async_fn,
        reason = "the future must be 'static, which an async fn holding the App isn't"
    )]
    fn load(drawing: Self, _: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        async move { drawing.draw() }
    }
}
