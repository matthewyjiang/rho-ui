use super::{Choice, Paint, apply, group};
use crate::design::{BODY, Icon, SMALL, icon, ink, quiet};
use nsh_base::{button, theme};
use nsh_core::{platform::Appearance, prelude::*};

impl Paint {
    fn role(&self, name: &str) -> nsh_core::Hsla {
        let value = self
            .colors
            .get(name)
            .unwrap_or(&self.colors["syntax"][name]["color"]);
        nsh_core::Hsla::parse_hex(value.as_str().expect("preview color")).unwrap()
    }
}
pub(crate) fn row(open: impl Fn() + Copy + 'static) -> impl IntoElement {
    let pair = use_context::<Signal<Choice>>().unwrap();
    button()
        .test_id("theme")
        .accessibility_label("Theme")
        .flex_row()
        .items_center()
        .mb_3()
        .gap_2()
        .min_h(px(48.))
        .active(|s| s.opacity(0.65))
        .on_press(open)
        .child(text("Theme").flex_1().text_color(ink).text_size(BODY))
        .child(
            text(move || pair.get().paint(dark()).name.clone())
                .text_size(BODY)
                .text_color(quiet),
        )
        .child(icon(Icon::Folded, 18., quiet))
}
pub(crate) fn page() -> impl IntoElement {
    let pair = use_context::<Signal<Choice>>().unwrap();
    let tab = signal(None);
    view()
        .flex_1()
        .pt_2()
        .child(appearance(pair, tab))
        .child(dynamic(move || {
            sample(
                pair.get().paint(tab.get().unwrap_or_else(dark)),
                tab.get().unwrap_or_else(dark),
            )
        }))
        .child(tabs(pair, tab))
        .child(dynamic(move || list(pair, tab.get().unwrap_or_else(dark))))
}

fn appearance(pair: Signal<Choice>, tab: Signal<Option<bool>>) -> impl IntoElement {
    view()
        .mx_4()
        .p_1()
        .rounded(px(14.))
        .flex_row()
        .bg(|| theme().muted)
        .children(
            [
                (Appearance::System, "System"),
                (Appearance::Light, "Light"),
                (Appearance::Dark, "Dark"),
            ]
            .map(move |(mode, label)| {
                let selected = move || pair.get().mode == mode;
                button()
                    .test_id(&format!("appearance-{label}"))
                    .accessibility_label(label)
                    .selected(selected)
                    .flex_1()
                    .min_h(px(44.))
                    .items_center()
                    .justify_center()
                    .rounded(px(10.))
                    .bg(move || {
                        if selected() {
                            theme().background
                        } else {
                            AdaptiveColor::TRANSPARENT
                        }
                    })
                    .active(|s| s.opacity(0.65))
                    .on_press(move || {
                        apply(
                            pair,
                            Choice {
                                mode,
                                ..pair.get_untracked()
                            },
                        );
                        tab.set(None)
                    })
                    .child(
                        text(label)
                            .text_size(BODY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || if selected() { ink() } else { quiet() }),
                    )
            }),
        )
}

fn tabs(pair: Signal<Choice>, tab: Signal<Option<bool>>) -> impl IntoElement {
    view()
        .flex_row()
        .px_4()
        .gap_3()
        .children([(false, "Light"), (true, "Dark")].map(move |(d, label)| {
            let selected = move || tab.get().unwrap_or_else(dark) == d;
            button()
                .test_id(&format!("tab-{label}"))
                .accessibility_label(format!("{label} theme"))
                .selected(selected)
                .flex_1()
                .min_h(px(64.))
                .gap_1()
                .py_2()
                .border_b(px(2.))
                .border_color(move || {
                    if selected() {
                        theme().primary
                    } else {
                        theme().border
                    }
                })
                .on_press(move || tab.set(Some(d)))
                .active(|s| s.opacity(0.65))
                .child(
                    text(label)
                        .text_size(SMALL)
                        .text_color(move || if selected() { theme().primary } else { quiet() }),
                )
                .child(
                    text(move || pair.get().paint(d).name.clone())
                        .text_size(BODY)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink),
                )
        }))
}

fn list(pair: Signal<Choice>, d: bool) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .pt_2()
            .px_3()
            .pb_4()
            .children(group(d).iter().map(move |p| {
                let selected = move || pair.get().paint(d).name == p.name;
                button()
                    .accessibility_label(p.name.clone())
                    .selected(selected)
                    .flex_row()
                    .items_center()
                    .min_h(px(48.))
                    .py_2()
                    .px_3()
                    .gap_3()
                    .rounded(px(12.))
                    .bg(move || {
                        if selected() {
                            theme().muted
                        } else {
                            AdaptiveColor::TRANSPARENT
                        }
                    })
                    .active(|s| s.opacity(0.65))
                    .on_press(move || {
                        let mut next = pair.get_untracked();
                        next.select(d, p);
                        apply(pair, next)
                    })
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(4.))
                            .px_2()
                            .h(px(28.))
                            .rounded(px(8.))
                            .bg(p.role("background"))
                            .border_1()
                            .border_color(p.role("border"))
                            .children(
                                ["primary", "keyword", "string", "red"]
                                    .map(|k| view().size(px(9.)).rounded_full().bg(p.role(k))),
                            ),
                    )
                    .child(
                        text(p.name.clone())
                            .flex_1()
                            .text_color(ink)
                            .text_size(BODY),
                    )
                    .child(when(selected, || {
                        icon(Icon::Check, 20., || theme().primary)
                    }))
            })),
    )
}

fn sample(p: &Paint, dark: bool) -> impl IntoElement {
    let fg = p.role("foreground");
    let string = p.role("string");
    let muted = p.role("muted");
    // NSH's fenced diffs use a built-in deletion color, not a syntax token.
    let deletion = if dark {
        nsh_core::color::rgb(0xf87171)
    } else {
        nsh_core::color::rgb(0xcf222e)
    };
    let mono = |s: &'static str, c: nsh_core::Hsla| {
        text(s)
            .font_family("monospace")
            .text_size(SMALL)
            .text_color(c)
    };
    let block = || view().rounded(px(6.)).bg(muted).px_3().py_2();
    view()
        .mx_4()
        .mt_3()
        .mb_1()
        .rounded(px(16.))
        .border_1()
        .border_color(|| theme().border)
        .bg(p.role("background"))
        .p_3()
        .gap_2()
        .child(
            view().items_end().child(
                view()
                    .rounded(px(14.))
                    .bg(muted)
                    .px_3()
                    .py_2()
                    .child(text("Shorten the greeting").text_color(fg).text_size(SMALL)),
            ),
        )
        .child(
            view()
                .flex_row()
                .child(text("Updated ").text_color(fg).text_size(BODY))
                .child(
                    text("main.rs")
                        .underline()
                        .text_color(p.role("primary"))
                        .text_size(BODY),
                ),
        )
        .child(
            block()
                .flex_row()
                .child(mono("let ", p.role("keyword")))
                .child(mono("msg = ", fg))
                .child(mono("\"Hi!\"", string))
                .child(mono(";", fg)),
        )
        .child(
            block()
                .gap_1()
                .child(mono("-let msg = \"Hello!\";", deletion.to_hsla()))
                .child(mono("+let msg = \"Hi!\";", string)),
        )
}
