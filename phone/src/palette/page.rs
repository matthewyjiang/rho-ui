use super::{Choice, Paint, apply, group};
use crate::{
    controls::{
        page_scroll, page_width, row as page_row, row_chevron, row_detail, row_title, segmented,
        segments_fit, sides,
    },
    design::{GROUP, Icon, PART, SIBLING, SMALL, chat_fill, icon, ink, quiet, shows_on},
};
use nsh_base::button;
use nsh_core::{geometry::Axis, platform::Appearance, prelude::*};

const APPEARANCES: [(Appearance, &str); 3] = [
    (Appearance::System, "System"),
    (Appearance::Light, "Light"),
    (Appearance::Dark, "Dark"),
];

fn parse(value: &serde_json::Value) -> nsh_core::Hsla {
    nsh_core::Hsla::parse_hex(value.as_str().expect("preview color")).unwrap()
}

impl Paint {
    fn role(&self, name: &str) -> nsh_core::Hsla {
        let value = self.colors.get(name);
        parse(value.unwrap_or(&self.colors["syntax"][name]["color"]))
    }

    /// The fills of a person's message and of code, as the chat picks them.
    fn fills(&self) -> (nsh_core::Hsla, nsh_core::Hsla) {
        let message = parse(&self.chat_colors()["chat-fill"]);
        let code = self.role("secondary");
        if shows_on(self.role("background"), code) {
            (message, code)
        } else {
            (message, message)
        }
    }
}
pub(crate) fn row(open: impl Fn() + Copy + 'static) -> impl IntoElement {
    let pair = use_context::<Signal<Choice>>().unwrap();
    page_row(button())
        .test_id("theme")
        .accessibility_label("Theme")
        .active(|s| s.opacity(0.65))
        .on_press(open)
        .child(
            // The name goes under the word if both don't fit in one line.
            view()
                .flex_1()
                .flex_row()
                .flex_wrap()
                .justify_between()
                .gap_x(GROUP)
                .child(row_title("Theme"))
                .child(
                    row_title(move || pair.get().paint(dark()).name.clone())
                        .flex_shrink_1()
                        .text_color(quiet),
                ),
        )
        .child(row_chevron())
}

pub(crate) fn page() -> impl IntoElement {
    let pair = use_context::<Signal<Choice>>().unwrap();
    let tab = signal(None);
    let shown = move || tab.get().unwrap_or_else(dark);
    page_scroll(
        view()
            .child(
                sides(view())
                    .pt(SIBLING)
                    .child(appearance(pair, tab))
                    .child(dynamic(move || sample(pair.get().paint(shown()), shown())))
                    .child(halves(pair, tab)),
            )
            .child(dynamic(move || list(pair, shown()))),
    )
}

/// Which appearance the app follows. Left and Right move through the words
/// beside each other, Up and Down through those under each other.
fn appearance(pair: Signal<Choice>, tab: Signal<Option<bool>>) -> impl IntoElement {
    let fits = computed(|| segments_fit(&APPEARANCES.map(|(_, label)| label), page_width()));
    // The arrows are fixed when it is made.
    dynamic(move || {
        let axis = if fits.get() {
            Axis::Horizontal
        } else {
            Axis::Vertical
        };
        segmented(
            &APPEARANCES,
            move || pair.get().mode,
            move || fits.get(),
            move |mode| {
                apply(
                    pair,
                    Choice {
                        mode,
                        ..pair.get_untracked()
                    },
                );
                tab.set(None)
            },
        )
        .orientation(axis)
    })
}

/// The theme of each appearance. The list shows the picked one's.
fn halves(pair: Signal<Choice>, tab: Signal<Option<bool>>) -> impl IntoElement {
    const PAD: Points = px(14.);
    // A name too long for its half is cut, the word above it never.
    let beside = || {
        let font = format!("{}px system-ui", SMALL.0 * font_scale());
        let part = (page_width() - SIBLING) / 2. - PAD * 2.;
        ["Light", "Dark"]
            .iter()
            .all(|word| nsh_core::element::text_metrics(&font, word).width <= part)
    };
    view()
        .mt(GROUP)
        .gap(SIBLING)
        .style_when(beside, |s| s.flex_row())
        .children([(false, "Light"), (true, "Dark")].map(move |(d, label)| {
            let selected = move || tab.get().unwrap_or_else(dark) == d;
            button()
                .test_id(&format!("tab-{label}"))
                .accessibility_label(format!("{label} theme"))
                .selected(selected)
                .style_when(beside, |s| s.flex_1())
                .min_h(px(60.))
                .justify_center()
                .rounded(px(14.))
                .px(PAD)
                .py(px(9.))
                .bg(move || {
                    if selected() {
                        chat_fill()
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .on_press(move || tab.set(Some(d)))
                .active(|s| s.opacity(0.65))
                .child(row_detail(label))
                .child(
                    row_title(move || pair.get().paint(d).name.clone())
                        .font_weight(FontWeight::SEMIBOLD)
                        .number_of_lines(1)
                        .text_color(move || if selected() { ink() } else { quiet() }),
                )
        }))
}

fn list(pair: Signal<Choice>, d: bool) -> impl IntoElement {
    view().pt(SIBLING).children(group(d).iter().map(move |p| {
        let selected = move || pair.get().paint(d).name == p.name;
        page_row(button())
            .accessibility_label(p.name.clone())
            .selected(selected)
            .gap(px(14.))
            .active(|s| s.opacity(0.65))
            .on_press(move || {
                let mut next = pair.get_untracked();
                next.select(d, p);
                apply(pair, next)
            })
            .child(
                view()
                    .flex_row()
                    .flex_shrink_0()
                    .items_center()
                    .gap(PART)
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
            .child(row_title(p.name.clone()).flex_1())
            .child(when(selected, || icon(Icon::Check, 20., ink)))
    }))
}

/// A chat in the theme `p`.
fn sample(p: &Paint, dark: bool) -> impl IntoElement {
    let fg = p.role("foreground");
    let string = p.role("string");
    let link = p.role("link");
    let (message, code) = p.fills();
    // NSH's fenced diffs use a built-in deletion color, not a syntax token.
    let deletion = if dark {
        nsh_core::color::rgb(0xf87171)
    } else {
        nsh_core::color::rgb(0xcf222e)
    };
    let mono = |s: &'static str, c: nsh_core::Hsla| {
        text(s)
            .font_family("monospace")
            .text_size(px(13.))
            .line_height(px(19.))
            .text_color(c)
    };
    let block = || view().rounded(px(10.)).bg(code).px(GROUP).py(SIBLING);
    view()
        .mt(GROUP)
        .rounded(px(18.))
        .bg(p.role("background"))
        .px(px(14.))
        .py(GROUP)
        .gap(SIBLING)
        .child(
            view()
                .self_end()
                .rounded(px(16.))
                .bg(message)
                .px(GROUP)
                .py(px(6.))
                .child(row_detail("Shorten the greeting").text_color(move || fg)),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .child(row_title("Updated ").text_color(move || fg))
                .child(row_title("main.rs").underline().text_color(move || link)),
        )
        .child(
            block()
                .flex_row()
                .flex_wrap()
                .child(mono("let ", p.role("keyword")))
                .child(mono("msg = ", fg))
                .child(mono("\"Hi!\"", string))
                .child(mono(";", fg)),
        )
        .child(
            block()
                .child(mono("-let msg = \"Hello!\";", deletion.to_hsla()))
                .child(mono("+let msg = \"Hi!\";", string)),
        )
}
