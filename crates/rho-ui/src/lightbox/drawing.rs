//! A drawing in the lightbox, such as a diagram: an SVG, drawn again at
//! each size it is zoomed to, as a picture of it scaled up would blur.

use std::sync::Arc;

use gpui_kit::{
    size, App, AppContext as _, Context, DevicePixels, Image, ImageSource, ParsedSvg, Pixels,
    RenderImage, SharedString, Size, SvgSize, Task, Window,
};

use super::Lightbox;

/// The longest side a drawing is drawn at, in the screen's pixels: what
/// GPUI caps an SVG's picture at (its `rasterize_tree`'s `MAX_SIZE`).
const MAX_SIDE: f32 = 8192.;

/// The most pixels a drawing is drawn with, 64 MiB of them, enough for four
/// 1920 × 1080 screens each way. Past this it is scaled up.
const MAX_PIXELS: f32 = 16_777_216.;

/// An SVG, and the size it shows at when zoomed to 100%.
#[derive(Clone)]
pub(crate) struct Drawing {
    pub(crate) svg: Arc<Image>,
    pub(crate) size: Size<Pixels>,
    /// What it is, such as "Mermaid diagram".
    pub(crate) label: SharedString,
}

/// A drawing's latest picture. One is drawn at a time, off the UI thread,
/// while the one before it shows, scaled.
#[derive(Default)]
pub(super) struct Sharp {
    svg: Option<Arc<ParsedSvg>>,
    picture: Option<Arc<RenderImage>>,
    /// The size last asked for, drawn or not.
    asked: Option<Size<DevicePixels>>,
    drawing: Option<Task<()>>,
}

impl Sharp {
    /// What shows now: `drawing`'s own picture until one is drawn.
    pub(super) fn source(&self, drawing: &Drawing) -> ImageSource {
        match &self.picture {
            Some(picture) => Arc::clone(picture).into(),
            None => Arc::clone(&drawing.svg).into(),
        }
    }

    /// Lets go of the picture, which GPUI otherwise keeps for the window.
    pub(super) fn release(&mut self, cx: &mut App) {
        if let Some(picture) = self.picture.take() {
            cx.drop_image(picture, None);
        }
    }
}

impl Lightbox {
    /// Draws `drawing` again if it shows at another size than it was last
    /// drawn at: `shown`, in window pixels.
    pub(super) fn sharpen(
        &mut self,
        drawing: &Drawing,
        shown: Size<Pixels>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        let want = picture_size(shown, window.scale_factor());
        if self.sharp.drawing.is_some() || self.sharp.asked == Some(want) {
            return;
        }
        self.sharp.asked = Some(want);
        let renderer = cx.svg_renderer();
        let (parsed, source) = (self.sharp.svg.clone(), Arc::clone(&drawing.svg));
        let drawn = cx.background_spawn(async move {
            let svg = match parsed {
                Some(svg) => svg,
                None => Arc::new(renderer.parse_svg(source.bytes()).ok()?),
            };
            let picture = renderer
                .render_parsed(&svg, SvgSize::ExactSize(want))
                .ok()?;
            Some((svg, picture))
        });
        self.sharp.drawing = Some(cx.spawn_in(window, async move |this, cx| {
            let drawn = drawn.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.sharp.drawing = None;
                // One GPUI can't draw keeps the picture it has.
                if let Some((svg, picture)) = drawn {
                    this.sharp.svg = Some(svg);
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
