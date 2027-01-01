//! rho-ui's design tokens: GPUI Kit's spacing scale, named for what a space
//! means here, so the same relationship gets the same space everywhere.
//!
//! Every length is in rems, so Settings > UI scale moves it with the text.
//! Kit's own `Theme::spacing_tokens()` are fixed pixels that don't follow
//! the UI scale: use them only to match a Kit part built on them, as the
//! lightbox matches the dialog's margin. A pixel is for physical geometry
//! only (a stroke, the platform's window buttons, a picture's own size):
//! clippy refuses `px` elsewhere (`clippy.toml`), and each place that needs
//! one says why in an `expect`.
//!
//! The scale follows Kit's design guide ("Spatial grammar"); the pixels in
//! the comments are at the default 16 px rem.

use std::ops::Range;

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    clipboard::Clipboard,
    h_flex,
    popover::Popover,
    scroll::ScrollableElement as _,
    v_flex, ActiveTheme as _, Icon, Sizable as _, Size, StyledExt as _, Theme,
};
use gpui_kit::{
    canvas, div, fill, font, linear_color_stop, linear_gradient, point, rems, size, AnyElement,
    App, Bounds, ContentMask, Div, ElementId, FontFeatureTag, FontFeatures, FontWeight,
    HighlightStyle, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Rems,
    RenderOnce, Role, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled, StyledText, TextRun, Window,
};

mod touch;

pub(crate) use touch::{touch_pad, touch_size, Touch, FINGER};

/// Space by the relationship it expresses.
pub(crate) mod space {
    use gpui_kit::Rems;

    /// Between the parts of one thing (the tools of one cluster, such as a
    /// row's actions or a band's icon buttons), and a box's edge to the
    /// rows that fill it: 4 px. An icon button's own frame already pads its
    /// glyph, so two side by side need no more than this.
    pub(crate) const PART: Rems = Rems(0.25);
    /// Between separate controls side by side, and from a control to the
    /// label beside it: 8 px.
    pub(crate) const SIBLING: Rems = Rems(0.5);
    /// Between a row's text and its trailing actions: 12 px.
    pub(crate) const GROUP: Rems = Rems(0.75);
}

/// `content`, scrolling in the height its parent leaves it.
pub(crate) fn scrolls(id: &'static str, scroll: &ScrollHandle, content: impl IntoElement) -> Div {
    let page = div()
        .id(id)
        .test_support()
        .size_full()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .child(content);
    div()
        .relative()
        .flex()
        .flex_col()
        .min_h_0()
        .child(page)
        .vertical_scrollbar(scroll)
}

/// Shades an edge of what `scroll` moves, over it, while more is beyond that
/// edge ([`shade_edges`]).
pub(crate) fn more_beyond(scroll: &ScrollHandle) -> impl IntoElement {
    let scroll = scroll.clone();
    canvas(
        |_, _, _| (),
        move |area, (), window, cx| shade_edges(&scroll, area, Pixels::ZERO, window, cx),
    )
    .absolute()
    .inset_0()
}

/// Paints a shade on each edge of `area`, whose corners are `round`, that
/// `scroll` has more beyond. A tint, as a fade to the background doesn't show
/// between two rows or columns.
pub(crate) fn shade_edges(
    scroll: &ScrollHandle,
    area: Bounds<Pixels>,
    round: Pixels,
    window: &mut Window,
    cx: &App,
) {
    let tint = cx.theme().foreground.opacity(0.2);
    let deep = space::SIBLING.to_pixels(window.rem_size());
    let (above, left) = (-scroll.offset().y, -scroll.offset().x);
    let (below, right) = (scroll.max_offset().y - above, scroll.max_offset().x - left);
    let (width, height) = (area.size.width, area.size.height);
    let (row, column) = (size(width, deep), size(deep, height));
    let to_bottom = area.origin + point(Pixels::ZERO, height - deep);
    let to_right = area.origin + point(width - deep, Pixels::ZERO);
    for (hidden, across, angle, at, strip) in [
        (above, height, 0., area.origin, row),
        (right, width, 90., to_right, column),
        (below, height, 180., to_bottom, row),
        (left, width, 270., area.origin, column),
    ] {
        // Less than a pixel is rounding.
        if hidden.as_f32() > 1. {
            let from = linear_color_stop(tint.opacity(0.), (1. - deep / across).max(0.));
            let shade = linear_gradient(angle, from, linear_color_stop(tint, 1.));
            // As large as `area` to have its corners, and drawn at the edge
            // alone, as a gradient's clear part is dithered too.
            let bounds = Bounds::new(at, strip);
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                window.paint_quad(fill(area, shade).corner_radii(round));
            });
        }
    }
}

