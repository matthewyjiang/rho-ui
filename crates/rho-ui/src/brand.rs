//! Rho's artwork. Kit's icons take the text colour, so the full-colour
//! drawings use GPUI images instead.

use std::sync::{Arc, LazyLock};

use gpui_kit::component::{v_flex, ActiveTheme as _, ThemeMode};
use gpui_kit::{
    canvas, img, rems, App, Bounds, Corners, Global, IntoElement, ObjectFit, ParentElement as _,
    Pixels, Rems, RenderImage, Styled as _, Window,
};
use image::{imageops, ImageFormat, RgbaImage};

const ICON: &str = "rho/icon.svg";
const DARK_ICON: &str = "rho/icon-dark.svg";
const TOOLBAR: &str = "rho/icon-toolbar.svg";
const DARK_TOOLBAR: &str = "rho/icon-toolbar-dark.svg";
const PEACH: &[u8] = include_bytes!("../../../assets/icon.svg");
const STARLIGHT: &[u8] = include_bytes!("../../../assets/icon-dark.svg");

pub(crate) fn asset(path: &str) -> Option<&'static [u8]> {
    match path {
        ICON => Some(PEACH),
        DARK_ICON => Some(STARLIGHT),
        TOOLBAR => Some(include_bytes!("../../../assets/icon-toolbar.svg")),
        DARK_TOOLBAR => Some(include_bytes!("../../../assets/icon-toolbar-dark.svg")),
        _ => None,
    }
}

pub(crate) fn window_icon(cx: &App) -> &'static [u8] {
    if cx.theme().is_dark() {
        STARLIGHT
    } else {
        PEACH
    }
}

pub(crate) fn icon(size: Rems, cx: &App) -> impl IntoElement {
    img(if cx.theme().is_dark() {
        DARK_ICON
    } else {
        ICON
    })
    .size(size)
}

/// A separate 24-pixel drawing keeps the eyes and smile on whole pixels
/// at the default 16 px rem.
pub(crate) fn toolbar_icon(cx: &App) -> impl IntoElement {
    img(if cx.theme().is_dark() {
        DARK_TOOLBAR
    } else {
        TOOLBAR
    })
    .size(rems(1.5))
    .flex_none()
}

/// Share the spare space with an equal flexible spacer below the controls,
/// so the picture shrinks before it moves the controls. At the default scale
/// each pixel in the 270 by 90 drawing spans two screen pixels.
pub(crate) fn landscape(cx: &App) -> impl IntoElement {
    let mode = cx.theme().mode;
    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .items_center()
        .justify_end()
        .child(
            // Kit has no nearest-neighbour image. GPUI's img blends the
            // sprite's edges when the layout falls between art pixels.
            canvas(
                |_, _, _| (),
                move |bounds, (), window, cx| {
                    cx.default_global::<Landscape>().paint(mode, bounds, window);
                },
            )
            .w(rems(33.75))
            .h(rems(11.25))
            .max_w_full()
            .min_h_0(),
        )
}

/// Only one scene is on screen: on the empty page or over a draft. Keep
/// its last raster, not an atlas entry for every size the window passes.
#[derive(Default)]
struct Landscape(Option<(ThemeMode, Arc<RenderImage>)>);

impl Global for Landscape {}

impl Landscape {
    fn paint(&mut self, mode: ThemeMode, bounds: Bounds<Pixels>, window: &mut Window) {
        static DAY: LazyLock<RgbaImage> =
            LazyLock::new(|| decode(include_bytes!("../../../assets/rho-light.png")));
        static NIGHT: LazyLock<RgbaImage> =
            LazyLock::new(|| decode(include_bytes!("../../../assets/rho-dark.png")));
        let source = if mode.is_dark() { &*NIGHT } else { &*DAY };
        let original = gpui_kit::size(source.width().into(), source.height().into());
        let rect = window.pixel_snap_bounds(ObjectFit::Contain.get_bounds(bounds, original));
        let size = rect.size.to_device_pixels(window.scale_factor());
        if size.width.0 <= 0 || size.height.0 <= 0 {
            return;
        }
        if let Some((_, old)) = self
            .0
            .take_if(|(previous, image)| *previous != mode || image.size(0) != size)
        {
            let _ = window.drop_image(old);
        }
        let (_, image) = self.0.get_or_insert_with(|| {
            let pixels = imageops::resize(
                source,
                size.width.into(),
                size.height.into(),
                imageops::FilterType::Nearest,
            );
            (
                mode,
                Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])),
            )
        });
        let _ = window.paint_image(rect, rect, Corners::default(), Arc::clone(image), 0, false);
    }
}

fn decode(png: &[u8]) -> RgbaImage {
    let mut pixels = image::load_from_memory_with_format(png, ImageFormat::Png)
        .expect("bundled landscape PNG")
        .into_rgba8();
    // GPUI wants BGRA.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    pixels
}
