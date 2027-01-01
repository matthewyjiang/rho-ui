//! What comes after the last row: the messages sent here or elsewhere that
//! the conversation doesn't have yet. They look as they will once it has
//! them, and stand where they will, so nothing moves or flashes as they
//! join it. One whose turn starts comes first, before the live line; the
//! ones that wait are under it, outlined, with a line that says what for.

use std::{cell::Cell, ops::Range, rc::Rc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    bubble::{Bubble, BubbleVariant},
    button::{Button, ButtonVariants as _},
    h_flex,
    message::{Message, MessageAlignment, MessageContent},
    text::TextViewState,
    v_flex, ActiveTheme as _, ElementExt as _, Icon, IconName, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, relative, AnyElement, App, AppContext as _, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Rems, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
};
use rho_ui_core::{Entry, Prompt, TurnId};

use super::{
    attachment_cell, attachment_row, message_style, message_text, small_text, Transcript,
    IMAGE_HEIGHT, REACH_LINE,
};
use crate::attachments::Preview;
use crate::design::{
    space, touch_pad, touch_size, Touch as _, CHROME, CONTENT_WIDTH, FINGER, LIST_ROW,
};
use crate::motion::{Arrival, Departure};
use crate::{wide_tables, window_fit::Room};

/// How strong the text of a message that waits is.
const UNREAD: f32 = 0.7;

/// How tall a bubble of one line is: its buttons are level with its last.
const ONE_LINE: Rems = Rems(2.5);

/// From the row above to a message that waited: the live line's room, and a
/// little more. A message read since keeps it.
pub(super) const APART: Rems = Rems(2.625);

/// A sent message the conversation doesn't have yet.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Unread {
    pub(crate) prompt: Prompt,
    /// How many attachments it has that aren't in `prompt`.
    pub(crate) attached: u32,
    /// What it waits for.
    pub(crate) why: SharedString,
    pub(crate) failed: bool,
    pub(crate) send_now: Option<TurnId>,
    /// The buttons beside it.
    pub(crate) take_backs: &'static [TakeBack],
}

/// What a click on a message that waits asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TakeBack {
    /// Into the composer.
    Edit,
    Remove,
}

pub(crate) enum WaitingAction {
    TakeBack(usize, TakeBack),
    SendNow(TurnId),
}

pub(crate) type WaitingHandler = Rc<dyn Fn(WaitingAction, &mut Window, &mut App)>;

struct Drawn {
    departure: Option<Departure>,
    waiting_at: Rc<Cell<Option<gpui_kit::Point<Pixels>>>>,
    message: Unread,
    text: Option<Entity<TextViewState>>,
    previews: Vec<Preview>,
    _relayout: Option<Subscription>,
}

impl Drawn {
    // A quick echo continues the same flight. Once a queued message has
    // settled, its next move starts where the queue last drew it.
    fn leaving(&self, cx: &App) -> Option<Departure> {
        if let Some(sent) = self.departure.filter(|sent| sent.at.sample(cx).is_some()) {
            return Some(sent);
        }
        Some(Departure {
            at: Arrival::now(cx)?,
            origin: Some(self.waiting_at.get()?),
        })
    }
}

/// What a message's row keeps from its time in the tail.
pub(super) struct Stood {
    /// How far it is from the row above.
    pub(super) gap: Rems,
    /// Its parsed text.
    pub(super) text: Option<Entity<TextViewState>>,
}

#[derive(Default)]
pub(super) struct Tail {
    next: Option<Departure>,
    /// The one whose turn starts, and how far it is from the row above.
    going: Option<(Drawn, Rems)>,
    waiting: Vec<Drawn>,
}

impl Tail {
    pub(super) fn stop_arrivals(&mut self) {
        self.next = None;
        for drawn in self
            .going
            .iter_mut()
            .map(|(drawn, _)| drawn)
            .chain(&mut self.waiting)
        {
            drawn.departure = None;
            drawn.waiting_at.set(None);
        }
    }

    fn drawn(&self) -> impl Iterator<Item = &Drawn> {
        let going = self.going.iter().map(|(drawn, _)| drawn);
        going.chain(&self.waiting)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.drawn().next().is_none()
    }