/// A pane's edge to its first control's frame: the sidebar, its rail and
/// its header. With [`CHROME`] buttons this puts their glyphs on the rows'
/// text edge, 16 px in, and makes the rail 8 + 32 + 8 px wide.
pub(crate) const PANE_INSET: Rems = space::SIBLING;

/// Maximum inner width of the main session column: transcript rows, find
/// bar, composer, cards above the composer, and the draft project picker.
/// Always sits inside an outer `px_4` gutter so every band shares the same
/// edges on wide windows.
pub(crate) const CONTENT_WIDTH: Rems = Rems(48.);

/// The widest a reply's prose runs: 42 rem. What a reader scans rather than
/// reads (its code and tables, diffs, tool output) keeps its column's width.
pub(crate) const PROSE_WIDTH: Rems = Rems(42.);

/// A one-line row in a list of mixed rows, all as tall, whatever they
/// hold: the Agents surface. 32 px: its small title's line is 22.5 px
/// (measured) and a PR's pill [`pill::HEIGHT`], so the line keeps more
/// than [`space::PART`] above and below it.
pub(crate) const LIST_ROW: Rems = Rems(2.);

/// The width a one-line row's title keeps before its marks give way
/// ([`title_and_marks`]): 80 px, nine letters and an ellipsis of its small
/// text (`text_sm`, 14 px). With the UI font, "Port the t…" is 4.70 rem and
/// "Test the pa…" 5.27 (measured).
pub(crate) const ROW_TITLE_LEAST: Rems = Rems(5.);

/// The line a one-line row's title and marks sit on: 22 px, as tall as
/// the sidebar's title line, and under two of its marks (a 16 px line of
/// `text_xs`, a 12 px icon), so a mark wrapped below it shows nothing.
pub(crate) const ROW_LINE: Rems = Rems(1.375);

/// A one-line row's `title`, cut to fit, then `marks` (an agent's name, a
/// runtime's mark), on one line that takes the row's free width. The
/// marks give way one at a time, from the last, each whole, before the
/// title gets narrower than [`ROW_TITLE_LEAST`], and the title takes back
/// the width they leave. Past that, with no mark left, the title gets
/// narrower still, so what follows the line in the row stays whole.
pub(crate) fn title_and_marks(title: impl Styled + IntoElement, marks: Vec<AnyElement>) -> Div {
    // The marks that don't fit wrap onto lines below the first, which the
    // line clips. A line breaks by the title's basis, its least; the
    // title, first, then grows into the rest of its line, or shrinks when
    // the line is narrower than that.
    let title = title
        .flex_1()
        .flex_basis(ROW_TITLE_LEAST)
        .min_w_0()
        .truncate();
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .flex_1()
        .min_w_0()
        .h(ROW_LINE)
        .overflow_hidden()
        .child(title)
        .children(
            marks
                .into_iter()
                .map(|mark| div().flex_shrink_0().pl(space::PART).child(mark)),
        )
}

/// The window's bands of controls: the sidebar's header, rail and footer,
/// the title bar, the panel's header, and the composer's controls. Status
/// marks among them (a pull request's pill, the MCP servers' mark) keep
/// their own, smaller size: they read as labels, not commands. In a band,
/// the ghost buttons of one cluster (icons, or an icon and a count) sit
/// [`space::PART`] apart, their frames padding them, and [`space::SIBLING`]
/// separates the clusters, the marks and the text; text beside the icons
/// sits [`OnIconLine::on_icon_line`].
pub(crate) const CHROME: Size = Size::Medium;

/// Fields you type in, and the controls beside them.
pub(crate) const FIELD: Size = Size::Medium;

/// The row chooses one size for its commands: this for notices and compact
/// toolbars, [`CHROME`] or [`FIELD`] beside larger controls.
pub(crate) const TOOL: Size = Size::Small;

/// Text that belongs to a line or chip, not a row of commands: links,
/// disclosures and clickable metadata. Don't stretch it to fit a toolbar.
pub(crate) const INLINE: Size = Size::XSmall;

