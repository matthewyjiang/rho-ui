//! Copying a picture to the clipboard, whole and at its full size, for
//! another app or a message box to take: from the lightbox, and from the
//! menu on a picture that opens in it.
//!
//! On Linux and Windows the app copies through `arboard`, not GPUI, which
//! (at 0.3.0) writes only text on Linux, so a picture would leave an empty
//! text there; gives Windows no bitmap, which some apps take alone; and
//! never tells that a copy failed. On macOS it copies through GPUI, which
//! writes a PNG there; `arboard` writes a TIFF, which rho takes from no
//! message box. Text goes through GPUI. A page copies through the browser
//! (`web/copy_image.rs`).

use std::sync::Arc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{menu::PopupMenuItem, ActiveTheme as _, Icon};
use gpui_kit::{
    App, AppContext as _, DevicePixels, Entity, Global, Rgba, Size, SvgRenderer, SvgSize, Window,
};
use image::{imageops, DynamicImage, ImageDecoder as _, ImageReader, RgbaImage};

use crate::{
    decoded, failure,
    held_menu::HeldMenu,
    lightbox::{drawing, Picture},
};

#[cfg(not(target_family = "wasm"))]
use self::desktop as platform;
#[cfg(target_family = "wasm")]
use crate::web::copy_image as platform;

/// The least a drawing is drawn at, in pixels to the window's one: twice,
/// so its text stays sharp on a screen denser than this one.
const DRAWING_SCALE: f32 = 2.;

/// A picture that can be copied. Make it when the control that copies it
/// shows: a page on plain http has to hold the picture before the click.
pub(crate) struct CopyImage {
    picture: Picture,
    ready: platform::Ready,
}

impl CopyImage {
    /// `None` in a browser that can't copy a picture.
    pub(crate) fn new(picture: &Picture, window: &Window, cx: &App) -> Option<Self> {
        Some(Self {
            picture: picture.clone(),
            ready: platform::Ready::new(|| Source::of(picture, window, cx))?,
        })
    }

    /// Copies it, then runs `done`. By then a notice has said why it failed,
    /// if it did.
    pub(crate) fn copy(
        &self,
        window: &mut Window,
        cx: &mut App,
        done: impl FnOnce(Result<(), Failed>, &mut Window, &mut App) + 'static,
    ) {
        let copied = self
            .ready
            .copy(Source::of(&self.picture, window, cx), window, cx);
        window
            .spawn(cx, async move |cx| {
                let copied = copied.await;
                let _ = cx.update(|window, cx| {
                    let copied = copied.map_err(|why| {
                        failure::tell("Couldn't copy the image", why, window, cx);
                        Failed
                    });
                    done(copied, window, cx);
                });
            })
            .detach();
    }

    /// The menu item that copies it.
    pub(crate) fn item(self) -> PopupMenuItem {
        PopupMenuItem::new("Copy image")
            .icon(Icon::new(Lucide::Copy))
            .on_click(move |_, window, cx| self.copy(window, cx, |_, _, _| {}))
    }
}

/// A copy that failed, and has said why.
pub(crate) struct Failed;

/// The menu on a picture, one for the window, drawn over it: the picture
/// may scroll away under it.
struct Menu(Entity<HeldMenu>);

impl Global for Menu {}

pub(crate) fn menu(cx: &mut App) -> Entity<HeldMenu> {
    if let Some(menu) = cx.try_global::<Menu>() {
        return menu.0.clone();
    }
    let menu = cx.new(|_| HeldMenu::default());
    cx.set_global(Menu(menu.clone()));
    menu
}

/// What a copy is made from, on any thread.
pub(crate) enum Source {
    Image(Arc<gpui_kit::Image>),
    Drawing {
        svg: Arc<gpui_kit::Image>,
        size: Size<DevicePixels>,
        /// What it is drawn to stand on, as its lines may be white.
        behind: Rgba,
        renderer: SvgRenderer,
    },
}