    /// How far its first message is from the row above.
    pub(super) fn gap(&self) -> Option<Rems> {
        match &self.going {
            Some((_, gap)) => Some(*gap),
            None => (!self.waiting.is_empty()).then_some(APART),
        }
    }

    /// What the row of a message that reads `source` keeps, if it is one of
    /// these. A command that runs may read otherwise than it was typed.
    pub(super) fn stands(&self, source: &str, cx: &App) -> Option<(Stood, Option<Departure>)> {
        let reads = |drawn: &&Drawn| drawn.message.prompt.text() == source;
        let gap = match &self.going {
            Some((_, gap)) => *gap,
            None => APART,
        };
        let drawn = self.drawn().find(reads);
        let departure = drawn.and_then(|drawn| drawn.leaving(cx));
        (self.going.is_some() || drawn.is_some()).then(|| {
            (
                Stood {
                    gap,
                    text: drawn.and_then(|drawn| drawn.text.clone()),
                },
                departure,
            )
        })
    }
}

impl Transcript {
    pub(crate) fn sending_prompt(&mut self, departure: Option<Departure>, cx: &App) {
        self.tail.next = departure;
        if let Some(sent) = departure {
            self.scroll.shift(sent, cx);
        }
    }

    /// Whether `item` is after the last row's.
    pub(crate) fn is_tail(&self, item: usize) -> bool {
        item >= self.items.borrow().rows_end()
    }

    pub(crate) fn has_tail(&self) -> bool {
        !self.tail.is_empty()
    }

    /// The items after the last row's.
    pub(crate) fn tail_items(&self) -> Range<usize> {
        let items = self.items.borrow();
        items.rows_end()..items.len()
    }

    /// Shows the message whose turn starts and the ones that wait, in the
    /// order they go.
    pub(crate) fn set_tail(&mut self, going: Option<Unread>, waiting: Vec<Unread>, cx: &mut App) {
        let shown = self.tail.waiting.iter().map(|drawn| &drawn.message);
        let is_same = (self.tail.going.as_ref()).map(|(drawn, _)| &drawn.message) == going.as_ref()
            && shown.eq(&waiting);
        if is_same {
            return;
        }
        let gap = self.tail.gap().unwrap_or(super::PROMPT_GAP);
        let mut old: Vec<Drawn> = (self.tail.going.take().into_iter())
            .map(|(drawn, _)| drawn)
            .collect();
        old.append(&mut self.tail.waiting);
        self.tail.going = going.map(|message| {
            let mut drawn = self.draw(message, &mut old, cx);
            if drawn.waiting_at.get().is_some() {
                drawn.departure = drawn.leaving(cx);
                drawn.waiting_at.set(None);
                if let Some(sent) = drawn.departure {
                    self.scroll.shift(sent, cx);
                }
            }
            (drawn, gap)
        });
        self.tail.waiting = (waiting.into_iter())
            .map(|message| self.draw(message, &mut old, cx))
            .collect();
        let edit = (self.items.borrow_mut())
            .set_tail(self.tail.going.iter().len(), self.tail.waiting.len().min(1));
        if edit.old.len() == edit.count {
            // Replaced, one the person reads would jump to its top.
            self.scroll.remeasure(edit.old, cx);
        } else {
            self.splice(edit, cx);
        }
    }

    /// `message` with its parsed text, as one of `old` has it if it was
    /// shown before.
    fn draw(&mut self, message: Unread, old: &mut Vec<Drawn>, cx: &mut App) -> Drawn {
        let same = |drawn: &Drawn| drawn.message.prompt == message.prompt;
        // Of two that read the same, the row of the first keeps its text.
        if let Some(at) = old.iter().rposition(same) {
            let mut drawn = old.remove(at);
            drawn.message = message;
            return drawn;
        }
        let source = message.prompt.text();
        let text = (!source.is_empty()).then(|| cx.new(|cx| TextViewState::markdown(source, cx)));
        // A long one is parsed in the background.
        let relayout = text.as_ref().map(|text| {
            let (scroll, items) = (self.scroll.clone(), Rc::clone(&self.items));
            cx.observe(text, move |_, cx| {
                let tail = {
                    let items = items.borrow();
                    items.rows_end()..items.len()
                };
                scroll.remeasure(tail, cx);
            })
        });
        Drawn {
            departure: self.tail.next.take(),
            waiting_at: Rc::default(),
            previews: (message.prompt.attachments().iter())
                .filter_map(Preview::new)
                .collect(),
            message,
            text,
            _relayout: relayout,
        }
    }