/// A borderless button on a `secondary` surface (the composer, cards above
/// it). Kit's `.ghost()` hovers with `accent`, which in dark themes can
/// match `secondary`; tinting with `foreground` stays visible on any surface.
pub(crate) fn ghost_on_secondary(cx: &App) -> ButtonCustomVariant {
    let foreground = cx.theme().foreground;
    ButtonCustomVariant::new(cx)
        .hover(foreground.alpha(0.08))
        .active(foreground.alpha(0.12))
}

/// A [`ghost_on_secondary`] button whose icon and text stay muted until
/// hovered: the quiet controls under the New session page's composer,
/// which name where and how the session runs without drawing the eye from
/// the message. The page's background is no `secondary`, but a tint of the
/// foreground shows on it as on any surface.
pub(crate) fn quiet(cx: &App) -> ButtonCustomVariant {
    let theme = cx.theme();
    ghost_on_secondary(cx)
        .foreground(theme.muted_foreground)
        .hover_foreground(theme.foreground)
}

/// How grave a [`Notice`] is, which its icon and color show.
#[derive(Clone, Copy)]
pub(crate) enum Tone {
    Info,
    Success,
    Warning,
    Error,
}

impl Tone {
    fn mark(self, cx: &App) -> (IconName, Hsla) {
        let theme = cx.theme();
        match self {
            Self::Info => (IconName::Info, theme.info),
            Self::Success => (IconName::CircleCheck, theme.success),
            Self::Warning => (IconName::TriangleAlert, theme.warning),
            Self::Error => (IconName::CircleX, theme.danger),
        }
    }
}

/// The least a [`Notice`]'s text takes beside its buttons, 320 pixels: with
/// less room, as on a phone, they go under it.
const NOTICE_TEXT_LEAST: Rems = Rems(20.);

/// How much of its color a notice's background has.
pub(crate) const NOTICE_FILL: f32 = 0.08;

/// The box every notice stands in, tinted in `color`, which `says` what it
/// holds.
fn notice_box(
    id: impl Into<ElementId>,
    color: Hsla,
    says: SharedString,
    cx: &App,
) -> Stateful<Div> {
    h_flex()
        .id(id)
        // GPUI keeps an element with no role out of the accessibility tree.
        .role(Role::Alert)
        .aria_label(says)
        .w_full()
        .min_w_0()
        .gap(space::SIBLING)
        .px_3()
        .py_2()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(color.opacity(0.35))
        .bg(color.opacity(NOTICE_FILL))
        .text_sm()
        // Also in a placeholder, which centers its text.
        .text_left()
}

/// What the user should know, with the ways on at its right edge. Only the
/// icon, the title and the box have the color of its tone. Kit's Alert takes
/// no buttons.
#[derive(IntoElement)]
pub(crate) struct Notice {
    id: ElementId,
    tone: Tone,
    title: Option<SharedString>,
    text: SharedString,
    bold: Vec<Range<usize>>,
    trouble: Option<AnyElement>,
    ways: Vec<AnyElement>,
    close: Option<Button>,
}

impl Notice {
    pub(crate) fn new(id: impl Into<ElementId>, tone: Tone, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            tone,
            title: None,
            text: text.into(),
            bold: Vec::new(),
            trouble: None,
            ways: Vec::new(),
            close: None,
        }
    }

    pub(crate) fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Sets the text's `ranges`, in bytes, in bold.
    pub(crate) fn bold(mut self, ranges: Vec<Range<usize>>) -> Self {
        self.bold = ranges;
        self
    }

    /// Puts `line` under the text: why a way on didn't work.
    pub(crate) fn trouble(mut self, line: impl IntoElement) -> Self {
        self.trouble = Some(line.into_any_element());
        self
    }

    /// Adds `buttons`, which stand under the text where there is no room
    /// beside it.
    pub(crate) fn ways(mut self, buttons: impl IntoIterator<Item = impl IntoElement>) -> Self {
        let buttons = buttons.into_iter().map(IntoElement::into_any_element);
        self.ways.extend(buttons);
        self
    }

    /// Lets the user close it with `button`, which this makes a cross.
    pub(crate) fn close(mut self, button: Button) -> Self {
        self.close = Some(button);
        self
    }
}

/// Diagnostic text can be long. Keep it off the notice, in a scrolling popover.
pub(crate) fn details(place: &str, output: SharedString) -> impl IntoElement {
    let id = |part: &str| SharedString::from(format!("{place}-{part}"));
    let printed = id("printed");
    Popover::new(id("details"))
        .trigger(
            Button::new(id("output"))
                .outline()
                .with_size(TOOL)
                .label("Details"),
        )
        .content(move |_, window, cx| {
            diagnostic_output(printed.clone(), output.clone(), window, cx)
        })
}