impl Source {
    fn of(picture: &Picture, window: &Window, cx: &App) -> Self {
        match picture {
            Picture::Image(image) => Self::Image(image.image()),
            Picture::Drawing(drawing) => Self::Drawing {
                svg: (drawing.svg)(cx.theme()),
                size: drawing::picture_size(drawing.size, window.scale_factor().max(DRAWING_SCALE)),
                behind: cx.theme().background.into(),
                renderer: cx.svg_renderer(),
            },
        }
    }

    /// Its pixels: a GIF's or an animated WebP's first frame.
    pub(crate) fn pixels(self) -> Result<RgbaImage, String> {
        let pixels = decoded::attempt(|| match self {
            Self::Image(image) => still(image.bytes()),
            Self::Drawing {
                svg,
                size,
                behind,
                renderer,
            } => drawn(&svg, size, behind, &renderer),
        });
        pixels
            .flatten()
            .ok_or_else(|| "Its data doesn't decode.".to_owned())
    }
}

fn still(bytes: &[u8]) -> Option<RgbaImage> {
    if bytes.starts_with(b"GIF8") {
        return Some(decoded::gif_frames(bytes).next()?.into_buffer());
    }
    let reader = ImageReader::new(std::io::Cursor::new(bytes));
    let mut decoder = reader.with_guessed_format().ok()?.into_decoder().ok()?;
    // Turned as a camera's photo says, as it shows.
    let turned = decoder.orientation().ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(turned);
    Some(image.into_rgba8())
}

fn drawn(
    svg: &gpui_kit::Image,
    size: Size<DevicePixels>,
    behind: Rgba,
    renderer: &SvgRenderer,
) -> Option<RgbaImage> {
    let tree = renderer.parse_svg(svg.bytes()).ok()?;
    let drawing = renderer
        .render_parsed(&tree, SvgSize::ExactSize(size))
        .ok()?;
    let size = drawing.size(0);
    let (width, height) = (
        u32::try_from(size.width.0).ok()?,
        u32::try_from(size.height.0).ok()?,
    );
    let mut pixels = RgbaImage::from_raw(width, height, drawing.as_bytes(0)?.to_vec())?;
    // GPUI draws BGRA.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    let [red, green, blue, _] = u32::from(behind).to_be_bytes();
    let mut copy = RgbaImage::from_pixel(width, height, image::Rgba([red, green, blue, 255]));
    imageops::overlay(&mut copy, &pixels, 0, 0);
    Some(copy)
}

#[cfg(not(target_family = "wasm"))]
mod desktop {
    use gpui_kit::{App, Task, Window};

    use super::Source;

    pub(super) struct Ready;

    impl Ready {
        #[expect(clippy::unnecessary_wraps, reason = "a browser may copy none")]
        pub(super) fn new(_: impl FnOnce() -> Source) -> Option<Self> {
            Some(Self)
        }

        /// Off the UI thread: a noisy 3000 × 2000 picture takes 0.1 s to
        /// encode, optimized.
        #[cfg(not(any(test, target_os = "macos")))]
        #[expect(clippy::unused_self, reason = "a page's holds the picture")]
        pub(super) fn copy(
            &self,
            source: Source,
            _: &Window,
            cx: &mut App,
        ) -> Task<Result<(), String>> {
            let clipboard = super::system::clipboard(cx);
            cx.background_executor()
                .spawn(async move { super::system::write(&clipboard, source.pixels()?) })
        }

        /// A test writes to GPUI's clipboard on every system, as that is
        /// the test's own.
        #[cfg(any(test, target_os = "macos"))]
        #[expect(clippy::unused_self, reason = "a page's holds the picture")]
        pub(super) fn copy(
            &self,
            source: Source,
            _: &Window,
            cx: &mut App,
        ) -> Task<Result<(), String>> {
            let png = cx
                .background_executor()
                .spawn(async move { super::png(&source.pixels()?) });
            cx.spawn(async move |cx| {
                let image = gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, png.await?);
                cx.update(|cx| {
                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_image(&image));
                });
                Ok(())
            })
        }
    }
}

