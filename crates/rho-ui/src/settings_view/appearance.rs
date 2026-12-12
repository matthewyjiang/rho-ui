//! The Appearance page's theme item: a column for each mode, System, Light
//! and Dark, each a tile with a thumbnail of rho-ui in the theme it shows.
//! A click on a tile picks the mode; the theme's button under Light or
//! Dark opens the theme palette for that mode ([`super::theme_picker`]).

use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    setting::SettingItem,
    v_flex, ActiveTheme as _, Selectable as _, Sizable as _, Size, StyleSized as _, ThemeMode,
};
use gpui_kit::{
    div, px, relative, rems, App, Div, Hsla, IntoElement, ParentElement as _, SharedString,
    Styled as _,
};

use super::theme_picker;
use crate::design::space;
use crate::{
    settings::{update, Appearance, Settings},
    themes::{default_name, Look, Themes},
};

/// The widest a tile gets, 16:10 like a window: three side by side, 33 rems
/// with their gaps, fit the narrowest settings dialog's page (52 rems, less
/// the 12 of the page list and the padding). A narrower page shrinks them
/// all alike.
const THUMB_WIDTH_REMS: f32 = 10.;
pub(super) const THUMB_ASPECT: f32 = 1.6;
/// The thumbnail's corner radius; panes along its edge round their outer
/// corners to this less its 1 px border, since GPUI clips children to a
/// rectangle, not the curve.
const THUMB_RADIUS_PX: f32 = 6.;

/// The theme item: the three columns. The page's reset puts back the
/// default mode and rho-ui's own themes.
pub(super) fn theme_item(cx: &App) -> SettingItem {
    let settings = cx.global::<Settings>();
    let themes = cx.global::<Themes>();
    SettingItem::render(|options, _, cx| tiles(options.size(), cx))
        .keywords([
            "theme",
            "mode",
            "dark",
            "light",
            "system",
            "colors",
            "appearance",
            themes.chosen(settings, ThemeMode::Light).name(),
            themes.chosen(settings, ThemeMode::Dark).name(),
        ])
        .on_reset(
            |cx| {
                let settings = cx.global::<Settings>();
                let themes = cx.global::<Themes>();
                let changed = |mode| themes.chosen(settings, mode).name() != default_name(mode);
                settings.appearance != Settings::default().appearance
                    || changed(ThemeMode::Light)
                    || changed(ThemeMode::Dark)
            },
            |_, cx| {
                update(cx, |settings| {
                    let default = Settings::default();
                    settings.appearance = default.appearance;
                    settings.light_theme = default.light_theme;
                    settings.dark_theme = default.dark_theme;
                });
            },
        )
}

/// Three equal columns across the row, each a tile over its mode's name
/// and a detail line of one height, so tiles and captions line up. The
/// theme buttons take the page's `size`, as its selects do.
fn tiles(size: Size, cx: &App) -> impl IntoElement {
    let settings = cx.global::<Settings>();
    let themes = cx.global::<Themes>();
    let light = themes.chosen(settings, ThemeMode::Light);
    let dark = themes.chosen(settings, ThemeMode::Dark);
    let current = settings.appearance;
    // System has no theme button: an empty line of the buttons' height
    // keeps the columns lined up. Kit's `input_h` is the height a Button of
    // `size` shares (Medium `h_8`, Small `h_6`).
    let system = div().input_h(size);
    h_flex()
        .w_full()
        .gap_3()
        .child(column(
            Appearance::System,
            current,
            split(light.look, dark.look),
            system,
            cx,
        ))
        .child(column(
            Appearance::Light,
            current,
            thumbnail(light.look),
            theme_button(ThemeMode::Light, light.name().clone(), size),
            cx,
        ))
        .child(column(
            Appearance::Dark,
            current,
            thumbnail(dark.look),
            theme_button(ThemeMode::Dark, dark.name().clone(), size),
            cx,
        ))
}

