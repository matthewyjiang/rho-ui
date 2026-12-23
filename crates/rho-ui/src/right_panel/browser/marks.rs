//! Where the agent's newest browser call acted, marked over the frame: a
//! click or hover by coordinate pings its point, from the call's input, as
//! soon as it runs; a finished click or hover by ref outlines the element
//! with its ref, from the box rho measured just before the call acted
//! (`ToolContent::BrowserElement`). A mark lasts until the next browser
//! call, as the page may have changed since. It shows only over a frame
//! of the agent's viewport, which its point or box is in: a person
//! driving has the page laid out at their own size.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::{
    black, div, white, AnyElement, App, Div, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Rems, Styled as _, Window,
};
use rho_ui_core::MarkAt;

use super::frame::{window_pixels, Drawn};
use super::BrowserSurface;
use crate::{design::space, themes::luminance};

/// How wide a click's ping is.
const PING: Rems = Rems(1.375);

/// How tall an outline's label is.
const LABEL: Rems = Rems(1.25);

impl BrowserSurface {
    /// The mark of the newest browser call over tab `tab`'s frame, laid out
    /// in the frame as `drawn`, if the call acted on that tab.
    pub(super) fn mark(
        &self,
        tab: &str,
        drawn: Drawn,
        window: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let view = self.view.upgrade()?;
        let mark = view
            .read(cx)
            .browser_mark()
            .filter(|mark| mark.tab == tab && !self.driving(cx))?;
        let theme = cx.theme();
        let length = |css: f64| window_pixels(css * drawn.scale);
        let mark = match mark.at {
            MarkAt::Point(x, y) => {
                let side = PING.to_pixels(window.rem_size());
                ringed(side / 2., theme)
                    .id("browser-ping")
                    .test_support()
                    .left(length(x) - side / 2.)
                    .top(length(y) - side / 2.)
                    .size(side)
                    .bg(theme.info.opacity(0.2))
                    .into_any_element()
            }
            // The box is in the viewport rho measured it in.
            MarkAt::Element(element) if element.viewport == drawn.viewport => {
                let rect = element.rect;
                let (left, top) = (length(rect.x.into()), length(rect.y.into()));
                let height = length(rect.height.into());
                let outline = ringed(theme.radius, theme)
                    .id("browser-outline")
                    .test_support()
                    .left(left)
                    .top(top)
                    .w(length(rect.width.into()))
                    .h(height)
                    .bg(theme.info.opacity(0.1));
                let label = div()
                    .id("browser-outline-label")
                    .test_support()
                    .flex_none()
                    .max_w_full()
                    .truncate()
                    .px(space::PART)
                    .rounded(theme.radius)
                    .bg(theme.info)
                    .text_color(ink(theme))
                    .text_xs()
                    .line_height(LABEL)
                    .font_family(theme.mono_font_family.clone())
                    .child(element.element.clone());
                let line = LABEL.to_pixels(window.rem_size());
                let label = div()
                    .absolute()
                    .top(label_top(top, height, line, drawn.size.height))
                    .left_0()
                    .w_full()
                    .flex()
                    // Up to the element's left edge, or less where the label
                    // needs the room before the page's right edge.
                    .child(div().w(left).min_w_0())
                    .child(label);
                div()
                    .absolute()
                    .inset_0()
                    .child(outline)
                    .child(label)
                    .into_any_element()
            }
            MarkAt::Element(_) => return None,
        };
        Some(mark)
    }
}

/// The luminance at which black and white contrast alike with a color, 4.58
/// to 1: (l + 0.05)² = 0.05 × 1.05.
const EVEN_LUMINANCE: f32 = 0.179;

/// Black or white, whichever contrasts more with the theme's mark color.
fn ink(theme: &Theme) -> Hsla {
    if luminance(theme.info) > EVEN_LUMINANCE {
        black()
    } else {
        white()
    }
}

/// A mark with corners of `radius`, ringed in the mark color with a line of
/// [`ink`] inside, as the page under it may be as pale or dark as either.
fn ringed(radius: Pixels, theme: &Theme) -> Div {
    div()
        .absolute()
        .rounded(radius)
        .border_2()
        .border_color(theme.info)
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(radius)
                .border_1()
                .border_color(ink(theme)),
        )
}

/// Where a label `line` tall goes for an element at `top`, `height` tall, on
/// a page `page` tall: above it, else below, else inside its top edge.
fn label_top(top: Pixels, height: Pixels, line: Pixels, page: Pixels) -> Pixels {
    if top >= line {
        top - line
    } else if top + height + line <= page {
        top + height
    } else {
        top
    }
}
