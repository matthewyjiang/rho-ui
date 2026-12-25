//! What the parts of a pull request's page are laid out with.

use super::*;

/// A line that opens what it counts, or leads to it:
/// `icon`, `words` in `color` and `chevron`.
pub(super) fn line(
    id: &'static str,
    icon: Lucide,
    words: impl Into<SharedString>,
    color: Hsla,
    chevron: Lucide,
    cx: &App,
) -> Button {
    let muted = cx.theme().muted_foreground;
    let words = words.into();
    Button::new(id)
        .ghost()
        .h_7()
        .mx_neg_2()
        .px_2()
        .rounded(cx.theme().radius)
        .accessibility_label(words.clone())
        .child(
            h_flex()
                .w_full()
                .gap(space::SIBLING)
                .text_sm()
                .text_color(color)
                .child(Icon::new(icon).small().flex_shrink_0().text_color(muted))
                .child(words)
                .child(Icon::new(chevron).xsmall().text_color(muted)),
        )
}

/// What is read rather than scanned, no wider than a reply's prose.
pub(super) fn prose(text: AnyElement) -> AnyElement {
    div().max_w(PROSE_WIDTH).child(text).into_any_element()
}

/// Small muted text, for what isn't there and for counts.
pub(super) fn quiet(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
        .into_any_element()
}

/// A part of the PR: its heading, with `aside` to the right, over `body`.
pub(super) fn section(
    title: &'static str,
    aside: Option<AnyElement>,
    body: AnyElement,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    v_flex()
        .gap(space::SIBLING)
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap(space::SIBLING)
                .text_xs()
                .child(
                    div()
                        .font_semibold()
                        .text_color(theme.muted_foreground)
                        .child(title),
                )
                .children(aside),
        )
        .child(body)
}
