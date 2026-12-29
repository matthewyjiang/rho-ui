//! A conversation message with actions below it, never over the text.
use std::time::SystemTime;

use chrono::{DateTime, Local};
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::design::{GROUP, SIBLING, SMALL, XSMALL, ink, quiet};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Side {
    Mine,
    Theirs,
}

pub(crate) fn message(
    side: Side,
    content: impl IntoElement,
    copy: String,
    at: Option<SystemTime>,
    reaction: Option<String>,
) -> impl IntoElement {
    let tapped = signal(false);
    let mine = side == Side::Mine;
    let copy = stored(copy);
    view()
        .when(mine, |v| v.items_end())
        .when(!mine, |v| v.items_start())
        .child(
            view()
                .max_w(relative(0.9))
                .when(reaction.is_some(), |v| v.pb(px(13.)))
                .child(
                    view()
                        .px(GROUP)
                        .py(SIBLING)
                        .rounded(px(15.))
                        .when(mine, |v| v.bg(|| theme().muted))
                        .when(!mine, |v| v.border_1().border_color(|| theme().border))
                        .on_press(move || tapped.update(|v| *v = !*v))
                        .child(content),
                )
                .children(reaction.map(|emoji| {
                    view()
                        .absolute()
                        .bottom(px(0.))
                        .when(mine, |v| v.left(SIBLING))
                        .when(!mine, |v| v.right(SIBLING))
                        .rounded(px(14.))
                        .bg(|| theme().muted)
                        .border_1()
                        .border_color(|| theme().background)
                        .px(SIBLING)
                        .h(px(26.))
                        .justify_center()
                        .child(text(emoji).text_size(SMALL).text_color(ink))
                })),
        )
        .child(when(tapped, move || {
            view()
                .flex_row()
                .items_center()
                .gap(SIBLING)
                .children(at.map(|at| {
                    text(DateTime::<Local>::from(at).format("%H:%M").to_string())
                        .text_size(XSMALL)
                        .text_color(quiet)
                }))
                .child(
                    button()
                        .min_h(px(44.))
                        .min_w(px(44.))
                        .justify_center()
                        .on_press(move || {
                            drop(set_clipboard_text(copy.with(|s| s.clone())));
                            tapped.set(false);
                        })
                        .child(text("Copy").text_size(SMALL).text_color(quiet)),
                )
        }))
}
