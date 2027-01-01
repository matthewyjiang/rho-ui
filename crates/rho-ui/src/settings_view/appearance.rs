//! The active theme rendered with the live UI and code fonts beside its controls.

use gpui_kit::component::{
    button::Button,
    h_flex,
    setting::{RenderOptions, SettingItem},
    v_flex, ActiveTheme as _, Icon, Sizable as _, Size, ThemeMode,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rems, App, Div, Hsla, IntoElement, ParentElement as _, SharedString, Styled as _,
};

use super::theme_picker;
use crate::design::space;
use crate::{
    settings::{update, Appearance, Settings},
    themes::{default_name, Look, Themes},
    window_fit::Room,
};
use gpui_kit::assets::IconName as Lucide;

/// The live session and its controls. The page's reset puts back the
/// default mode and rho-ui's own themes.
pub(super) fn theme_item(cx: &App) -> SettingItem {
    let settings = cx.global::<Settings>();
    let themes = cx.global::<Themes>();
    SettingItem::render(controls)
        .keywords([
            "theme",
            "dark_theme",
            "light_theme",
            "mode",
            "dark",
            "light",
            "system",
            "colors",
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

fn controls(
    options: &RenderOptions,
    window: &mut gpui_kit::Window,
    cx: &mut App,
) -> impl IntoElement {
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
            .child(div().flex_1().min_w_0().child(theme_button(
                mode,
                offered.name().clone(),
                options.size(),
            )))
    };
    let stacked = Room::of(window) == Room::Page;
    let choices = v_flex()
        .gap_3()
        .map(|this| {
            if stacked {
                this.w_full()
            } else {
                this.w(rems(super::CONTROL_REMS))
            }
        })
        .min_w_0()
        .child(modes)
        .child(control(ThemeMode::Light, Lucide::Sun))
        .child(control(ThemeMode::Dark, Lucide::Moon));
    if stacked {
        v_flex()
            .w_full()
            .gap_4()
            .child(div().w_full().child(session(cx)))
            .child(choices)
    } else {
        h_flex().w_full().gap_4().child(session(cx)).child(choices)
    }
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