/// `choice`'s column: its tile, `picture` in a frame drawn while `choice`
/// is `current`, then its name and `detail`, centered.
fn column(
    choice: Appearance,
    current: Appearance,
    picture: Div,
    detail: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    let picked = choice == current;
    let theme = cx.theme();
    let frame = if picked {
        theme.ring
    } else {
        theme.transparent
    };
    let body = v_flex()
        .w_full()
        .max_w(rems(THUMB_WIDTH_REMS))
        .items_center()
        .gap(space::PART)
        .child(
            Button::new(SharedString::from(format!("appearance-{}", choice.name())))
                .ghost()
                .accessibility_label(choice.label())
                .selected(picked)
                .toggled(picked)
                .w_full()
                .h_auto()
                .p_0p5()
                .border_2()
                .border_color(frame)
                .rounded(theme.radius_lg)
                .on_click(move |_, _, cx| update(cx, |settings| settings.appearance = choice))
                .child(div().w_full().aspect_ratio(THUMB_ASPECT).child(picture)),
        )
        .child(div().text_sm().child(choice.label()))
        .child(detail);
    v_flex().flex_1().min_w_0().items_center().child(body)
}

/// The button naming `mode`'s theme, `name`, which opens the palette: a
/// select at the page's `size`, as wide as the column, its name cut short with a
/// tooltip when it doesn't fit.
fn theme_button(mode: ThemeMode, name: SharedString, size: Size) -> Button {
    let id = Appearance::from(mode).name();
    Button::new(SharedString::from(format!("change-{id}-theme")))
        .outline()
        .with_size(size)
        .w_full()
        .accessibility_label(format!("{} theme: {name}", Appearance::from(mode).label()))
        .label(name.clone())
        .dropdown_caret(true)
        .tooltip(name)
        .on_click(move |_, window, cx| theme_picker::open(mode, window, cx))
}

/// The System tile's picture: the light theme's thumbnail, with the dark
/// one's right half over it.
fn split(light: Look, dark: Look) -> Div {
    // Raw GPUI here and below: a picture of the app, not controls.
    div().relative().size_full().child(thumbnail(light)).child(
        div()
            .absolute()
            .top_0()
            .left(relative(0.5))
            .w(relative(0.5))
            .h_full()
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(relative(-1.))
                    .w(relative(2.))
                    .h_full()
                    .child(thumbnail(dark)),
            ),
    )
}

/// rho-ui drawn small in `look`'s colors: the sidebar with a session
/// picked, a turn with a code block in the syntax colors, the composer,
/// and a diff.
#[expect(
    clippy::disallowed_methods,
    reason = "a theme thumbnail is a miniature picture of the app, drawn on a fixed pixel grid"
)]
pub(super) fn thumbnail(look: Look) -> Div {
    h_flex()
        .size_full()
        .overflow_hidden()
        .rounded(px(THUMB_RADIUS_PX))
        .border_1()
        .border_color(look.border)
        .bg(look.background)
        .child(sidebar(look))
        .child(turn(look))
        .child(diff(look))
}

/// A line of text, `width` of its row.
#[expect(
    clippy::disallowed_methods,
    reason = "a theme thumbnail is a miniature picture of the app, drawn on a fixed pixel grid"
)]
fn line(color: Hsla, width: f32) -> Div {
    div().h(px(3.)).w(relative(width)).rounded(px(2.)).bg(color)
}

fn text(look: Look) -> Hsla {
    look.foreground.opacity(0.8)
}

fn muted(look: Look) -> Hsla {
    look.muted.opacity(0.65)
}

#[expect(
    clippy::disallowed_methods,
    reason = "a theme thumbnail is a miniature picture of the app, drawn on a fixed pixel grid"
)]
fn sidebar(look: Look) -> Div {
    let row = |child: Div| div().p(px(3.)).child(child);
    v_flex()
        .w(relative(0.24))
        .h_full()
        .p(px(6.))
        .gap(px(5.))
        .bg(look.sidebar)
        .rounded_tl(px(THUMB_RADIUS_PX - 1.))
        .rounded_bl(px(THUMB_RADIUS_PX - 1.))
        .border_r_1()
        .border_color(look.border)
        .child(line(text(look), 0.55))
        .child(
            div()
                .h(px(7.))
                .rounded(px(4.))
                .border_1()
                .border_color(look.border),
        )
        .child(
            row(line(text(look), 0.8))
                .rounded(px(3.))
                .bg(look.secondary),
        )
        .child(row(line(muted(look), 0.6)))
        .child(row(line(muted(look), 0.7)))
}