fn diagnostic_output(
    id: SharedString,
    output: SharedString,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let room = window.viewport_size();
    let tallest = rems(14.)
        .to_pixels(window.rem_size())
        .min(room.height * 0.5);
    div()
        .id(id)
        .test_support()
        .role(Role::Label)
        .aria_label(output.clone())
        .w(rems(28.))
        .max_w(room.width * 0.85)
        .font_family(cx.theme().mono_font_family.clone())
        .text_xs()
        .child(v_flex().max_h(tallest).child(output).overflow_y_scrollbar())
}

impl RenderOnce for Notice {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (icon, color) = self.tone.mark(cx);
        let says = match &self.title {
            Some(title) => format!("{title}: {}", self.text).into(),
            None => self.text.clone(),
        };
        let bold = HighlightStyle {
            font_weight: Some(FontWeight::SEMIBOLD),
            ..HighlightStyle::default()
        };
        let bold = self.bold.into_iter().map(|range| (range, bold));
        let title = self
            .title
            .map(|title| div().font_semibold().text_color(color).child(title));
        let said = v_flex()
            .flex_1()
            .min_w_0()
            .children(title)
            .child(StyledText::new(self.text).with_highlights(bold))
            .children(self.trouble);
        let said = h_flex()
            .flex_grow_1()
            .flex_basis(NOTICE_TEXT_LEAST)
            .min_w_0()
            .items_start()
            .gap(space::SIBLING)
            // As tall as the first line, to stay beside it.
            .child(
                h_flex()
                    .h(ROW_LINE)
                    .flex_shrink_0()
                    .child(Icon::new(icon).small().text_color(color)),
            )
            .child(said);
        let ways = (!self.ways.is_empty()).then(|| {
            h_flex()
                .ml_auto()
                .min_w_0()
                .flex_wrap()
                .justify_end()
                .gap(space::SIBLING)
                .children(self.ways)
        });
        // Beside the text, whatever goes under it.
        let said = said.children(self.close.map(cross));
        notice_box(self.id, color, says, cx)
            .test_support()
            .flex_wrap()
            .child(said)
            .children(ways)
    }
}

/// A notice on one line, in the color of its `mark`: what it `says`,
/// drawn as `text`, an action, and `close`, which this makes a cross, if it
/// can be closed.
pub(crate) fn notice_row(
    id: impl Into<ElementId>,
    (icon, color): (IconName, Hsla),
    says: SharedString,
    text: impl IntoElement,
    action: Option<impl IntoElement>,
    close: Option<Button>,
    cx: &App,
) -> impl Styled + IntoElement {
    notice_box(id, color, says, cx)
        .test_support()
        .child(Icon::new(icon).small().flex_shrink_0().text_color(color))
        .child(div().flex_1().min_w_0().child(text))
        .children(action)
        .children(close.map(cross))
}

/// `button` as the cross that closes a notice.
fn cross(button: Button) -> Button {
    button
        .ghost()
        .xsmall()
        .icon(IconName::X)
        .accessibility_label("Close")
}

/// The line under a field saying why what it holds won't do, in the
/// danger color, as element `id`, which assistive technology and UI tests
/// read `text` from: a settings dialog's field, a secret's box, the New
/// session page's machine. A long one wraps.
pub(crate) fn problem_line(
    id: impl Into<ElementId>,
    text: SharedString,
    cx: &App,
) -> impl IntoElement {
    h_flex()
        .id(id)
        .test_support()
        .aria_label(text.clone())
        .items_start()
        .gap(space::PART)
        .text_xs()
        .text_color(cx.theme().danger)
        // 12 px in the first line's 16: centred on it.
        .child(
            Icon::new(IconName::CircleAlert)
                .xsmall()
                .flex_shrink_0()
                .mt_0p5(),
        )
        .child(div().min_w_0().child(text))
}

/// The line `text`, which a person runs in a terminal, with the button `id`
/// that copies it. A long one wraps.
pub(crate) fn command_line(
    id: &'static str,
    text: impl Into<SharedString>,
    cx: &App,
) -> impl IntoElement {
    let text = text.into();
    let theme = cx.theme();
    h_flex()
        .gap_1()
        .px_2()
        .py_1()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .font_family(theme.mono_font_family.clone())
                .child(text.clone()),
        )
        .child(Clipboard::new(id).label("Copy").value(text))
}