    /// The tail's `item`.
    pub(crate) fn render_tail(
        &self,
        item: usize,
        entries: &[Entry],
        act: &WaitingHandler,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let column = v_flex().w_full().max_w(CONTENT_WIDTH).mx_auto();
        if let (Some((going, gap)), true) =
            (&self.tail.going, item == self.items.borrow().rows_end())
        {
            // As a prompt's row leaves it.
            let below = match Room::of(window) {
                Room::Sides => space::GROUP,
                Room::Page => REACH_LINE,
            };
            return column
                .when(
                    !self.is_plain_chat() || !self.after_told(item, entries),
                    |row| row.pt(*gap),
                )
                .pb(below)
                .child(self.render_unread("going".into(), going, None, window, cx))
                .into_any_element();
        }
        let waiting: Vec<_> = self.tail.waiting.iter().enumerate().collect();
        let groups = waiting.chunk_by(|(_, a), (_, b)| a.message.why == b.message.why);
        // Keep the label by its bubble. A tap extends down, stopping before
        // the next message's Edit and Remove targets.
        let rem = window.rem_size();
        let reach = touch_size(REACH_LINE, window) - REACH_LINE.to_pixels(rem);
        let above = touch_pad(ONE_LINE.to_pixels(rem), window).unwrap_or_default();
        // The live line's room is above it already.
        column
            .pt(Rems(APART.0 - super::scroll::FOOT.0))
            .gap(space::GROUP.to_pixels(rem).max(reach + above))
            .pb(reach)
            .children(groups.map(|group| {
                let first = &group[0].1.message;
                let theme = cx.theme();
                let send_now = group
                    .iter()
                    .find_map(|(_, drawn)| drawn.message.send_now.as_ref());
                let line = h_flex()
                    .id(SharedString::from(format!("waits-for-{}", group[0].0)))
                    .test_support()
                    .aria_label(first.why.clone())
                    .justify_end()
                    .gap(space::GROUP)
                    .items_center()
                    .min_h(REACH_LINE)
                    .mt(-space::PART)
                    .text_xs()
                    .line_height(relative(1.25))
                    .text_color(if first.failed {
                        theme.danger
                    } else {
                        theme.muted_foreground
                    })
                    .child(div().min_w_0().child(first.why.clone()))
                    .when_some(send_now, |line, turn| {
                        let turn = turn.clone();
                        let act = Rc::clone(act);
                        line.child(
                            Button::new(SharedString::from(format!("send-now-{}", group[0].0)))
                                .text()
                                .xsmall()
                                .label("Send now")
                                .h(REACH_LINE)
                                .touch_row(window)
                                .pb(reach)
                                .mb(-reach)
                                .on_click(move |_, window, cx| {
                                    act(WaitingAction::SendNow(turn.clone()), window, cx);
                                }),
                        )
                    });
                v_flex()
                    .w_full()
                    .gap(space::PART)
                    .children(group.iter().map(|&(at, drawn)| {
                        let id = SharedString::from(format!("unread-{at}"));
                        self.render_unread(id, drawn, Some((at, act)), window, cx)
                    }))
                    .child(line)
            }))
            .into_any_element()
    }

