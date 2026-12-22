//! A drawing in the lightbox, such as a diagram: an SVG, drawn again at
//! each size it is zoomed to, as a picture of it scaled up would blur.

use std::{rc::Rc, sync::Arc};

use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::{
    size, App, AppContext as _, Context, DevicePixels, Image, ImageSource, ParsedSvg, Pixels,
    RenderImage, SharedString, Size, SvgSize, Task, Window,
};

use super::Lightbox;

/// The longest side a drawing is drawn at, in the screen's pixels: what
/// GPUI caps an SVG's picture at (its `rasterize_tree`'s `MAX_SIZE`).
const MAX_SIDE: f32 = 8192.;

/// The most pixels a drawing is drawn with, 64 MiB of them. In a debug
/// build a chart of seven boxes took 0.4 s to draw with this many, off the
/// UI thread, and 3 ms at 1080 × 60. Past it, the picture is scaled up.
const MAX_PIXELS: f32 = 16_777_216.;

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

/// A drawing's latest picture. One is drawn at a time, off the UI thread,
/// while the one before it shows, scaled.
#[derive(Default)]
pub(super) struct Sharp {
    /// The SVG last read, to draw at other sizes.
    parsed: Option<(Arc<Image>, Arc<ParsedSvg>)>,
    picture: Option<Arc<RenderImage>>,
    /// The SVG and size last asked for, drawn or not.
    asked: Option<(Arc<Image>, Size<DevicePixels>)>,
    drawing: Option<Task<()>>,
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
            None => svg.into(),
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
        if self.sharp.drawing.is_some() || self.sharp.asked == asked {
            return;
        }
        self.sharp.asked = asked;
        let renderer = cx.svg_renderer();
        let (parsed, svg) = (self.sharp.parsed.clone(), Arc::clone(svg));
        let drawn = cx.background_spawn(async move {
            let tree = match parsed {
                Some((of, tree)) if of == svg => tree,
                _ => Arc::new(renderer.parse_svg(svg.bytes()).ok()?),
            };
            let picture = renderer
                .render_parsed(&tree, SvgSize::ExactSize(want))
                .ok()?;
            Some(((svg, tree), picture))
        });
        self.sharp.drawing = Some(cx.spawn_in(window, async move |this, cx| {
            let drawn = drawn.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.sharp.drawing = None;
                // One GPUI can't draw keeps the picture it has.
                if let Some((parsed, picture)) = drawn {
                    this.sharp.parsed = Some(parsed);
                    if let Some(old) = this.sharp.picture.replace(picture) {
                        cx.drop_image(old, Some(window));
                    }
                }
                // Drawn again, if it was zoomed on meanwhile.
                cx.notify();
            });
        }));
    }
}

/// The size to draw what shows at `shown` on a screen of `scale` pixels to
/// the window's one.
fn picture_size(shown: Size<Pixels>, scale: f32) -> Size<DevicePixels> {
    let (width, height) = (
        f32::from(shown.width) * scale,
        f32::from(shown.height) * scale,
    );
    let fits = (MAX_SIDE / width.max(height))
        .min((MAX_PIXELS / (width * height)).sqrt())
        .min(1.);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "at most MAX_SIDE; f32 has no TryFrom to i32"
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
