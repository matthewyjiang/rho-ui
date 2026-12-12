//! The active theme rendered with the live UI and code fonts beside its controls.

use gpui_kit::component::{
    button::Button, h_flex, setting::SettingItem, v_flex, ActiveTheme as _, Icon, Sizable as _,
    Size, ThemeMode,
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
use gpui_kit::assets::IconName as Lucide;

pub(super) const THUMB_ASPECT: f32 = 1.6;
/// The thumbnail's corner radius; panes along its edge round their outer
/// corners to this less its 1 px border, since GPUI clips children to a
/// rectangle, not the curve.
const THUMB_RADIUS_PX: f32 = 6.;

/// The live session and its controls. The page's reset puts back the
/// default mode and rho-ui's own themes.
pub(super) fn theme_item(cx: &App) -> SettingItem {
    let settings = cx.global::<Settings>();
    let themes = cx.global::<Themes>();
    SettingItem::render(|options, window, cx| controls(options.size(), window, cx))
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

fn controls(size: Size, window: &mut gpui_kit::Window, cx: &mut App) -> impl IntoElement {
    let current = cx.global::<Settings>().appearance;
    let modes = crate::segmented::group(
        "appearance",
        "Color mode",
        [Appearance::System, Appearance::Light, Appearance::Dark].map(|mode| {
            crate::segmented::item(
                format!("appearance-{}", mode.name()),
                mode.label(),
                (mode, current),
                Some(
                    move |_: &gpui_kit::ClickEvent, _: &mut gpui_kit::Window, cx: &mut App| {
                        update(cx, |settings| settings.appearance = mode);
                    },
                ),
                window,
                cx,
            )
            .flex_1()
        }),
    )
    .w_full();
    let settings = cx.global::<Settings>();
    let themes = cx.global::<Themes>();
    let control = |mode: ThemeMode, icon| {
        let offered = themes.chosen(settings, mode);
        h_flex()
            .gap(space::SIBLING)
            .child(
                Icon::new(icon)
                    .small()
                    .text_color(cx.theme().muted_foreground),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(theme_button(mode, offered.name().clone(), size)),
            )
    };
    let choices = v_flex()
        .gap_3()
        .w(rems(super::CONTROL_REMS))
        .min_w_0()
        .child(modes)
        .child(control(ThemeMode::Light, Lucide::Sun))
        .child(control(ThemeMode::Dark, Lucide::Moon));
    h_flex().w_full().gap_4().child(session(cx)).child(choices)
}

fn session(cx: &App) -> Div {
    let theme = cx.theme();
    let syntax = &theme.highlight_theme.style.syntax;
    let token = |key: &str| {
        syntax
            .style(key)
            .and_then(|style| style.color)
            .unwrap_or(theme.foreground)
    };
    let line = |mark: &'static str, color: Hsla, value: &'static str| {
        h_flex()
            .px_2()
            .py_0p5()
            .bg(color.opacity(0.12))
            .child(div().w_4().text_color(color).child(mark))
            .child(div().text_color(token("keyword")).child("let "))
            .child("msg = ")
            .child(div().text_color(token("string")).child(value))
            .child(";")
    };
    v_flex()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .gap(space::SIBLING)
        .p_3()
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .text_sm()
        .child(
            h_flex().justify_end().child(
                div()
                    .bg(theme.secondary)
                    .rounded(theme.radius_lg)
                    .px_3()
                    .py_1()
                    .child("Shorten the greeting"),
            ),
        )
        .child(
            h_flex()
                .gap(space::PART)
                .child(
                    Icon::new(Lucide::FileCode)
                        .small()
                        .text_color(theme.muted_foreground),
                )
                .child("main.rs")
                .child(div().flex_1())
                .child(div().text_color(theme.success).child("+1"))
                .child(div().text_color(theme.danger).child("−1")),
        )
        .child(
            v_flex()
                .font_family(theme.mono_font_family.clone())
                .text_sm()
                .whitespace_nowrap()
                .overflow_hidden()
                .child(line("−", theme.red, "\"Hello!\""))
                .child(line("+", theme.green, "\"Hi!\"")),
        )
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