/// A turn: the prompt, the reply's text and code, and the composer.
#[expect(
    clippy::disallowed_methods,
    reason = "a theme thumbnail is a miniature picture of the app, drawn on a fixed pixel grid"
)]
fn turn(look: Look) -> Div {
    let code = |parts: &[(Hsla, f32)]| {
        h_flex()
            .gap(px(3.))
            .children(parts.iter().map(|&(color, width)| line(color, width)))
    };
    let muted = muted(look);
    let send = div()
        .absolute()
        .right(px(2.))
        .top(px(2.))
        .size(px(7.))
        .rounded_full()
        .bg(look.primary);
    let composer = div()
        .flex_none()
        .h(px(13.))
        .relative()
        .rounded(px(5.))
        .border_1()
        .border_color(look.border)
        .bg(look.secondary)
        .child(send);
    let prompt = div()
        .w(relative(0.46))
        .h(px(9.))
        .rounded(px(5.))
        .bg(look.secondary);
    v_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .p(px(7.))
        .gap(px(5.))
        // A small tile cuts the reply short, keeping the composer.
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .gap(px(5.))
                .child(h_flex().justify_end().child(prompt))
                .child(line(text(look), 0.85))
                .child(line(text(look), 0.6))
                .child(
                    v_flex()
                        .p(px(5.))
                        .gap(px(4.))
                        .rounded(px(3.))
                        .bg(look.secondary.opacity(0.75))
                        .child(code(&[
                            (look.keyword, 0.14),
                            (look.function, 0.28),
                            (muted, 0.1),
                        ]))
                        .child(code(&[
                            (muted, 0.08),
                            (look.keyword, 0.1),
                            (look.string, 0.38),
                        ]))
                        .child(code(&[(look.comment, 0.46)])),
                ),
        )
        .child(composer)
}

#[expect(
    clippy::disallowed_methods,
    reason = "a theme thumbnail is a miniature picture of the app, drawn on a fixed pixel grid"
)]
fn diff(look: Look) -> Div {
    let diff_line = |color: Hsla| div().h(px(6.)).rounded(px(1.)).bg(color);
    let context = look.muted.opacity(0.18);
    let (added, removed) = (look.green.opacity(0.4), look.red.opacity(0.4));
    v_flex()
        .w(relative(0.3))
        .h_full()
        .p(px(6.))
        .gap(px(4.))
        .border_l_1()
        .border_color(look.border)
        .child(line(muted(look), 0.6))
        .children([context, added, added, removed, context, added].map(diff_line))
}

/// A swatch's size.
const SWATCH_PX: f32 = 10.;
/// The swatches' gap.
const SWATCH_GAP_PX: f32 = 2.;
/// The width of [`swatches`]: four, with three gaps.
pub(super) const SWATCHES_PX: f32 = 4. * SWATCH_PX + 3. * SWATCH_GAP_PX;

/// Swatches of `look`'s background, accent and two syntax colors.
#[expect(
    clippy::disallowed_methods,
    reason = "a theme thumbnail is a miniature picture of the app, drawn on a fixed pixel grid"
)]
pub(super) fn swatches(look: Look) -> Div {
    // Raw GPUI: Kit has no color swatch for a row.
    let swatch = |color| {
        div()
            .size(px(SWATCH_PX))
            .rounded_full()
            .border_1()
            .border_color(look.border)
            .bg(color)
    };
    h_flex()
        .gap(px(SWATCH_GAP_PX))
        .flex_none()
        .children([look.background, look.primary, look.keyword, look.string].map(swatch))
}