/// Digits of one width, so a time that ticks doesn't twitch.
pub(crate) fn tabular() -> FontFeatures {
    FontFeatures::new([(FontFeatureTag::expect_valid(*b"tnum"), 1)])
}

/// Some themes tint secondary buttons with translucent colors. Blend them
/// over the popover, not the text scrolling beneath the button.
pub(crate) fn floating_button(id: &'static str, cx: &App) -> Button {
    let theme = cx.theme();
    let surface = theme.background.blend(theme.popover);
    Button::new(id)
        .custom(
            ButtonCustomVariant::new(cx)
                .hover(surface.blend(theme.button_secondary_hover))
                .active(surface.blend(theme.button_secondary_active)),
        )
        .rounded(theme.radius_full())
        .border_1()
        .border_color(theme.border)
        .bg(surface)
        .shadow(theme.shadow_tokens().sm)
}

/// What a clickable that isn't a button (a chip in a line, a placeholder
/// to retry) fades to under the pointer: enough to see it answers, while
/// its text still reads at full contrast's 80%.
pub(crate) const HOVER_OPACITY: f32 = 0.8;

/// How wide a box is that `text` sizes, on one line in the UI font at
/// `size`. Measured, not a constant: the font is the user's choice.
pub(crate) fn text_width(text: &str, size: Rems, window: &Window) -> Pixels {
    let run = window.text_style().to_run(text.len());
    runs_width(text, &[run], size, window)
}

/// [`text_width`] of `text` in more than one font.
pub(crate) fn runs_width(text: &str, runs: &[TextRun], size: Rems, window: &Window) -> Pixels {
    let text = SharedString::from(text.replace('\n', " "));
    let size = size.to_pixels(window.rem_size());
    let line = window.text_system().shape_line(text, size, runs, None);
    whole_device_pixels(line.width.ceil(), window)
}

/// `width` up to a whole device pixel, as GPUI sizes a box by its text. It
/// rounds a width it is given to the nearest one, at 125% often down: text
/// measured for that box is then cut, or its row wraps.
pub(crate) fn whole_device_pixels(width: Pixels, window: &Window) -> Pixels {
    let scale = window.scale_factor();
    (width * scale).ceil() / scale
}

/// What a control that takes no change fades to, where Kit's disabled
/// state only stops clicks: half, the alpha Kit gives a disabled outline
/// button's, radio's or switch's colors (gpui-component 1.1.0's
/// `button/button.rs` `disabled`, `radio.rs`, `switch.rs`).
pub(crate) const DISABLED_OPACITY: f32 = 0.5;

/// A pill: a tag, chip or mark that names something in a line (a
/// machine, a pull request and its state, a filter, a status). Every pill
/// has one height, corner, text size, padding, gap and icon size, whether
/// it is Kit's `Tag` or a `Button` that opens what it names; its variant
/// (filled or outlined, its color) says the rest. [`Pill::pill`] applies it.
pub(crate) mod pill {
    use gpui_kit::component::Size;
    use gpui_kit::Rems;

    /// 20 px: Kit's xsmall control, so a pill that is a button and one that
    /// is a tag stand as tall.
    pub(crate) const HEIGHT: Rems = Rems(1.25);
    /// 12 px, Kit's `text_xs`: the text of the rows and strips pills ride.
    pub(crate) const TEXT: Rems = Rems(0.75);
    /// 6 px, Kit's small `Tag`'s.
    pub(crate) const PAD_X: Rems = Rems(0.375);
    /// Between a pill's icon, mark and text.
    pub(crate) const GAP: Rems = super::space::PART;
    /// 12 px.
    pub(crate) const ICON: Size = Size::XSmall;
    /// 2 px: the end of a pill that holds a badge or a remover rather than
    /// text, as close as a remover's glyph sits to its own frame (12 px in
    /// 16 px).
    pub(crate) const INSET: Rems = Rems(0.125);
    /// 16 px: a remover inside a pill, [`INSET`] from its ends.
    pub(crate) const REMOVER: Rems = Rems(HEIGHT.0 - 2. * INSET.0);
}

