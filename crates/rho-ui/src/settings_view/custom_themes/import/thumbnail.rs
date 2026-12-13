//! A miniature of the app in the theme about to be imported.
use crate::themes::Look;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{div, px, relative, Div, Hsla, ParentElement as _, Styled as _};

pub(super) const THUMB_ASPECT: f32 = 1.6;
/// The thumbnail's corner radius; panes along its edge round their outer
/// corners to this less its 1 px border, since GPUI clips children to a
/// rectangle, not the curve.
const THUMB_RADIUS_PX: f32 = 6.;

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
