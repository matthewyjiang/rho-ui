//! A drawing in the lightbox, such as a diagram: an SVG, drawn again at
//! each size it is zoomed to, as a picture of it scaled up would blur.

use std::{rc::Rc, sync::Arc, time::Duration};

use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::{
    size, App, AppContext as _, Context, DevicePixels, Image, ImageSource, Pixels, RenderImage,
    SharedString, Size, SvgSize, Task, Window,
};

use super::Lightbox;
use crate::decoded;

/// How large a drawing is drawn, in the screen's pixels.
struct Limits {
    /// Its longest side.
    side: f32,
    /// Its area.
    pixels: f32,
}

/// The pixels take 64 MiB. GPUI draws an SVG no longer than `side` (its
/// `rasterize_tree`'s `MAX_SIZE`), and desktop GPUs take a texture as
/// long. In a debug build a chart of seven boxes took 0.4 s to draw with
/// this many pixels, and 3 ms at 1080 × 60. Past either, the picture is
/// scaled up.
#[cfg(not(target_family = "wasm"))]
const LIMITS: Limits = Limits {
    side: 8192.,
    pixels: 16_777_216.,
};

/// The web page draws on its one thread, which stops for as long, and may
/// be on a phone's GPU, whose longest texture can be 4096: a quarter of the
/// pixels, which took 0.1 s on the desktop.
#[cfg(target_family = "wasm")]
const LIMITS: Limits = Limits {
    side: 4096.,
    pixels: 4_194_304.,
};

/// How long a zoom rests before the drawing is drawn again: longer than
/// between two notches of a turning wheel, so a zoom draws once.
pub(crate) const REST: Duration = Duration::from_millis(150);

/// Gives an SVG in a theme's colors.
pub(crate) type InTheme = Rc<dyn Fn(&Theme) -> Arc<Image>>;

/// An SVG in the theme's colors, and the size it shows at when zoomed to
/// 100%.
#[derive(Clone)]
pub(crate) struct Drawing {
    /// The SVG in a theme: the same image until the theme changes.
    pub(crate) svg: InTheme,
    pub(crate) size: Size<Pixels>,
    /// What it is, such as "Mermaid diagram".
    pub(crate) label: SharedString,
}

/// A drawing's latest picture. The next is drawn off the UI thread, but on
/// the web, while this one shows, scaled.
#[derive(Default)]
pub(super) struct Sharp {
    picture: Option<Arc<RenderImage>>,
    /// The SVG and size last asked for, drawn or not.
    asked: Option<(Arc<Image>, Size<DevicePixels>)>,
    /// The picture being drawn; a newer one replaces it.
    task: Option<Task<()>>,
}

impl Sharp {
    /// Lets go of the picture, which GPUI otherwise keeps for the window.
    pub(super) fn release(&mut self, cx: &mut App) {
        if let Some(picture) = self.picture.take() {
            cx.drop_image(picture, None);
        }
    }
}

impl Lightbox {
    /// The latest picture of `drawing`, which shows at `shown`, in window
    /// pixels. Draws it again if that is another size than it was last
    /// drawn at, or the theme changed.
    pub(super) fn drawn(
        &mut self,
        drawing: &Drawing,
        shown: Size<Pixels>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> ImageSource {
        let svg = (drawing.svg)(cx.theme());
        self.draw_again(&svg, shown, window, cx);
        match &self.sharp.picture {
            Some(picture) => Arc::clone(picture).into(),
            None => decoded::source(&svg),
        }
    }

    fn draw_again(
        &mut self,
        svg: &Arc<Image>,
        shown: Size<Pixels>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        let want = picture_size(shown, window.scale_factor());
        let asked = Some((Arc::clone(svg), want));
        if self.sharp.asked == asked {
            return;
        }
        let before = std::mem::replace(&mut self.sharp.asked, asked);
        let zoomed = before.is_some_and(|(of, _)| of == *svg);
        let renderer = cx.svg_renderer();
        let svg = Arc::clone(svg);
        let executor = cx.background_executor().clone();
        let drawn = cx.background_spawn(async move {
            if zoomed {
                executor.timer(REST).await;
            }
            let tree = renderer.parse_svg(svg.bytes()).ok()?;
            renderer.render_parsed(&tree, SvgSize::ExactSize(want)).ok()
        });
        self.sharp.task = Some(cx.spawn_in(window, async move |this, cx| {
            let drawn = drawn.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // One GPUI can't draw keeps the picture it has.
                if let Some(picture) = drawn {
                    if let Some(old) = this.sharp.picture.replace(picture) {
                        cx.drop_image(old, Some(window));
                    }
                    cx.notify();
                }
            });
        }));
    }
}

/// The size to draw what shows at `shown` on a screen of `scale` pixels to
/// the window's one.
pub(crate) fn picture_size(shown: Size<Pixels>, scale: f32) -> Size<DevicePixels> {
    let (width, height) = (
        f32::from(shown.width) * scale,
        f32::from(shown.height) * scale,
    );
    let fits = (LIMITS.side / width.max(height))
        .min((LIMITS.pixels / (width * height)).sqrt())
        .min(1.);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "at most the longest side; f32 has no TryFrom to i32"
    )]
    let side = |length: f32| DevicePixels((length * fits).round().max(1.) as i32);
    size(side(width), side(height))
}

#[cfg(test)]
#[expect(clippy::disallowed_methods, reason = "a screen's own pixels")]
mod tests {
    use gpui_kit::px;

    use super::*;

    /// A drawing gets a picture pixel for each of the screen's, until its
    /// longest side or its area would take too much memory; then it keeps
    /// its proportions.
    #[test]
    fn a_picture_matches_the_screen_within_its_limits() {
        let cases = [
            ((300., 100.), 2., (600, 200)),
            ((10_000., 100.), 1., (8192, 82)),
            ((8000., 8000.), 1., (4096, 4096)),
            ((300., 0.1), 1., (300, 1)),
        ];
        for ((width, height), scale, want) in cases {
            let drawn = picture_size(size(px(width), px(height)), scale);
            assert_eq!(
                (drawn.width.0, drawn.height.0),
                want,
                "{width} × {height} at {scale}"
            );
        }
    }
}
