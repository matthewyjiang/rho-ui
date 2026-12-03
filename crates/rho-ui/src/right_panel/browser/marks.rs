//! Where the agent's newest browser call acted, marked over the frame: a
//! click or hover by coordinate pings its point, from the call's input, as
//! soon as it runs; a finished click or hover by ref outlines the element
//! with its ref, from the box rho measured just before the call acted
//! (`ToolContent::BrowserElement`). A mark lasts until the next browser
//! call, as the page may have changed since. It shows only over a frame
//! of the agent's viewport, which its point or box is in: a person
//! driving has the page laid out at their own size.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    div, point, rems, AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Point, Styled as _, Window,
};
use rho_ui_core::MarkAt;

use super::frame::{window_pixels, Drawn};
use super::BrowserSurface;
use crate::design::space;

/// How wide a click's ping is.
const PING_REMS: f32 = 1.375;

impl BrowserSurface {
    /// The mark of the newest browser call over tab `tab`'s frame, laid out
    /// in the frame's box, if the call acted on that tab.
    pub(super) fn mark(&self, tab: &str, window: &Window, cx: &App) -> Option<AnyElement> {
        let view = self.view.upgrade()?;
        let mark = view
            .read(cx)
            .browser_mark()
            .filter(|mark| mark.tab == tab && !self.driving(cx))?;
        let drawn = self.drawn(cx)?;
        // The marks are laid out in the frame's box.
        let frame_box = self.frame_box.get()?.origin;
        let theme = cx.theme();
        let mark = match mark.at {
            MarkAt::Point(x, y) => {
                let side = rems(PING_REMS).to_pixels(window.rem_size());
                let at = on_screen(drawn, (x, y)) - frame_box;
                div()
                    .id("browser-ping")
                    .test_support()
                    .absolute()
                    .left(at.x - side / 2.)
                    .top(at.y - side / 2.)
                    .size(side)
                    .rounded_full()
                    .border_2()
                    .border_color(theme.info)
                    .bg(theme.info.opacity(0.2))
                    .into_any_element()
            }
            // The box is in the viewport rho measured it in.
            MarkAt::Element(element) if element.viewport == drawn.viewport => {
                let rect = element.rect;
                let corner =
                    |x: u32, y: u32| on_screen(drawn, (f64::from(x), f64::from(y))) - frame_box;
                let at = corner(rect.x, rect.y);
                let end = corner(rect.x + rect.width, rect.y + rect.height);
                div()
                    .id("browser-outline")
                    .test_support()
                    .absolute()
                    .left(at.x)
                    .top(at.y)
                    .w(end.x - at.x)
                    .h(end.y - at.y)
                    .rounded(theme.radius)
                    .border_2()
                    .border_color(theme.info)
                    .bg(theme.info.opacity(0.1))
                    .child(
                        div()
                            .absolute()
                            .bottom_full()
                            .left_0()
                            .px(space::PART)
                            .rounded(theme.radius)
                            .bg(theme.info)
                            .text_color(theme.info_foreground)
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .child(element.element.clone()),
                    )
                    .into_any_element()
            }
            MarkAt::Element(_) => return None,
        };
        Some(mark)
    }
}

/// Where in the window point `(x, y)` of the page `drawn` shows is drawn,
/// in CSS pixels of its viewport.
fn on_screen(drawn: Drawn, (x, y): (f64, f64)) -> Point<Pixels> {
    drawn.origin
        + point(
            window_pixels(x * drawn.scale),
            window_pixels(y * drawn.scale),
        )
}