    /// A message under `id`, as its row will draw it, or outlined while it
    /// waits: then `waits` says which it is, and takes it back.
    fn render_unread(
        &self,
        id: SharedString,
        drawn: &Drawn,
        waits: Option<(usize, &WaitingHandler)>,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let Drawn {
            message,
            text,
            previews,
            ..
        } = drawn;
        // Past the last entry: nothing is found or linked in it yet.
        let ix = self.ix(self.markdown.len() + waits.map_or(0, |(at, _)| at + 1));
        let numbered = || previews.iter().enumerate();
        let images = attachment_row(numbered().filter_map(|(n, preview)| {
            let tile = preview.image()?.tile(IMAGE_HEIGHT);
            Some(attachment_cell(ix, n, preview, tile))
        }));
        let files = attachment_row(
            numbered()
                .filter(|(_, preview)| preview.image().is_none())
                .map(|(n, preview)| attachment_cell(ix, n, preview, preview.card())),
        );
        let text = text.as_ref().map(|text| {
            let (pictures, links) = (&self.pictures, &self.links);
            let view = message_text(text, ix.now, None, pictures, links, &self.find);
            wide_tables::draw_in_bubble(view, text, message_style(small_text(cx), cx), cx)
        });
        let attached = match message.attached {
            0 => None,
            1 => Some("1 attachment".to_owned()),
            count => Some(format!("{count} attachments")),
        };
        let variant = match waits {
            Some(_) => BubbleVariant::Outline,
            None => BubbleVariant::Muted,
        };
        let bubble = (text.is_some() || attached.is_some()).then(|| {
            let waiting_at = Rc::clone(&drawn.waiting_at);
            let bubble = Bubble::new()
                .when_some(most_wide(window), Bubble::max_w)
                .child(
                    v_flex()
                        .id(SharedString::from(format!("{id}-text")))
                        .test_support()
                        // Kit's text takes no color from around it.
                        .when(waits.is_some(), |text| {
                            text.opacity(UNREAD).on_prepaint(move |bounds, _, _| {
                                waiting_at.set(Some(bounds.origin));
                            })
                        })
                        .children(text)
                        .children(attached),
                );
            let departure = drawn.departure.filter(|sent| self.scroll.animates(sent.at));
            crate::motion::bubble(bubble, variant, departure, cx)
        });
        let buttons = waits
            .filter(|_| !message.take_backs.is_empty())
            .map(|(at, take_back)| buttons(at, message.take_backs, take_back, window));
        let row = h_flex()
            .id(id)
            .test_support()
            .aria_label(SharedString::from(message.prompt.text().to_owned()))
            .w_full()
            .justify_end()
            .items_end()
            .gap(button_gap(window))
            .children(buttons)
            .children(bubble);
        Message::new()
            .alignment(MessageAlignment::End)
            .content(
                MessageContent::new()
                    .children(images)
                    .children(files)
                    .child(row),
            )
            .into_any_element()
    }
}

/// Grow the pair outwards on a phone, keeping its icons where they were.
fn extra_reach(window: &Window) -> Pixels {
    touch_size(LIST_ROW, window) - LIST_ROW.to_pixels(window.rem_size())
}

fn button_gap(window: &Window) -> Pixels {
    (space::GROUP.to_pixels(window.rem_size()) - extra_reach(window)).max(Pixels::ZERO)
}

/// What takes back the message that waits at `at`.
fn buttons(
    at: usize,
    hows: &'static [TakeBack],
    act: &WaitingHandler,
    window: &Window,
) -> AnyElement {
    let button = |&how: &TakeBack| {
        let (name, label, icon) = match how {
            TakeBack::Edit => ("edit", "Edit", Icon::new(Lucide::Pencil)),
            TakeBack::Remove => ("remove", "Remove", Icon::new(IconName::Close)),
        };
        let act = Rc::clone(act);
        let extra = extra_reach(window);
        Button::new(SharedString::from(format!("{name}-unread-{at}")))
            .ghost()
            .with_size(CHROME)
            .icon(icon)
            .accessibility_label(label)
            .tooltip(label)
            .touch_area(window)
            .when(how == TakeBack::Edit, |button| button.pl(extra))
            .when(how == TakeBack::Remove, |button| button.pr(extra))
            .on_click(move |_, window, cx| act(WaitingAction::TakeBack(at, how), window, cx))
    };
    h_flex()
        .flex_shrink_0()
        // A finger's height reaches past it.
        .h(ONE_LINE)
        .children(hows.iter().map(button))
        .into_any_element()
}

/// How wide a bubble is at most where the page is so narrow that its 80%
/// would push the buttons, which reach into the page's margin, out of it.
fn most_wide(window: &Window) -> Option<Pixels> {
    if Room::of(window) == Room::Sides {
        return None;
    }
    let margin = Rems(1.).to_pixels(window.rem_size());
    let page = window.viewport_size().width;
    let left = page - margin - touch_size(LIST_ROW, window) * 2. - button_gap(window);
    // Half a pixel over, as at 390 px, is not worth other line breaks.
    let over = (page - margin * 2.) * 0.8 - left;
    (over > FINGER / 44.).then_some(left)
}
