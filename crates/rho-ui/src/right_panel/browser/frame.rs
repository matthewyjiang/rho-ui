//! A watched tab's frames on screen: each decoded off the UI thread into a
//! GPUI [`RenderImage`], drawn until the next replaces it.
//!
//! GPU memory is the catch. `img` puts each image in the window's sprite
//! atlas the first time it paints, and the atlas never evicts: only
//! `Window::drop_image` takes an image out. So a frame that is replaced is
//! dropped from the atlas once its replacement has painted, or the panel
//! would leak a frame's worth of GPU memory at the frame rate. A frame is
//! acked then too, as the daemon asks: after it is drawn.

use std::{io::Cursor, sync::Arc};

use base64::Engine as _;
use gpui_kit::{
    canvas, point, size, App, AppContext as _, Bounds, IntoElement, Pixels, Point, RenderImage,
    Size, Styled as _, Window,
};
use image::ImageFormat;
use rho_ui_core::{BrowserDriver, BrowserFrameParams, BrowserViewport, BrowserWatchId, Daemon};

/// A frame decoded for GPUI, in BGRA, or `None` for one that isn't a
/// JPEG, the one kind the daemon sends.
pub(super) fn decode(frame: &BrowserFrameParams) -> Option<Arc<RenderImage>> {
    let format = ImageFormat::from_mime_type(&frame.mime).filter(|&f| f == ImageFormat::Jpeg)?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&frame.data)
        .ok()?;
    let mut pixels = image::load(Cursor::new(bytes), format).ok()?.into_rgba8();
    // GPUI draws BGRA.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
}

/// Where a frame is drawn ([`place`]).
#[derive(Clone, Copy)]
pub(super) struct Drawn {
    /// The tab's viewport the frame shows, which input is in.
    pub(super) viewport: BrowserViewport,
    /// Window pixels per CSS pixel.
    pub(super) scale: f64,
    /// The frame's top left corner, in the window.
    pub(super) origin: Point<Pixels>,
    /// The frame's size, in window pixels: the person's may go past
    /// its box by less than a CSS pixel, which the box cuts off.
    pub(super) size: Size<Pixels>,
}

/// Where a frame of `viewport` is drawn in `frame_box`, as `driver`
/// drives: at the top and centered across. The agent's page is scaled to
/// fit. The person's, at the box's size while they drive, is drawn at its
/// own, scaled down only past rho's smallest viewport or while it catches
/// up with the box, and on whole window pixels across. A page less than a
/// window pixel larger than the box, as `view_size` rounds up, stays at its
/// own size, and the box cuts off the rest.
pub(super) fn place(
    frame_box: Bounds<Pixels>,
    viewport: BrowserViewport,
    driver: BrowserDriver,
) -> Drawn {
    let person_drives = driver == BrowserDriver::User;
    let (width, height) = (
        f64::from(frame_box.size.width.as_f32()),
        f64::from(frame_box.size.height.as_f32()),
    );
    let fit =
        (width / f64::from(viewport.width.max(1))).min(height / f64::from(viewport.height.max(1)));
    let covers = f64::from(viewport.width) < width + 1. && f64::from(viewport.height) < height + 1.;
    let scale = if !person_drives {
        fit
    } else if covers {
        1.
    } else {
        fit.min(1.)
    };
    let drawn = size(
        window_pixels(f64::from(viewport.width) * scale),
        window_pixels(f64::from(viewport.height) * scale),
    );
    let spare = (frame_box.size.width - drawn.width).max(Pixels::ZERO) / 2.;
    let left = if person_drives { spare.floor() } else { spare };
    Drawn {
        viewport,
        scale,
        origin: point(frame_box.origin.x + left, frame_box.origin.y),
        size: drawn,
    }
}

/// `length` in window pixels, as GPUI lays them out.
pub(super) fn window_pixels(length: f64) -> Pixels {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::as_conversions,
        reason = "a length in the window, far inside f32"
    )]
    Pixels::from(length as f32)
}

/// The ack a frame is owed once it has painted.
pub(super) struct Ack {
    pub(super) daemon: Daemon,
    pub(super) watch: BrowserWatchId,
    pub(super) seq: u64,
}

/// A decoded frame, and the tab's viewport it shows, in CSS pixels: the
/// one a person's input on it is in.
pub(super) struct Frame {
    pub(super) image: Arc<RenderImage>,
    pub(super) viewport: BrowserViewport,
}

/// The frame on screen, of tab `tab`, and the images it replaced, which
/// the next paint drops from the atlas.
#[derive(Default)]
pub(super) struct Frames {
    shown: Option<(String, Frame)>,
    retired: Vec<Arc<RenderImage>>,
}

