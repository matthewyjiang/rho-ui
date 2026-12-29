//! A project's badge: its own icon ([`crate::project_icon`]) when it has
//! one that draws, else its initials on a colored tile.
//!
//! Not Kit's `Avatar`: that sizes its initials by its `Size` preset rather
//! than the side it is given, so tiles of different sides get text of
//! different proportions, and it centers the line box rather than the
//! capitals in it. Here everything scales with the side, and the capitals
//! sit in the middle.

use std::sync::Arc;

use gpui_kit::base::{StyledExt as _, TestSupportExt as _};
use gpui_kit::component::{oklch, tooltip::Tooltip, ActiveTheme as _};
use gpui_kit::{
    div, img, px, relative, rems, App, Hsla, ImageSource, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Rems, RenderImage, RenderOnce, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled, Window,
};

use crate::project_icon::{Drawing, ProjectIcon, Scheme, Undrawn};

/// The initials' size, as a share of the tile's side.
const TEXT_SHARE: f32 = 0.5;
/// The corner radius, as a share of the tile's side.
const RADIUS_SHARE: f32 = 0.25;

/// What a project's badge shows: its own icon, else its initials.
#[derive(Clone, Debug)]
pub(crate) struct Mark {
    pub(crate) initials: SharedString,
    pub(crate) icon: Option<ProjectIcon>,
}

/// A tile `side` rems square showing a project's [`Mark`]: its icon, or
/// its initials in colors picked from them, so a project keeps its colors
/// everywhere it shows.
#[derive(IntoElement)]
pub(crate) struct Badge {
    mark: Mark,
    side: Rems,
    style: StyleRefinement,
}

/// What a badge's tile holds.
enum Face {
    Icon(Arc<RenderImage>),
    /// The initials, with why the icon doesn't show, for a tooltip, if the
    /// user can do something about it.
    Initials(Option<SharedString>),
}

impl Badge {
    pub(crate) fn new(mark: Mark, side: Rems) -> Self {
        Self {
            mark,
            side,
            style: StyleRefinement::default(),
        }
    }

    /// The corner radius of a tile `side` rems square.
    pub(crate) fn corner(side: Rems) -> Rems {
        rems(side.0 * RADIUS_SHARE)
    }

    fn face(&self, window: &mut Window, cx: &mut App) -> Face {
        let file = match &self.mark.icon {
            None => return Face::Initials(None),
            Some(ProjectIcon::TooBig { file, size }) => {
                return Face::Initials(Some(crate::project_icon::too_big_bytes(file, *size)))
            }
            Some(ProjectIcon::Read(file)) => Arc::clone(file),
        };
        // Inside the tile's border.
        let side = self.side.to_pixels(window.rem_size()) - BORDER * 2.;
        let device = f32::from(side * window.scale_factor());
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a badge is tens of pixels, which has no From"
        )]
        let device = device.ceil().max(1.) as u32;
        let scheme = if cx.theme().is_dark() {
            Scheme::Dark
        } else {
            Scheme::Light
        };
        match window.use_asset::<Drawing>(&Drawing::new(file, device, scheme), cx) {
            Some(Ok(image)) => Face::Icon(image),
            Some(Err(Undrawn::TooLarge(why))) => Face::Initials(Some(why)),
            // Initials while it draws, and for good when it can't.
            Some(Err(Undrawn::Broken)) | None => Face::Initials(None),
        }
    }

    /// The initials, with the capitals in the middle of the tile.
    fn initials(&self, window: &Window) -> impl IntoElement {
        let text_size = rems(self.side.0 * TEXT_SHARE).to_pixels(window.rem_size());
        // A line box centers ascent over descent, which puts capitals off
        // the middle by however much the font's ascent above cap height
        // differs from its descent. Shift by that difference. The ascent and
        // descent are the shaped line's, as painted: the font metrics' descent
        // is negative on some platforms. A font without a cap height stays put.
        let text_system = window.text_system();
        let style = window.text_style();
        let cap_height = text_system.cap_height(text_system.resolve_font(&style.font()), text_size);
        let initials = &self.mark.initials;
        let run = style.to_run(initials.len());
        let line = text_system.shape_line(initials.clone(), text_size, &[run], None);
        let nudge = if cap_height > Pixels::ZERO {
            (cap_height - line.ascent + line.descent) / 2.
        } else {
            Pixels::ZERO
        };
        div()
            .relative()
            .top(nudge)
            .text_size(text_size)
            .line_height(relative(1.))
            .whitespace_nowrap()
            .child(initials.clone())
    }
}

/// The tile's border: thin, so an icon keeps its edge, a black logo on a
/// dark theme and a white one on a light theme.
#[expect(
    clippy::disallowed_methods,
    reason = "border_1's one pixel, which an icon fits inside"
)]
const BORDER: Pixels = px(1.);

impl Styled for Badge {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Badge {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let corner = Self::corner(self.side).to_pixels(window.rem_size());
        let tile = div()
            .size(self.side)
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .rounded(corner)
            .border_1();
        match self.face(window, cx) {
            Face::Icon(image) => tile
                .border_color(cx.theme().border)
                .child(
                    img(ImageSource::Render(image))
                        .size_full()
                        .rounded(corner - BORDER),
                )
                .refine_style(&self.style)
                .into_any_element(),
            Face::Initials(why) => {
                let colors = Colors::new(&self.mark.initials, cx);
                let tile = tile
                    .border_color(colors.border)
                    .bg(colors.background)
                    .text_color(colors.foreground)
                    .child(self.initials(window))
                    .refine_style(&self.style);
                match why {
                    Some(why) => tile
                        .id(SharedString::from(format!("badge-{}", self.mark.initials)))
                        .test_support()
                        .tooltip(crate::tooltip::unless_menu(move || {
                            Tooltip::new(why.clone())
                        }))
                        .into_any_element(),
                    None => tile.into_any_element(),
                }
            }
        }
    }
}

/// Kit `Avatar`'s palette, which Kit keeps private: 12 evenly spaced
/// `OkLCH` hues at one lightness and chroma, so every tile has the same visual
/// weight and legible text.
struct Colors {
    background: Hsla,
    foreground: Hsla,
    border: Hsla,
}

impl Colors {
    const HUES: u8 = 12;

    fn new(initials: &SharedString, cx: &App) -> Self {
        let step = u8::try_from(gpui_kit::hash(initials) % u64::from(Self::HUES))
            .expect("a remainder of HUES fits in u8");
        let hue = f32::from(step) * (360. / f32::from(Self::HUES));
        if cx.theme().is_dark() {
            Self {
                background: oklch(0.30, 0.05, hue),
                foreground: oklch(0.82, 0.11, hue),
                border: oklch(0.36, 0.06, hue),
            }
        } else {
            Self {
                background: oklch(0.97, 0.032, hue),
                foreground: oklch(0.50, 0.145, hue),
                border: oklch(0.89, 0.05, hue),
            }
        }
    }
}
