//! One reaction per message. A live badge and its space above the bubble
//! share a size, including when the badge goes away before it finishes growing.

use std::collections::HashMap;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    bubble::{BubbleReactionSide, BubbleReactions},
    message::MessageAlignment,
    ActiveTheme as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, img, rems, App, InteractiveElement as _, IntoElement as _, ParentElement as _, Rems,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{
    chat::{Mark, Marks},
    Entry,
};

use super::{attachment_cell, attachment_row, Feed, Ix, Preview, Transcript, IMAGE_HEIGHT};
use crate::{design::space, emoji::ReactionImages, motion};

#[derive(Default)]
pub(super) struct Reactions {
    marks: Marks,
    moving: HashMap<usize, Badge>,
    images: ReactionImages,
}

/// The size of an emoji the bot reacted with.
const REACTION: Rems = Rems(17. / 16.);
const RADIUS: Rems = Rems(14. / 16.);
/// Leave the previous row's controls clear of the top of the mark.
const ABOVE: Rems = Rems(11. / 16.);
/// The mark reaches half its width past the bubble.
pub(super) const BESIDE: Rems = Rems(RADIUS.0 + space::PART.0);

/// Only presence changes animate. The original emoji survives its removal.
struct Badge {
    at: motion::Arrival,
    from: f32,
    emoji: String,
}

impl Badge {
    fn size(&self, target: f32, cx: &App) -> f32 {
        self.at
            .sample(cx)
            .map_or(target, |p| p.blend(self.from, target))
    }
}

pub(super) struct Reaction {
    mark: BubbleReactions,
    above: Rems,
}

pub(super) fn badge(reaction: Option<Reaction>) -> (Option<BubbleReactions>, Rems) {
    reaction.map_or((None, rems(0.)), |r| (Some(r.mark), r.above))
}

impl Transcript {
    pub(crate) fn reaction(&self, ix: usize) -> Option<&Mark> {
        self.reactions.marks.get(ix)
    }

    pub(crate) fn set_reactions(
        &mut self,
        entries: &[Entry],
        marks: Marks,
        feed: Feed,
        cx: &mut App,
    ) {
        if feed == Feed::Replay {
            self.finish_reactions(cx);
        }
        let previous = std::mem::replace(&mut self.reactions.marks, marks);
        for ix in 0..entries.len() {
            let old = previous.get(ix);
            let new = self.reactions.marks.get(ix);
            if old.is_some() == new.is_some() {
                continue;
            }
            let Some(item) = self.reaction_item(ix) else {
                continue;
            };
            let last = self.reactions.moving.remove(&ix);
            if feed == Feed::Live && self.scroll.on_screen(item) {
                if let Some(at) = motion::Arrival::now(cx) {
                    let start = f32::from(old.is_some());
                    let from = last.map_or(start, |b| b.size(start, cx));
                    let emoji = old.or(new).expect("presence changed").emoji.clone();
                    self.reactions.moving.insert(ix, Badge { at, from, emoji });
                    continue;
                }
            }
            self.reacted(item, cx);
        }
    }

    fn reaction_item(&self, ix: usize) -> Option<usize> {
        let row = self.timeline.row_of(ix)?;
        self.items.borrow().of(row..row + 1).next()
    }

    pub(super) fn finish_reactions(&mut self, cx: &mut App) {
        for ix in std::mem::take(&mut self.reactions.moving).into_keys() {
            if let Some(item) = self.reaction_item(ix) {
                self.reacted(item, cx);
            }
        }
    }

    pub(super) fn advance_reactions(&mut self, window: &Window, cx: &mut App) {
        if self.reactions.moving.is_empty() {
            return;
        }
        let mut moving = std::mem::take(&mut self.reactions.moving);
        moving.retain(|&ix, badge| {
            let Some(item) = self.reaction_item(ix) else {
                return false;
            };
            self.reacted(item, cx);
            self.scroll.on_screen(item) && badge.at.sample(cx).is_some()
        });
        if !moving.is_empty() {
            window.request_animation_frame();
            self.reactions.moving = moving;
        }
    }

    fn reacted(&self, item: usize, cx: &mut App) {
        if self.scroll.on_screen(item) && !self.scroll.follows(cx) {
            let bottom = self.scroll.down(item + 1, cx);
            self.scroll.put(item + 1, bottom, cx);
        }
        self.scroll.remeasure(item..item + 1, cx);
    }

    /// That reaction, on the edge of the message's bubble.
    pub(super) fn render_reaction(
        &self,
        ix: usize,
        window: &Window,
        edge: MessageAlignment,
        cx: &App,
    ) -> Option<Reaction> {
        let reaction = self.reaction(ix);
        let moving = self.reactions.moving.get(&ix);
        let emoji = reaction
            .map(|m| &m.emoji)
            .or_else(|| moving.map(|b| &b.emoji))?;
        let size = moving.map_or(1., |b| b.size(f32::from(reaction.is_some()), cx));
        let radius = RADIUS * size;
        let ink = REACTION * size;
        let resolution = REACTION.to_pixels(window.rem_size());
        let bitmap = emojis::get(emoji).and_then(|glyph| {
            self.reactions
                .images
                .image(glyph, resolution, cx.theme().foreground, window, cx)
        });
        let mark = if let Some(image) = bitmap {
            img(image).size(ink).into_any_element()
        } else {
            // A reaction can also be arbitrary text.
            let shown: String = emoji.chars().take(12).collect();
            div()
                .text_size(rems(ink.0 / 1.25))
                .line_height(ink)
                .max_w(rems(1.5 * size))
                .truncate()
                .child(shown)
                .into_any_element()
        };
        Some(Reaction {
            above: ABOVE * size,
            mark: BubbleReactions::new()
                .side(BubbleReactionSide::Top)
                .top(-radius + rems(1. / 16.))
                .map(|mark| {
                    if matches!(edge, MessageAlignment::Start) {
                        mark.alignment(MessageAlignment::Start)
                            .left(-radius)
                            .bg(cx.theme().background)
                    } else {
                        mark.alignment(MessageAlignment::End)
                            .right(-radius)
                            .bg(cx.theme().muted)
                    }
                })
                .p_0()
                .size(radius * 2.)
                .opacity(size)
                .border_1()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .id(SharedString::from(format!("reaction-{}", self.ix(ix))))
                        .test_support()
                        .aria_label(format!("Reacted with {emoji}"))
                        .child(mark),
                ),
        })
    }
}

/// The first attachment carries the badge in place of the text.
pub(super) fn message_attachments(
    ix: Ix,
    attachments: &[Preview],
    reactions: &mut Option<BubbleReactions>,
) -> (Option<gpui_kit::Div>, Option<gpui_kit::Div>) {
    let mut cell = |n, preview: &Preview, card| {
        let tile = attachment_cell(ix, n, preview, card);
        match reactions.take() {
            Some(mark) => div().relative().child(tile).child(mark).into_any_element(),
            None => tile,
        }
    };
    let numbered = || attachments.iter().enumerate();
    let images = attachment_row(numbered().filter_map(|(n, preview)| {
        let tile = preview.image()?.tile(IMAGE_HEIGHT);
        Some(cell(n, preview, tile))
    }));
    let files = attachment_row(
        numbered()
            .filter(|(_, preview)| preview.image().is_none())
            .map(|(n, preview)| cell(n, preview, preview.card())),
    );
    (images, files)
}
