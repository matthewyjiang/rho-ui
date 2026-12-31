//! A conversation message with actions below it, never over the text.
use std::time::SystemTime;

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::design::{GROUP, SIBLING, SMALL, XSMALL, bot_fill, chat_fill, ink, quiet};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Side {
    Mine,
    Theirs,
    ChatPerson,
    ChatBot,
}

pub(crate) fn chat_frame(mine: bool) -> View {
    view()
        .px(px(14.))
        .py(px(9.))
        .rounded(px(20.))
        .when(mine, |v| v.rounded_br(px(6.)).bg(chat_fill))
        .when(!mine, |v| v.rounded_bl(px(6.)).bg(bot_fill))
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Reveal {
    Earlier(u32),
    Copy(u32, usize),
}

pub(crate) type Reveals = Signal<std::collections::HashSet<Reveal>>;

impl Reveal {
    pub(crate) fn toggle(self, reveals: Reveals) {
        reveals.update(|open| {
            if !open.remove(&self) {
                open.insert(self);
            }
        });
    }
}

pub(crate) fn message(
    reveals: Reveals,
    key: Reveal,
    side: Side,
    content: impl IntoElement,
    copy: String,
    at: Option<SystemTime>,
    reaction: Option<String>,
) -> impl IntoElement {
    let tapped = move || reveals.with(|open| open.contains(&key));
    let mine = matches!(side, Side::Mine | Side::ChatPerson);
    let (width, frame) = match side {
        Side::ChatPerson | Side::ChatBot => (0.86, chat_frame(mine)),
        Side::Mine | Side::Theirs => (
            0.9,
            view()
                .px(GROUP)
                .py(SIBLING)
                .rounded(px(15.))
                .when(mine, |v| v.bg(|| theme().muted))
                .when(!mine, |v| v.border_1().border_color(|| theme().border)),
        ),
    };
    let clip = use_context::<crate::transcript::video::Bubble>();
    let copy = stored(copy);
    view()
        .when(mine, |v| v.items_end())
        .when(!mine, |v| v.items_start())
        .child(
            view()
                .max_w(relative(width))
                .when(side == Side::ChatBot, |v| {
                    v.min_w(move || {
                        relative(if clip.is_some_and(|c| c.0.get()) {
                            width
                        } else {
                            0.
                        })
                    })
                })
                .when(reaction.is_some(), |v| v.pb(px(13.)))
                .child(frame.on_press(move || key.toggle(reveals)).child(content))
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
                    text(crate::design::clock(at.into()))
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
                            key.toggle(reveals);
                        })
                        .child(text("Copy").text_size(SMALL).text_color(quiet)),
                )
        }))
}