/// Gives an element the [`pill`] shape, with the theme's corner, as Kit's
/// buttons have. On a Kit `Button`, which must be `xsmall`, only the
/// height, padding and corner reach it: the button sets its content's text
/// size, gap and icon size by its `Size`, which for xsmall are the pill's.
pub(crate) trait Pill: Styled + Sized {
    fn pill(self, theme: &Theme) -> Self {
        self.h(pill::HEIGHT)
            .px(pill::PAD_X)
            .py_0()
            .gap(pill::GAP)
            .text_size(pill::TEXT)
            .rounded(theme.radius)
    }
}

impl<E: Styled> Pill for E {}

/// The line that icons in a row centre on, for text of one size beside
/// them: [`OnIconLine::on_icon_line`] raises the text so its capitals, not
/// its line box, centre on it.
///
/// GPUI centres a line by the font's ascent and descent, and Linux's
/// default UI font, Noto Sans, has room for accents above (ascent 1.069 em,
/// descent 0.293 em, cap height 0.714 em), which sets capitals 0.031 em
/// below the line's centre: 0.5 px in 16 px text, where an icon's glyph
/// sits on the centre. The capitals, not the lowercase, are the mark: a
/// title such as "Rho" centred by its lowercase sat 1.5 px high. The lift
/// comes from the UI font in use, so another font gets its own.
#[derive(Clone, Copy, Debug)]
pub(crate) struct IconLine {
    size: Rems,
    lift: Pixels,
}

impl IconLine {
    /// The line for text `size` rems tall, as `text_xs` is 0.75:
    /// [`OnIconLine::on_icon_line`] gives the text that size too, so the two
    /// can't part. A font that names no cap height stays put.
    pub(crate) fn of(size: Rems, window: &Window, cx: &App) -> Self {
        let text = window.text_system();
        let id = text.resolve_font(&font(cx.theme().font_family.clone()));
        let px = size.to_pixels(window.rem_size());
        let cap_height = text.cap_height(id, px);
        // How far the middle of the capitals sits below the line box's. The
        // descent is negative on every platform GPUI draws on.
        let lift = if cap_height > Pixels::ZERO {
            (text.ascent(id, px) - text.descent(id, px).abs() - cap_height) / 2.
        } else {
            Pixels::ZERO
        };
        Self { size, lift }
    }
}

/// Text that shares a row with icons; see [`IconLine`].
pub(crate) trait OnIconLine: Styled + Sized {
    /// Sets this text at `line`'s size and raises it onto the line. Its
    /// box moves, hit area and all; its siblings don't.
    fn on_icon_line(self, line: IconLine) -> Self {
        self.text_size(line.size).relative().top(-line.lift)
    }
}

impl<E: Styled> OnIconLine for E {}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui_kit::prelude::*;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{px, rems, size, Context, HeadlessAppContext};

    use super::*;

    const TEXT: &str = "Write the lexer, then port the parser to it and run its tests";

    /// Each start of [`TEXT`], in a box it sizes and in one as wide as
    /// [`text_width`] says.
    struct Page;

    impl Render for Page {
        fn render(&mut self, window: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
            v_flex()
                .items_start()
                .children((1..=TEXT.len()).flat_map(|end| {
                    let text = &TEXT[..end];
                    let line = |of| {
                        div()
                            .id((of, end))
                            .test_support()
                            .text_size(rems(1.))
                            .whitespace_nowrap()
                            .child(text)
                    };
                    [
                        line("sized"),
                        line("set").w(text_width(text, rems(1.), window)),
                    ]
                }))
        }
    }

    /// GPUI rounds a width it is given to the nearest device pixel, so at a
    /// display scale such as Windows' 125% a box could end up narrower than
    /// the text it was measured for, which was then cut.
    #[test]
    #[expect(clippy::disallowed_methods, reason = "the test sizes its window")]
    fn a_box_as_wide_as_its_text_holds_it_at_every_display_scale() {
        let mut cx = HeadlessAppContext::with_platform(
            crate::ui_tests::text_system(),
            Arc::new(crate::Assets),
            crate::ui_tests::headless_renderer,
        );
        cx.update(gpui_kit::init);
        let window = cx
            .open_window(size(px(800.), px(600.)), |_, cx| cx.new(|_| Page))
            .expect("open a window")
            .into();
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            cx.simulate_window_scale_factor_change(window, scale);
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                for end in 1..=TEXT.len() {
                    let width = |of: &'static str| window.find((of, end)).bounds().size.width;
                    assert!(
                        width("set") >= width("sized"),
                        "{:?} is cut at {scale}",
                        &TEXT[..end]
                    );
                }
            })
            .expect("the window is open");
        }
    }
}