impl Frames {
    /// Shows `frame`, of `tab`, in place of the frame on screen.
    pub(super) fn show(&mut self, tab: &str, frame: Frame) {
        self.clear();
        self.shown = Some((tab.to_owned(), frame));
    }

    /// Takes the frame off screen, as its tab is no longer shown.
    pub(super) fn clear(&mut self) {
        if let Some((_, frame)) = self.shown.take() {
            self.retired.push(frame.image);
        }
    }

    /// Drops every image from every window's atlas, the frame on screen's
    /// too, as the surface goes or starts over.
    pub(super) fn release(&mut self, cx: &mut App) {
        self.clear();
        for image in self.retired.drain(..) {
            cx.drop_image(image, None);
        }
    }

    /// The frame on screen, if it is of `tab`.
    pub(super) fn of(&self, tab: &str) -> Option<&Frame> {
        self.shown
            .as_ref()
            .filter(|(shown, _)| shown == tab)
            .map(|(_, frame)| frame)
    }

    /// The frame on screen, of whichever tab is shown: the surface clears
    /// it once its tab no longer is.
    pub(super) fn on_screen(&self) -> Option<&Frame> {
        self.shown.as_ref().map(|(_, frame)| frame)
    }

    /// An element that, as it paints, drops the replaced images from the
    /// atlas and sends `ack`, the frame on screen's. It goes after the
    /// frame's own `img`, which has put that frame in the atlas by then.
    /// Nothing is owed while the panel doesn't draw: the watch stops then.
    pub(super) fn settle_on_paint(&mut self, ack: Option<Ack>) -> impl IntoElement + use<> {
        let retired = std::mem::take(&mut self.retired);
        canvas(
            |_, _, _| {},
            move |_, (), window: &mut Window, cx: &mut App| {
                for image in retired {
                    // Never fails: it only removes the image's tiles.
                    let _ = window.drop_image(image);
                }
                if let Some(Ack { daemon, watch, seq }) = ack {
                    // An ack after an unwatch is refused, harmlessly.
                    cx.background_spawn(async move {
                        let _ = daemon.ack_browser_frame(&watch, seq).await;
                    })
                    .detach();
                }
            },
        )
        .absolute()
        .size_0()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui_kit::{
        div, img, Context, ImageSource, IntoElement, ParentElement as _, Render, RenderImage,
        Styled as _, TestAppContext, TestDispatcher, Window,
    };
    use image::{Frame, RgbaImage};
    use rho_ui_core::BrowserViewport;

    use super::Frames;

    /// Draws the frame on screen, as the surface does: its `img`, then what
    /// settles it.
    #[derive(Default)]
    struct Shown(Frames);

    impl Render for Shown {
        fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
            let frame = self.0.on_screen().map(|frame| Arc::clone(&frame.image));
            div()
                .size_full()
                .children(frame.map(|frame| img(ImageSource::Render(frame)).size_full()))
                .child(self.0.settle_on_paint(None))
        }
    }

    /// A stream of frames keeps one in the GPU atlas, the one on screen,
    /// and none once the surface goes. Keep the images alive so GPUI's
    /// cleanup of unreferenced images can't mask a missed release.
    #[test]
    fn a_stream_of_frames_keeps_the_atlas_flat() {
        // With no renderer, a test window's atlas tracks what it holds. The
        // real text system, as with GPUI's test one the terminal's font test
        // in this process finds no font installed.
        let text_system = crate::ui_tests::text_system();
        let mut cx =
            TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text_system);
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|_, _| Shown::default());
        let mut drawn: Vec<Arc<RenderImage>> = Vec::new();
        for _ in 0..4 {
            let frame = Arc::new(RenderImage::new(vec![Frame::new(RgbaImage::new(8, 8))]));
            let shown = super::Frame {
                image: Arc::clone(&frame),
                viewport: BrowserViewport::new(8, 8),
            };
            view.update(cx, |view, cx| {
                view.0.show("tab-1", shown);
                cx.notify();
            });
            cx.run_until_parked();
            cx.update(|window, _| {
                assert!(
                    window.has_image_atlas_entry(&frame),
                    "the frame on screen is drawn"
                );
                for old in &drawn {
                    assert!(!window.has_image_atlas_entry(old), "a replaced frame left");
                }
            });
            drawn.push(frame);
        }
        // GPUI defers eviction while the last draw still uses the tile.
        view.update(cx, |view, cx| {
            view.0.release(cx);
            cx.notify();
        });
        cx.run_until_parked();
        cx.update(|window, _| {
            for old in &drawn {
                assert!(!window.has_image_atlas_entry(old), "a frame stayed");
            }
        });
    }
}
