//! The Appearance page's theme item: a tile for each mode, System, Light
//! and Dark, each a thumbnail of rho-ui in the theme it shows. A click on a
//! tile picks the mode; "Change…" under Light or Dark opens the theme
//! palette for that mode ([`super::theme_picker`]).

use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    setting::SettingItem,
    v_flex, ActiveTheme as _, Selectable as _, Sizable as _, ThemeMode,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, relative, rems, AnyElement, App, Div, Hsla, IntoElement, ParentElement as _,
    SharedString, Styled as _,
};

use super::theme_picker;
use crate::{
    settings::{update, Appearance, Settings},
    themes::{default_name, Look, Themes},
};

/// A thumbnail's size, 16:10 like a window: three tiles side by side, 33
/// rems with their frames and gaps, fit the narrowest settings dialog's
/// page (52 rems, less the 12 of the page list and the padding).
const THUMB_WIDTH_REMS: f32 = 10.;
const THUMB_HEIGHT_REMS: f32 = 6.25;

/// The theme item: the three tiles. The page's reset puts back the default
/// mode and rho-ui's own themes.
pub(super) fn theme_item() -> SettingItem {
    SettingItem::render(|_, _, cx| tiles(cx))
        .keywords(["theme", "mode", "dark", "light", "system", "colors"])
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

fn tiles(cx: &App) -> impl IntoElement {
    let settings = cx.global::<Settings>();
    let themes = cx.global::<Themes>();
    let light = themes.chosen(settings, ThemeMode::Light);
    let dark = themes.chosen(settings, ThemeMode::Dark);
    let current = settings.appearance;
    let system = split(light.look, dark.look);
    h_flex()
        .gap_3()
        .items_start()
        .child(tile(
            Appearance::System,
            current,
            system,
            "Your desktop's".into(),
            cx,
        ))
        .child(tile(
            Appearance::Light,
            current,
            thumbnail(light.look).into_any_element(),
            light.name().clone(),
            cx,
        ))
        .child(tile(
            Appearance::Dark,
            current,
            thumbnail(dark.look).into_any_element(),
            dark.name().clone(),
            cx,
        ))
}

/// `choice`'s tile: `picture`, framed while `choice` is `current`, and a
/// caption with the theme's name, `caption`.
fn tile(
    choice: Appearance,
    current: Appearance,
    picture: AnyElement,
    caption: SharedString,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let frame = if choice == current {
        theme.ring
    } else {
        theme.transparent
    };
    let change = choice.fixed();
    v_flex()
        .gap_1p5()
        .child(
            Button::new(SharedString::from(format!("appearance-{}", choice.name())))
                .ghost()
                .selected(choice == current)
                .toggled(choice == current)
                .h_auto()
                .p(px(2.))
                .border_2()
                .border_color(frame)
                .rounded(theme.radius_lg)
                .on_click(move |_, _, cx| update(cx, |settings| settings.appearance = choice))
                .child(picture),
        )
        .child(
            h_flex()
                .w(rems(THUMB_WIDTH_REMS))
                .gap_1p5()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_sm().child(choice.label()))
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(caption),
                        ),
                )
                .when_some(change, |row, mode| {
                    row.child(
                        Button::new(SharedString::from(format!(
                            "change-{}-theme",
                            choice.name()
                        )))
                        .outline()
                        .xsmall()
                        .label("Change…")
                        .on_click(move |_, window, cx| theme_picker::open(mode, window, cx)),
                    )
                }),
        )
}

/// The System tile's picture: the light theme's thumbnail, with the dark
/// one's right half over it.
fn split(light: Look, dark: Look) -> AnyElement {
    let half = rems(THUMB_WIDTH_REMS / 2.);
    div()
        .relative()
        .child(thumbnail(light))
        .child(
            div()
                .absolute()
                .top_0()
                .left(half)
                .w(half)
                .h_full()
                .overflow_hidden()
                .child(div().absolute().top_0().left(-half).child(thumbnail(dark))),
        )
        .into_any_element()
}

/// rho-ui drawn small in `look`'s colors: the sidebar with a session
/// picked, a turn with a code block in the syntax colors, the composer,
/// and a diff.
fn thumbnail(look: Look) -> Div {
    // Raw GPUI here and below: a picture of the app, not controls.
    h_flex()
        .w(rems(THUMB_WIDTH_REMS))
        .h(rems(THUMB_HEIGHT_REMS))
        .overflow_hidden()
        .rounded(px(6.))
        .border_1()
        .border_color(look.border)
        .bg(look.background)
        .child(sidebar(look))
        .child(turn(look))
        .child(diff(look))
}

/// A line of text, `width` of its row.
fn line(color: Hsla, width: f32) -> Div {
    div().h(px(3.)).w(relative(width)).rounded(px(2.)).bg(color)
}

fn text(look: Look) -> Hsla {
    look.foreground.opacity(0.8)
}

fn muted(look: Look) -> Hsla {
    look.muted.opacity(0.65)
}

fn sidebar(look: Look) -> Div {
    let row = |child: Div| div().p(px(3.)).child(child);
    v_flex()
        .w(relative(0.24))
        .h_full()
        .p(px(6.))
        .gap(px(5.))
        .bg(look.sidebar)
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
        .mt_auto()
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
        )
        .child(composer)
}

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
