//! An icon with a mark on its corner: a status dot at its top right, or a
//! small icon on a disc at its bottom right, as a machine's asleep moon.
//!
//! Not Kit's `Badge`: that sizes its mark in pixels (`badge.rs` in
//! gpui-component 1.1.0), so on the Machines graph zoomed out the mark
//! stays big while the icon under it shrinks, and runs over the card's
//! border. Here the mark is sized in rems, as the icon is, and scales
//! with it. At the default text size both are the same size as Kit's.

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{
    div, rems, AnyElement, App, Hsla, IntoElement, ParentElement as _, Rems, RenderOnce,
    Styled as _, Window,
};

/// A status dot's diameter, Kit's 6 pixels.
const DOT: Rems = rems(0.375);

/// The disc behind a corner icon, Kit's 16 pixels for a medium badge.
const DISC: Rems = rems(1.);

/// What sits on the icon's corner.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Mark {
    /// A dot of this colour, top right.
    Dot(Hsla),
    /// This icon in the page's colour on a disc of this one, bottom right.
    Icon(IconName, Hsla),
}

/// `icon` with `mark` on its corner.
#[derive(IntoElement)]
pub(crate) struct StatusMark {
    icon: AnyElement,
    mark: Mark,
    overhang: Rems,
}

impl StatusMark {
    pub(crate) fn new(icon: impl IntoElement, mark: Mark) -> Self {
        Self {
            icon: icon.into_any_element(),
            mark,
            overhang: rems(0.),
        }
    }

    /// Hangs the mark this far past the right edge, off what it would cover.
    pub(crate) fn overhang(mut self, by: Rems) -> Self {
        self.overhang = by;
        self
    }
}

impl RenderOnce for StatusMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let mark = match self.mark {
            Mark::Dot(color) => div().top_0().size(DOT).bg(color),
            Mark::Icon(icon, color) => div()
                .bottom_0()
                .size(DISC)
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_color(cx.theme().background)
                .bg(color)
                .text_color(cx.theme().background)
                .child(Icon::new(icon).xsmall()),
        };
        div()
            .relative()
            .flex_none()
            .child(self.icon)
            .child(mark.absolute().right(rems(-self.overhang.0)).rounded_full())
    }
}