#[cfg(not(target_family = "wasm"))]
fn png(pixels: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut png = std::io::Cursor::new(Vec::new());
    pixels
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|why| why.to_string())?;
    Ok(png.into_inner())
}

/// The clipboard of Linux and Windows.
#[cfg(not(any(test, target_family = "wasm", target_os = "macos")))]
mod system {
    use std::sync::{Arc, Mutex, PoisonError};

    use gpui_kit::{App, Global};
    use image::RgbaImage;

    /// The largest PNG an X11 app can be given, in bytes: `arboard` sends it
    /// in one request, which the X server takes up to 16 MiB of, less its
    /// header. A larger one would be copied, but paste nowhere.
    const X11_LIMIT: usize = (16 << 20) - 64;

    /// More than a PNG of so many pixels is ever larger than they are: one
    /// of noise was 0.004 MiB larger.
    const PNG_ROOM: usize = 1 << 20;

    /// Made by the first copy, then kept: on X11 a copy lasts only as long
    /// as this does.
    #[derive(Clone, Default)]
    pub(super) struct Clipboard(Arc<Mutex<Option<arboard::Clipboard>>>);

    impl Global for Clipboard {}

    pub(super) fn clipboard(cx: &mut App) -> Clipboard {
        if let Some(clipboard) = cx.try_global::<Clipboard>() {
            return clipboard.clone();
        }
        let clipboard = Clipboard::default();
        cx.set_global(clipboard.clone());
        let quitting = clipboard.clone();
        // Dropped, it hands its copy to X11's clipboard manager, if one runs.
        cx.on_app_quit(move |_| {
            let last = quitting
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            drop(last);
            async {}
        })
        .detach();
        clipboard
    }

    pub(super) fn write(clipboard: &Clipboard, pixels: RgbaImage) -> Result<(), String> {
        // As `arboard` chooses. Its fallback from Wayland to XWayland doesn't
        // show, so a larger one isn't refused there.
        let on_x11 = cfg!(unix) && std::env::var_os("WAYLAND_DISPLAY").is_none();
        if on_x11 && pixels.len() > X11_LIMIT - PNG_ROOM {
            let size = super::png(&pixels)?.len();
            if size > X11_LIMIT {
                let size = size.div_ceil(1 << 20);
                return Err(format!(
                    "It's {size} MB as a PNG, and X11 takes up to 16 MB."
                ));
            }
        }
        let side = |side| usize::try_from(side).map_err(|_| "It's too large.".to_owned());
        let copy = arboard::ImageData {
            width: side(pixels.width())?,
            height: side(pixels.height())?,
            bytes: pixels.into_raw().into(),
        };
        let mut clipboard = clipboard.0.lock().unwrap_or_else(PoisonError::into_inner);
        let clipboard = match &mut *clipboard {
            Some(clipboard) => clipboard,
            none => none.insert(arboard::Clipboard::new().map_err(said)?),
        };
        clipboard.set_image(copy).map_err(said)
    }

    fn said(why: arboard::Error) -> String {
        match why {
            arboard::Error::ClipboardOccupied => {
                "Another app is using the clipboard. Try again.".to_owned()
            }
            arboard::Error::ClipboardNotSupported => {
                "This desktop gives apps no clipboard for images.".to_owned()
            }
            arboard::Error::Unknown { description } => description,
            why => why.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use image::{codecs::jpeg::JpegEncoder, ExtendedColorType, ImageEncoder as _};

    use super::still;

    /// A camera's photo copies turned as it shows, not as its sensor lay.
    #[test]
    fn a_turned_photo_copies_upright() {
        let mut photo = Vec::new();
        let mut encoder = JpegEncoder::new(&mut photo);
        // One tag: orientation 6, a quarter turn.
        let exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        encoder.set_exif_metadata(exif.to_vec()).expect("EXIF");
        encoder
            .write_image(&[0; 40 * 20 * 3], 40, 20, ExtendedColorType::Rgb8)
            .expect("encode a JPEG");
        let copy = still(&photo).expect("it decodes");
        assert_eq!(copy.dimensions(), (20, 40));
    }
}
