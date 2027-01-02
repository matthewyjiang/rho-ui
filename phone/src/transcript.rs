//! The transcript, as rho-ui's `transcript.rs` and `work.rs` draw it: the
//! person's bubbles, runs of work that fold, and replies as Markdown.

mod details;
mod events;
pub(crate) mod video;

use nsh_base::{TextViewCodeAction, TextViewPart, TextViewParts, button, text_view, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{
    BotChatRow, Lead, Origin, SessionTimeline, TimelineRow, ToolFact, ToolKind, ToolState,
    ToolStep, TurnState, WorkRow, WorkStep, took_text,
};

use crate::design::{
    self, BODY, CONTENT_WIDTH, GROUP, ICON_COLUMN, Icon, PART, SIBLING, SMALL, XSMALL, icon, ink,
    quiet, thought,
};
use crate::session::History;
use details::Detail;

mod conversation;
pub(crate) mod sending;

const FOLLOW: Points = px(40.0);

#[derive(Clone, Default)]
pub(crate) struct Arrivals {
    jump: Jump,
    pub pending: Vec<u32>,
    /// The pending post that the bot was seen typing.
    typed: Option<u32>,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Jump {
    #[default]
    Following,
    Away,
    Reply {
        first: u32,
    },
}

impl Arrivals {
    pub(super) fn following(&self) -> bool {
        self.jump == Jump::Following
    }

    pub fn truncate(&mut self, from: u32) {
        self.pending.retain(|entry| *entry < from);
        if matches!(self.jump, Jump::Reply { first } if first >= from) {
            self.jump = Jump::Away;
        }
    }

    fn arrived(&mut self, entry: u32, sent: bool) {
        if self.jump == Jump::Following {
            self.pending.push(entry);
        } else if !sent {
            let first = match self.jump {
                Jump::Reply { first } => first.min(entry),
                _ => entry,
            };
            self.jump = Jump::Reply { first };
        }
    }

    pub fn changed(
        &mut self,
        before: &SessionTimeline,
        change: &rho_mobile_core::TimelineChange,
        direct: bool,
    ) {
        if let Some(from) = change.truncated_entry {
            self.truncate(from);
            return;
        }
        if let Some(chat) = &change.bot_chat {
            // A post can finish in an existing slot. Only the projection knows
            // which deliveries are live; raw assistant entries can be private notes.
            let Some(old) = &before.bot_chat else { return };
            let arrived = |row: &BotChatRow| match row {
                BotChatRow::Post {
                    entry,
                    arrived: true,
                    ..
                } => Some(*entry),
                _ => None,
            };
            let previous: std::collections::HashSet<_> =
                old.rows.iter().filter_map(arrived).collect();
            let last_person = old.rows.iter().rev().find_map(|row| match row {
                BotChatRow::Person { entry, .. } => Some(*entry),
                _ => None,
            });
            let before_these = self.pending.len();
            for row in &chat.rows {
                if let BotChatRow::Person { entry, .. } = row
                    && Some(*entry) > last_person
                {
                    self.arrived(*entry, true);
                } else if let Some(entry) = arrived(row)
                    && !previous.contains(&entry)
                {
                    self.arrived(entry, false);
                }
            }
            // The dots stood for one post, not for several at once.
            self.typed = match self.pending.get(before_these..) {
                Some([entry]) if old.activity == Some(rho_mobile_core::BotChatActivity::Typing) => {
                    Some(*entry)
                }
                None | Some([]) => self.typed,
                _ => None,
            };
        } else if direct && before.bot_chat.is_none() {
            let added = before.rows.len().saturating_sub(change.rows_from as usize);
            for (entry, sent) in change.rows.iter().skip(added).filter_map(message) {
                self.arrived(entry, sent);
            }
        }
    }
}

/// The message a cell shows. The cell is drawn anew for another one, which may
/// have to come in or fly from the message box.
#[derive(Clone, Copy, PartialEq)]
enum Identity {
    Message {
        entry: u32,
        sent: bool,
    },
    /// Told by its place, as Rho may list its text cut short.
    Waiting {
        at: usize,
    },
}

pub(crate) fn message(row: &TimelineRow) -> Option<(u32, bool)> {
    match row {
        TimelineRow::User {
            entry,
            origin: None,
            ..
        } => Some((*entry, true)),
        TimelineRow::Agent { entry, .. } => Some((*entry, false)),
        _ => None,
    }
}

#[derive(Clone, PartialEq)]
enum Item {
    Row(TimelineRow, Option<String>),
    Chat(BotChatRow),
    Exchange(rho_mobile_core::MessageLine, Option<Box<TimelineRow>>),
    Cards(Vec<TimelineRow>),
    Returns(Vec<(String, Option<String>)>),
    Loading,
    Failed(String),
    Stopped,
    Waiting(String),
}

fn row_space(
    previous: Option<&TimelineRow>,
    item: &Item,
    line: impl Fn(&TimelineRow) -> bool,
) -> Points {
    let gap = match (previous, item) {
        (_, Item::Row(TimelineRow::User { origin: None, .. }, _) | Item::Waiting(_)) => px(24.),
        (Some(TimelineRow::User { origin: None, .. }) | None, _) => px(14.),
        _ => GROUP,
    };
    if previous.is_some_and(&line) || matches!(item, Item::Row(row, _) if line(row)) {
        gap - GROUP
    } else {
        gap
    }
}

fn is_card(row: &BotChatRow) -> bool {
    matches!(
        row,
        BotChatRow::Detail {
            row: TimelineRow::Surface { .. }
        }
    )
}

// A failure before the turn starts has no row in the projection.
fn chat_footer(t: &SessionTimeline, chat: &rho_mobile_core::BotChat) -> Option<Item> {
    if chat.shows_cut(&t.state) {
        return None;
    }
    match &t.state {
        TurnState::Failed { message } => Some(Item::Failed(message.clone())),
        TurnState::Cancelled => Some(Item::Stopped),
        _ => (chat.activity == Some(rho_mobile_core::BotChatActivity::Loading))
            .then_some(Item::Loading),
    }
}

pub(crate) fn transcript(open: crate::session::Open, handle: ElementRef) -> impl IntoElement {
    provide_context(markdown_parts());
    video::install(open);
    let viewer = crate::images::viewer(open);
    // A request from Details must outlive the panel: both lists use the same page.
    let owner = Owner::current();
    let fetch = move || owner.run(|| untracked(|| open.earlier()));
    view()
        .flex_1()
        .child(messages(open, handle, false, fetch))
        .child(open.surfaces.waiting(open, handle))
        .child(crate::panel(
            open.details,
            "Details",
            when(open.details, move || {
                view().h(move || window().height * 0.55).child(messages(
                    open,
                    element_ref(),
                    true,
                    fetch,
                ))
            }),
        ))
        .child(viewer)
        .child(open.menu.layer())
}

fn messages(
    open: crate::session::Open,
    handle: ElementRef,
    details: bool,
    fetch: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let timeline = open.timeline;
    let showing = signal(false);
    let steps = signal(Vec::new());
    let conversation = conversation::Panel::new(open);
    let waiting = move || !details && open.messaging.get() != rho_mobile_core::Messaging::Direct;
    let visible = move |t: &SessionTimeline| {
        if !details && let Some(chat) = &t.bot_chat {
            return chat.rows.len() + usize::from(chat_footer(t, chat).is_some());
        }
        if waiting() {
            return 0;
        }
        t.rows.len()
            + usize::from(matches!(
                t.state,
                TurnState::Failed { .. } | TurnState::Cancelled
            ))
    };
    let count = move || {
        timeline.with(|t| {
            t.as_ref().map_or(0, |t| {
                visible(t)
                    + t.composing.waiting.len()
                    + usize::from(open.unlisted(&t.composing.waiting).is_some())
            })
        })
    };
    let reports = signal(std::collections::HashSet::new());
    let reveals = signal(std::collections::HashSet::new());
    let viewport = signal(px(0.));
    provide_context(video::Viewport(viewport));
    let search = crate::bot_chat::navigation::Search::new(open, handle, viewport, details);
    let near_top = signal(None);
    let content = signal(None);
    // Resizing or appending can move the end without changing the scroll offset.
    let offset = stored(px(0.));
    let show_arrow = signal(false);
    let update_arrow = move || {
        let height = viewport.get();
        // The keyboard replaces the composer's bottom safe inset.
        let covered = (keyboard_height() - safe_area().bottom).max(px(0.));
        let far = content
            .get()
            .is_some_and(|(_, total)| total - offset.get() - height > (height + covered) * 0.5);
        let visible = height >= px(200.) && far;
        if visible != show_arrow.get_untracked() {
            show_arrow.set(visible);
        }
    };
    if !details {
        effect(update_arrow);
        effect(move || {
            let total = content.get().map_or(px(0.), |(_, total)| total);
            open.leaving.list.set((viewport.get(), total));
        });
    }
    let loading = computed(move || {
        !details
            && timeline.with(|t| match t {
                None => open.error.with(String::is_empty),
                Some(t) => t.bot_chat.is_none() && waiting(),
            })
    });
    let older = computed(move || {
        if open.detached() || loading.get() {
            return None;
        }
        timeline.with(|t| {
            let t = t.as_ref()?;
            if !details
                && t.bot_chat.as_ref().is_some_and(|chat| {
                    chat.activity == Some(rho_mobile_core::BotChatActivity::Loading)
                })
            {
                return None;
            }
            t.earlier
        })
    });
    // A page of bot work can advance the history key without changing the list's size.
    effect(move || {
        if older.get().is_some()
            && let Some((rows, height)) = content.get()
            && rows == count()
            && (height <= viewport.get() || near_top.get() == Some(rows))
        {
            fetch();
        }
    });
    let rows = list(count, move |at| {
        let item = computed(move || {
            timeline.with(|t| {
                let t = t.as_ref()?;
                let index = at.index();
                if let Some(i) = index.checked_sub(visible(t)) {
                    let messages = &t.composing.waiting;
                    return messages
                        .get(i)
                        .cloned()
                        .or_else(|| open.unlisted(messages))
                        .map(Item::Waiting);
                }
                if !details && let Some(chat) = &t.bot_chat {
                    return chat
                        .rows
                        .get(index)
                        .cloned()
                        .map(Item::Chat)
                        .or_else(|| chat_footer(t, chat));
                }
                if waiting() {
                    return None;
                }
                if let Some(row) = t.rows.get(index) {
                    if !details && let Some(line) = conversation.group(row) {
                        let news = match row {
                            TimelineRow::Notice {
                                entry,
                                lines,
                                detail,
                            } if !line.news.is_empty() => {
                                events::current(open, *entry, lines, detail, &line.news)
                                    .map(Box::new)
                            }
                            _ => None,
                        };
                        return Some(Item::Exchange(line, news));
                    }
                    if !details
                        && let TimelineRow::Notice {
                            entry,
                            lines,
                            detail,
                        } = row
                    {
                        let notice = events::current(open, *entry, lines, detail, &[])?;
                        return Some(Item::Row(notice, None));
                    }
                    if !details
                        && let TimelineRow::Work(work) = row
                        && !work.steps.iter().any(conversation::is_message)
                    {
                        let work = events::work(open, t, index, work)?;
                        return Some(Item::Row(TimelineRow::Work(work), took(t, index)));
                    }
                    if !details
                        && let TimelineRow::Wake { runs, .. } = row
                        && !runs.is_empty()
                    {
                        let reports = runs
                            .iter()
                            .filter_map(|id| {
                                t.rows[..index].iter().rev().find_map(|row| match row {
                                    TimelineRow::Child {
                                        run: Some(run),
                                        label,
                                        result,
                                        ..
                                    } if run == id => Some((label.clone(), result.clone())),
                                    _ => None,
                                })
                            })
                            .collect();
                        return Some(Item::Returns(reports));
                    }
                    if !details && matches!(row, TimelineRow::Child { .. }) {
                        if matches!(t.rows[..index].last(), Some(TimelineRow::Child { .. })) {
                            return None;
                        }
                        let cards = t.rows[index..]
                            .iter()
                            .take_while(|row| matches!(row, TimelineRow::Child { .. }))
                            .cloned()
                            .collect();
                        return Some(Item::Cards(cards));
                    }
                    let took = matches!(row, TimelineRow::Work(_)).then(|| took(t, index));
                    return Some(Item::Row(row.clone(), took.flatten()));
                }
                match &t.state {
                    TurnState::Failed { message } => Some(Item::Failed(message.clone())),
                    TurnState::Cancelled => Some(Item::Stopped),
                    _ => None,
                }
            })
        });
        // The height of a line holds some of the room around it.
        let is_line = move |row: &TimelineRow| {
            matches!(row, TimelineRow::Work(_)) || !details && open.surfaces.ended(row)
        };
        let space = computed(move || {
            timeline.with(|t| {
                let Some(t) = t else { return GROUP };
                if !details && let Some(chat) = &t.bot_chat {
                    let index = at.index();
                    let previous = index.checked_sub(1).and_then(|i| chat.rows.get(i));
                    return match (previous, chat.rows.get(index)) {
                        (Some(BotChatRow::Person { .. }), Some(BotChatRow::Person { .. }))
                        | (Some(BotChatRow::Post { .. }), Some(BotChatRow::Post { .. })) => PART,
                        (previous, row) if [previous, row].into_iter().flatten().any(is_card) => {
                            GROUP
                        }
                        _ => px(14.),
                    };
                }
                let previous = at.index().checked_sub(1).and_then(|i| t.rows.get(i));
                item.with(|item| {
                    item.as_ref()
                        .map_or(GROUP, |item| row_space(previous, item, is_line))
                })
            })
        });
        // Keep the entrance mounted while the inner text streams. A recycled
        // cell can claim an event only once, even if it returns to this entry.
        let identity = computed(move || {
            if details {
                return None;
            }
            item.with(|item| match item {
                Some(Item::Row(row, _)) => {
                    message(row).map(|(entry, sent)| Identity::Message { entry, sent })
                }
                Some(Item::Chat(BotChatRow::Person { entry, .. })) => Some(Identity::Message {
                    entry: *entry,
                    sent: true,
                }),
                Some(Item::Chat(BotChatRow::Post { entry, .. })) => Some(Identity::Message {
                    entry: *entry,
                    sent: false,
                }),
                Some(Item::Waiting(_)) => Some(Identity::Waiting { at: at.index() }),
                _ => None,
            })
        });
        // A row is drawn anew only for another message. The text of a reply
        // that grows, and the reaction on a message, follow it into the row.
        let words = computed(move || {
            item.with(|item| match item {
                Some(Item::Row(TimelineRow::Agent { text, .. }, _)) => text.clone(),
                _ => String::new(),
            })
        });
        let shape = computed(move || {
            item.with(|item| match item {
                Some(Item::Row(TimelineRow::Agent { entry, .. }, _)) => {
                    let text = String::new();
                    Some(Item::Row(
                        TimelineRow::Agent {
                            entry: *entry,
                            text,
                        },
                        None,
                    ))
                }
                Some(Item::Chat(row)) => Some(Item::Chat(crate::bot_chat::unmarked(row))),
                item => item.clone(),
            })
        });
        let mark = computed(move || {
            item.with(|item| match item {
                Some(Item::Chat(row)) => crate::bot_chat::mark(row),
                _ => None,
            })
        });
        let in_chat = computed(move || {
            !details && timeline.with(|t| t.as_ref().is_some_and(|t| t.bot_chat.is_some()))
        });
        dynamic(move || {
            let mut entrance = None;
            let mut typed = false;
            if let Some(Identity::Message { entry, sent }) = identity.get() {
                open.arrivals.update(|a| {
                    if let Some(index) = a.pending.iter().position(|id| *id == entry) {
                        a.pending.swap_remove(index);
                        entrance = Some(sent);
                        typed = !sent && a.typed == Some(entry);
                    }
                });
            }
            let mut cell = view()
                .pl(|| safe_area().left + px(16.))
                .pr(|| safe_area().right + px(16.))
                .items_center();
            // A message that waits for its turn comes from the box too.
            let leaving = item.with_untracked(|item| match item {
                _ if details => None,
                Some(Item::Waiting(text)) => Some((text.clone(), true)),
                Some(
                    Item::Row(TimelineRow::User { text, .. }, _)
                    | Item::Chat(BotChatRow::Person { text, .. }),
                ) if entrance == Some(true) => Some((text.clone(), false)),
                _ => None,
            });
            let target = leaving.and_then(|(text, waits)| {
                let look = sending::Look {
                    waits,
                    bot: in_chat.get_untracked(),
                };
                open.leaving.arrive(&text, look)
            });
            let target = target.or_else(|| typed.then(|| open.leaving.receive()).flatten());
            if let Some(target) = target {
                provide_context(target);
            } else if let Some(sent) = entrance
                && !reduce_motion()
            {
                let spec = MotionSpec::new(KeyframeTiming::new(design::SWAP_MS));
                let spec = if sent {
                    spec.values(MotionChannel::TranslateY, [design::SEND_RISE, 0.0])
                        .spring(design::SETTLE)
                } else {
                    spec.values(MotionChannel::TranslateY, [design::REPLY_RISE, 0.0])
                        .values(MotionChannel::Opacity, [0.0, 1.0])
                };
                cell = cell.bind_motion(&motion().entering(spec));
            }
            let content = dynamic(move || {
                let item = shape.get()?;
                let entry = match &item {
                    Item::Row(
                        TimelineRow::Agent { entry, .. }
                        | TimelineRow::User { entry, .. }
                        | TimelineRow::Sent { entry, .. }
                        | TimelineRow::Notice { entry, .. },
                        _,
                    )
                    | Item::Chat(
                        BotChatRow::Post { entry, .. } | BotChatRow::Person { entry, .. },
                    ) => Some(*entry),
                    _ => None,
                };
                provide_context(crate::images::Entry(entry));
                let has_hold = matches!(
                    &item,
                    Item::Chat(
                        BotChatRow::Person { .. }
                            | BotChatRow::Post { .. }
                            | BotChatRow::Discord { .. }
                    )
                ) || (matches!(&item, Item::Waiting(_)) && in_chat.get());
                let body = match item {
                    Item::Row(
                        TimelineRow::Wake {
                            explained: true, ..
                        },
                        _,
                    ) => return None,
                    Item::Row(TimelineRow::Surface { surface, call, .. }, _) => {
                        open.surfaces.row(open, &surface, &call)?
                    }
                    Item::Chat(row) => {
                        if matches!(row, BotChatRow::Person { .. } | BotChatRow::Post { .. }) {
                            provide_context(video::Bubble(signal(false)));
                            provide_context(filled_parts());
                        }
                        crate::bot_chat::draw(row, mark, open, showing, steps, reveals)?
                    }
                    Item::Exchange(line, Some(news)) => view()
                        .children(conversation.lines(line))
                        .child(draw(*news, None, open, showing, steps))
                        .into_element(),
                    Item::Exchange(line, None) => conversation.lines(line)?,
                    Item::Row(
                        TimelineRow::Sent {
                            to: Some(id),
                            recipient_name,
                            delivered: false,
                            ..
                        },
                        _,
                    ) if !details => conversation.delivery(
                        rho_mobile_core::MessageContact {
                            id,
                            name: recipient_name,
                        },
                        ToolState::Failed,
                    ),
                    Item::Row(TimelineRow::Work(work), took)
                        if !details && work.steps.iter().any(conversation::is_message) =>
                    {
                        conversation.work(work, took, showing, steps)
                    }
                    Item::Cards(cards) => events::cards(open, cards, reports),
                    Item::Returns(reports) => events::returned(reports),
                    Item::Loading => crate::bot_chat::line(Icon::Think, "Loading…".into()),
                    Item::Row(TimelineRow::Agent { .. }, _) => video::reply(words, markdown_view),
                    Item::Row(row, took) => draw(row, took, open, showing, steps),
                    Item::Failed(message) => {
                        let label = format!("Failed · {message}");
                        if in_chat.get() {
                            crate::bot_chat::line(Icon::Failed, label)
                        } else {
                            line(Icon::Failed, label).into_element()
                        }
                    }
                    Item::Waiting(message) => {
                        let content = waiting_text(message.clone());
                        if in_chat.get() {
                            crate::bot_chat::waiting(open, message, content)
                        } else {
                            bubble_shell(content).into_element()
                        }
                    }
                    Item::Stopped if in_chat.get() => {
                        crate::bot_chat::line(Icon::Stopped, "Stopped".into())
                    }
                    Item::Stopped => line(Icon::Stopped, "Stopped".into()).into_element(),
                };
                Some(
                    view()
                        .when(!has_hold, |v| open.menu.fade(v))
                        .w_full()
                        .max_w(CONTENT_WIDTH)
                        .pt(move || space.get())
                        .child(body),
                )
            });
            cell.child(match target {
                // At its full height, in a row that may not have any yet.
                Some(target) => view()
                    .w_full()
                    .style_when(
                        move || open.leaving.row(target.trip).is_some(),
                        move |s| {
                            s.h(move || open.leaving.row(target.trip).unwrap_or_default())
                                .overflow_hidden()
                        },
                    )
                    .style_when(move || !open.leaving.sees(target.trip), |s| s.opacity(0.))
                    .child(
                        view()
                            .element_ref(&target.row)
                            .flex_shrink_0()
                            .w_full()
                            .items_center()
                            .child(content),
                    )
                    .into_element(),
                None => content.into_element(),
            })
            .children(target.and_then(|target| sending::dots(open, target)))
        })
    })
    .element_ref(&handle)
    .on_scroll_drag_start(move |_: &Point<Points>| {
        search.cancel();
        open.leaving.land();
    })
    .translate_y(move || open.menu.shift())
    .when(!reduce_motion(), |v| {
        v.transition_transform()
            .duration(crate::bot_chat::actions::MENU_MS)
    })
    .keys(move || {
        let start =
            if !details && timeline.with(|t| t.as_ref().is_some_and(|t| t.bot_chat.is_some())) {
                open.chat_first.get()
            } else {
                open.first.get()
            };
        start..start + count() as i64
    })
    .on_viewable_items_change(move |rows: &ViewableItems| {
        if !details {
            open.surfaces.visible.set(rows.viewable);
        }
    })
    .header(dynamic(move || {
        if open.detached() || (!loading.get() && older.get().is_none()) {
            return None;
        }
        let status = if open.history.get() == History::Failed {
            history_failure(move || {
                open.history.set(History::Ready);
                fetch();
            })
            .into_element()
        } else {
            line(Icon::Think, "Loading…".into()).into_element()
        };
        Some(view().items_center().pb(GROUP).child(status))
    }))
    // Below the last message, not below the list: a turn that starts or ends
    // then leaves the list its height, and what is on screen in its place.
    .footer(view().children((!details).then(|| {
        open.leaving.below(
            open.menu
                .fade(view())
                .pl(|| safe_area().left + px(16.))
                .pr(|| safe_area().right + px(16.))
                .items_center()
                .child(
                    view()
                        .w_full()
                        .max_w(CONTENT_WIDTH)
                        .child(events::activity(open))
                        .child(crate::bot_chat::activity(open)),
                ),
        )
    })))
    .on_layout(move |bounds: &Bounds<Points>| viewport.set(bounds.size.height))
    .on_content_size_change(move |size: &Size<Points>| content.set(Some((count(), size.height))))
    // Loading at the start also tells NSH to anchor the reader on a prepend.
    .on_load_more_at_start(move || {
        near_top.set(Some(count()));
    })
    .load_more_at_start_threshold(0.)
    .initial_scroll_at_end()
    .follow_end(FOLLOW)
    .on_scroll(move |e: &ScrollEvent| {
        let following = e.content_size.height - e.offset.y - e.size.height <= FOLLOW;
        // Desktop prefetches four screens ahead only while reading back.
        let at_start = e.offset.y <= px(0.);
        near_top.set((at_start || (!following && e.offset.y < e.size.height * 4.)).then(count));
        if details {
            return;
        }
        offset.replace(e.offset.y);
        update_arrow();
        open.arrivals.update(|a| {
            if following {
                a.jump = Jump::Following;
            } else if a.jump == Jump::Following {
                a.jump = Jump::Away;
                a.pending.clear();
            }
        })
    })
    .keyboard_dismiss_mode(KeyboardDismissMode::Interactive)
    .estimated_item_size(px(120.0))
    .fading_edge_length(|| nsh_core::FadingEdge {
        start: px(12.),
        end: px(0.),
    })
    .content_padding_top(px(4.))
    .content_padding_bottom(px(6.))
    .test_id(if details {
        "chat-transcript"
    } else {
        "transcript"
    })
    .flex_1();
    let main = !details;
    let details = scroll()
        .h(move || window().height * 0.55)
        .child(dynamic(move || {
            steps.with(|items| view().children(items.iter().map(step)))
        }));
    view()
        .flex_1()
        .overflow_hidden()
        .child(rows)
        .children(main.then(|| jump(open, handle, show_arrow)))
        .child(crate::panel(showing, "Work", details))
        .child(conversation.sheet())
        .children(main.then(|| crate::shared::sheet_of(open, search)))
}

fn history_failure(retry: impl Fn() + 'static) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap(GROUP)
        .child(text("Couldn't load older messages").text_color(quiet))
        .child(button().child(text("Retry")).on_press(retry))
}

fn jump(
    open: crate::session::Open,
    handle: ElementRef,
    show_arrow: Signal<bool>,
) -> impl IntoElement {
    let state = computed(move || open.arrivals.with(|a| a.jump));
    open.menu
        .fade(view())
        .absolute()
        .bottom(GROUP)
        .left(px(0.))
        .right(px(0.))
        .items_center()
        .style_when(move || state.get() == Jump::Away, |s| s.items_end())
        .pr(move || {
            if state.get() == Jump::Away {
                GROUP + safe_area().right
            } else {
                px(0.)
            }
        })
        .pointer_events(PointerEvents::BoxNone)
        .child(dynamic(move || {
            let state = state.get();
            if state == Jump::Following || (state == Jump::Away && !show_arrow.get()) {
                return None;
            }
            let reply = matches!(state, Jump::Reply { .. });

            Some(
                button()
                    .test_id("jump-latest")
                    .accessibility_label(if reply {
                        "New reply, jump to latest"
                    } else {
                        "Jump to latest"
                    })
                    .when(reply, |b| b.min_h(px(36.)).px(px(14.)).rounded(px(24.)))
                    .when(!reply, |b| b.size(px(36.)).rounded(px(18.)))
                    .hit_slop(EdgeInsets::all(px(4.)))
                    .bg(design::chat_fill)
                    .border(px(2.))
                    .border_color(|| theme().background)
                    .active(|s| s.opacity(0.65))
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .on_press(move || handle.scroll_to_end(!reduce_motion()))
                    .child(
                        image(asset!("icons/arrow-down.svg"))
                            .size(px(if reply { 16. } else { 20. }))
                            .tint_color(ink),
                    )
                    .children(reply.then(|| {
                        text("New reply")
                            .text_size(SMALL)
                            .line_height(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ink)
                    })),
            )
        }))
}

/// How long the turn row `row` belongs to took, for its work's summary.
fn took(timeline: &SessionTimeline, row: usize) -> Option<String> {
    let row = u32::try_from(row).ok()?;
    let turn = timeline
        .turns
        .iter()
        .find(|turn| (turn.rows.start..turn.rows.end).contains(&row))?;
    turn.took.map(took_text)
}

pub(crate) fn file_chips(files: Vec<String>, mine: bool) -> impl IntoElement {
    view()
        .flex_row()
        .flex_wrap()
        .gap(PART)
        .when(mine, |v| v.justify_end())
        .children(files.into_iter().map(|name| {
            view()
                .max_w_full()
                .px(SIBLING)
                .py(PART)
                .rounded(SIBLING)
                .bg(|| theme().muted)
                .child(text(name).truncate().text_size(SMALL).text_color(ink))
        }))
}

pub(crate) fn draw(
    row: TimelineRow,
    took: Option<String>,
    open: crate::session::Open,
    showing: Signal<bool>,
    steps: Signal<Vec<WorkStep>>,
) -> AnyElement {
    match row {
        TimelineRow::User {
            text,
            images,
            files,
            origin,
            ..
        } => {
            let mut message = view().gap(SIBLING);
            if !images.is_empty() {
                message = message.child(crate::images::tiles(images, origin.is_none()));
            }
            if !files.is_empty() {
                message = message.child(file_chips(files, origin.is_none()));
            }
            if let Some(origin) = origin {
                let name = match origin {
                    Origin::Session { title, .. } => {
                        title.unwrap_or_else(|| "Another session".into())
                    }
                    Origin::Discord(asked) => asked.name,
                    Origin::Rho(_) => "Rho".into(),
                    Origin::Other => "Message".into(),
                };
                message = message.child(line(Icon::Send, name)).child(reply(text));
            } else if !text.is_empty() {
                message = message.child(bubble(text));
            }
            message.into_element()
        }
        TimelineRow::Sent {
            to,
            text,
            delivered,
            ..
        } => {
            let live = use_context::<crate::live::Live>();
            let target = computed(move || {
                live.and_then(|live| {
                    let id = to.as_ref()?;
                    let (machine, _) = open.target.get();
                    live.sessions.with(|list| {
                        list.rows
                            .iter()
                            .find(|row| row.machine == machine && row.id == *id)
                            .map(|row| row.plain_title.clone())
                    })
                })
                .unwrap_or_else(|| "another session".into())
            })
            .get();
            let (glyph, label) = if delivered {
                (Icon::Send, format!("Messaged {target}"))
            } else {
                (Icon::Failed, format!("Couldn't message {target}"))
            };
            view()
                .gap(SIBLING)
                .child(line(glyph, label))
                .child(reply(text))
                .into_element()
        }
        TimelineRow::Agent { text, .. } => video::reply(still(text), markdown_view),
        TimelineRow::Work(work) => work_run(work, took, showing, steps).into_element(),
        TimelineRow::Notice { lines, detail, .. } => events::news(lines, detail),
        TimelineRow::Compaction { before, after, .. } => {
            events::rule(format!("Compacted {before} messages to {after}"))
        }
        TimelineRow::Handoff(row) => events::handoff(open, row),
        TimelineRow::Child { label, .. } => line(Icon::Sessions, label).into_element(),
        TimelineRow::Wake { returned, .. } => line(
            Icon::Other,
            match returned {
                0 => "Rho continued on its own".into(),
                1 => "An agent returned".into(),
                n => format!("{n} agents returned"),
            },
        )
        .into_element(),
        TimelineRow::Surface { surface, .. } => {
            line(Icon::Other, format!("UI · {surface}")).into_element()
        }
    }
}

pub(crate) fn line(glyph: Icon, label: String) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap(SIBLING)
        .child(icon(glyph, 16.0, quiet))
        .child(text(label).flex_1().text_size(SMALL).text_color(quiet))
}
fn bubble(markdown: String) -> impl IntoElement {
    bubble_shell(personal(markdown))
}

fn bubble_shell(content: impl IntoElement) -> impl IntoElement {
    view().flex_row().justify_end().child(
        sending::aimed(bubble_frame())
            .max_w(relative(0.86))
            .child(content),
    )
}

fn bubble_frame() -> View {
    view()
        .px(px(14.))
        .py(SIBLING)
        .rounded(px(18.))
        .bg(design::chat_fill)
}

/// The words of a message that waits for its turn.
fn waiting_text(message: String) -> Text {
    text(message)
        .text_size(BODY)
        .line_height(px(22.))
        .text_color(quiet)
}

pub(crate) fn allowed_link(href: &str) -> Option<String> {
    let url = url::Url::parse(href).ok()?;
    match url.scheme() {
        "mailto" if !url.has_authority() => Some(url.into()),
        "http" | "https"
            if url.has_host() && url.username().is_empty() && url.password().is_none() =>
        {
            Some(url.into())
        }
        _ => None,
    }
}

pub(crate) fn open_link(url: &str) {
    if let Some(url) = allowed_link(url) {
        drop(open_url(url));
    }
}

pub(crate) fn markdown_view(markdown: Memo<String>) -> nsh_base::TextViewElement {
    crate::images::markdown(text_view())
        .markdown(move || Some(SharedString::from(markdown.get())))
        .classes(nsh_base::TextViewClasses {
            link: Some("text-link underline decoration-link".into()),
            ..Default::default()
        })
}

/// Text that won't change while it shows.
pub(crate) fn still(text: String) -> Memo<String> {
    computed(move || text.clone())
}

pub(crate) fn filled_markdown(
    markdown: Memo<String>,
    fill: fn() -> AdaptiveColor,
) -> nsh_base::TextViewElement {
    markdown_view(markdown).classes(move || nsh_base::TextViewClasses {
        link: Some(
            if design::link_on(fill()) == ink() {
                "text-foreground underline decoration-link"
            } else {
                "text-link underline decoration-link"
            }
            .into(),
        ),
        ..Default::default()
    })
}

pub(crate) fn personal(markdown: String) -> impl IntoElement {
    filled_markdown(still(markdown), design::chat_fill)
        .on_link_press(|e: &nsh_base::TextViewLinkPressEvent| open_link(&e.url))
        .options(nsh_base::MarkdownOptions {
            preserve_line_breaks: true,
            ..Default::default()
        })
        .selectable(use_context::<crate::bot_chat::actions::Hold>().is_none())
        .text_size(BODY)
        .gap(px(10.))
        .line_height(px(22.))
        .text_color(ink)
}

pub(crate) fn reply(markdown: String) -> impl IntoElement {
    answer(markdown_view(still(markdown)))
}

/// [`reply`] in a step's details, whose fill its code sits on with no box of
/// its own.
fn detail(markdown: String) -> impl IntoElement {
    use nsh_core::element::{Style, StyleRefinement};

    let style = |style: StyleRefinement| Some(Style::from(style).into());
    let plain = StyleRefinement::default;
    answer(markdown_view(still(markdown))).styles(nsh_base::TextViewStyles {
        code_block: style(
            plain()
                .bg(nsh_core::Color::TRANSPARENT)
                .rounded(px(0.))
                .pr(px(44.)),
        ),
        // The scroll bar needs the room below.
        code_block_code: style(plain().px(px(0.)).pt(px(0.)).pb(GROUP)),
        code_block_header: style(plain().top(px(0.)).right(px(0.))),
        ..Default::default()
    })
}

pub(crate) fn bot_reply(markdown: String) -> impl IntoElement {
    video::reply(still(markdown), |text| {
        filled_markdown(text, design::bot_fill)
    })
}

fn answer(view: nsh_base::TextViewElement) -> nsh_base::TextViewElement {
    use nsh_core::element::{Style, StyleRefinement};

    view.on_link_press(|e: &nsh_base::TextViewLinkPressEvent| open_link(&e.url))
        .selectable(use_context::<crate::bot_chat::actions::Hold>().is_none())
        // Keep Copy outside the scrolling code, only in replies that offer it.
        .styles(nsh_base::TextViewStyles {
            code_block: Some(Style::from(StyleRefinement::default().pr(px(44.))).into()),
            ..Default::default()
        })
        .code_block_actions(vec![
            TextViewCodeAction::new("copy").with_label("Copy code"),
        ])
        .gap(px(10.))
        .text_size(BODY)
        .line_height(px(22.))
        .text_color(ink)
}

fn run(
    mut work: WorkRow,
    took: Option<String>,
    showing: Signal<bool>,
    steps: Signal<Vec<WorkStep>>,
) -> impl IntoElement {
    if work.steps.len() != 1 {
        work.summary.text = format!("{} steps", work.steps.len());
    }
    work_run(work, took, showing, steps)
}

fn work_run(
    work: WorkRow,
    took: Option<String>,
    showing: Signal<bool>,
    steps: Signal<Vec<WorkStep>>,
) -> impl IntoElement {
    let pictures = crate::images::tool_tiles(&work.steps);
    let mut label = work.summary.text;
    if let Some(took) = took {
        label.push_str(&format!(" · {took}"));
    }
    let failed = work
        .steps
        .iter()
        .filter(|step| matches!(step, WorkStep::Tool(tool) if tool.status == ToolState::Failed))
        .count();
    let summary = button()
        .test_id("work-summary")
        .active(|s| s.opacity(0.6))
        .flex_row()
        .items_center()
        .gap(px(7.))
        .min_h(px(44.))
        .on_press(move || {
            dismiss_keyboard();
            steps.set(work.steps.clone());
            showing.set(true);
        })
        .child(icon(Icon::Execute, 16., quiet))
        .child(
            text(label)
                .text_size(SMALL)
                .line_height(px(20.))
                .text_color(quiet)
                .min_w_0()
                .flex_shrink_1()
                .truncate(),
        )
        .child(when(failed > 0, move || {
            text(format!("{failed} failed"))
                .text_color(design::removed)
                .text_size(SMALL)
                .line_height(px(20.))
                .flex_shrink_0()
        }))
        .child(icon(Icon::Folded, 14., quiet));
    view().gap(SIBLING).child(summary).children(pictures)
}

fn step(step: &WorkStep) -> AnyElement {
    let expanded = signal(false);
    let (mark, color, label, facts) = match step {
        WorkStep::Thought { line, .. } => {
            (Icon::Think, thought as fn() -> AdaptiveColor, line, &[][..])
        }
        WorkStep::Tool(tool) => {
            let (mark, color) = tool_icon(tool);
            (mark, color, &tool.line, tool.facts.as_slice())
        }
    };
    let details = Detail::of(step);
    let line = view()
        .flex_row()
        .items_center()
        .gap(PART)
        .min_h(px(48.0))
        // Keeps names of more than one line apart; one line fits the height above.
        .py(|| PART * font_scale())
        .child(column(mark, color))
        .child(
            // Facts go below a name that leaves them no room.
            view()
                .flex_1()
                .min_w_0()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_x(SIBLING)
                .child(
                    text(label.clone())
                        .number_of_lines(match details.is_empty() {
                            true => 0,
                            false if font_scale() > 1.3 => 2,
                            false => 1,
                        })
                        .text_size(SMALL)
                        .text_color(ink)
                        .max_w_full()
                        .flex_grow(1.),
                )
                .children(facts.iter().filter_map(fact)),
        );
    if details.is_empty() {
        return line.into_element();
    }
    view()
        .child(
            button()
                .expanded(move || Some(expanded.get()))
                .accessibility_label(label.clone())
                .on_press(move || expanded.update(|shown| *shown = !*shown))
                .child(
                    line.child(
                        when(expanded, || icon(Icon::Open, 18.0 * font_scale(), quiet))
                            .otherwise(|| icon(Icon::Folded, 18.0 * font_scale(), quiet)),
                    ),
                ),
        )
        .child(when(expanded, move || {
            view()
                .ml(icon_column)
                .p(SIBLING)
                .gap(SIBLING)
                .rounded(px(8.0))
                .bg(move || theme().secondary)
                .children(details.iter().cloned().map(Detail::draw))
        }))
        .into_element()
}

/// Grows with the icons, which grow with the text.
fn icon_column() -> Points {
    ICON_COLUMN.max(px(14.0) * font_scale() + PART)
}

fn column(which: Icon, color: fn() -> AdaptiveColor) -> impl IntoElement {
    view()
        .w(icon_column)
        .items_center()
        .flex_shrink_0()
        .child(icon(which, 14.0 * font_scale(), color))
}

/// A tool's kind, or how it ended if not well.
fn tool_icon(tool: &ToolStep) -> (Icon, fn() -> AdaptiveColor) {
    match tool.status {
        ToolState::Failed => return (Icon::Failed, || theme().destructive),
        ToolState::Cancelled => return (Icon::Stopped, quiet),
        ToolState::Pending | ToolState::Running | ToolState::Done => {}
    }
    let which = match tool.lead {
        Lead::Sessions => Icon::Sessions,
        Lead::Tool(kind) => match kind {
            ToolKind::Read => Icon::Read,
            ToolKind::Edit => Icon::Edit,
            ToolKind::Search => Icon::Search,
            ToolKind::Execute => Icon::Execute,
            ToolKind::Think => Icon::Think,
            ToolKind::Fetch => Icon::Fetch,
            ToolKind::Other => Icon::Other,
        },
    };
    (which, quiet)
}

/// What a step's line says of `fact`; its notes and errors open under it.
fn fact(fact: &ToolFact) -> Option<AnyElement> {
    let small = |label: String| {
        text(label)
            .font_family("monospace")
            .text_size(XSMALL)
            .flex_shrink_0()
    };
    match fact {
        ToolFact::Changed { added, removed } => Some(
            view()
                .flex_row()
                .gap(PART)
                .flex_shrink_0()
                .child(small(format!("+{added}")).text_color(design::added))
                .child(small(format!("−{removed}")).text_color(design::removed))
                .into_element(),
        ),
        ToolFact::Stat(stat) => Some(small(stat.clone()).text_color(quiet).into_element()),
        ToolFact::Note(_) | ToolFact::Error(_) => None,
    }
}

fn code_fill() -> AdaptiveColor {
    let fill = theme().secondary;
    if design::shows_on(color(theme().background), color(fill)) {
        fill
    } else {
        design::chat_fill()
    }
}

/// [`markdown_parts`] on a fill, which code stands out from.
pub(crate) fn filled_parts() -> TextViewParts {
    markdown_parts().part(TextViewPart::CodeBlock, |s| s.bg(|| theme().background))
}

/// How Markdown's parts look, after rho-ui's `message_style`.
fn markdown_parts() -> TextViewParts {
    TextViewParts::new()
        .part(TextViewPart::Strong, |s| {
            s.font_weight(FontWeight::SEMIBOLD)
        })
        .part(TextViewPart::List, |s| s.gap(px(6.)))
        .part(TextViewPart::ListMarker, |s| {
            s.text_color(quiet()).w(px(16.))
        })
        .part(TextViewPart::Code, |s| s.text_size(SMALL).text_color(ink()))
        .part(TextViewPart::CodeBlock, |s| {
            s.bg(code_fill).border(px(0.)).rounded(px(12.))
        })
        .part(TextViewPart::CodeBlockHeader, |s| {
            s.top(px(10.)).right(px(10.))
        })
        .part(TextViewPart::CodeBlockCode, |s| {
            s.px(px(14.))
                .py(px(12.))
                .text_size(px(13.))
                .line_height(px(19.))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Open;
    use nsh_core::{MountItem, animation::AnimationOp};
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use rho_mobile_core::{
        BotChat, Client, ClientEvent, Composing, Resume, SessionWriter, TimelineChange,
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    /// A long summary must leave a single tap row that still opens the full step.
    #[test]
    fn a_long_work_summary_opens_without_wrapping() -> Result<(), String> {
        #[component]
        fn Work() -> impl IntoElement {
            crate::palette::install();
            let showing = signal(false);
            let steps = signal(Vec::new());
            let label = "Checking the generated sources and dependencies ".repeat(5);
            let work = WorkRow {
                entry: 1,
                steps: vec![WorkStep::Thought {
                    entry: 1,
                    line: "Full step".into(),
                    text: String::new(),
                }],
                summary: rho_mobile_core::Summary {
                    text: label,
                    lead: None,
                },
                worst_ending: None,
            };
            view()
                .w(px(320.))
                .child(work_run(work, None, showing, steps))
                .child(when(showing, move || step(&steps.get()[0])))
        }
        let mut app = Headless::start(EngineConfig::new(Root::of::<Work>())).unwrap();
        app.wait_for("id:work-summary")?;
        let row = app.screen().layout("id:work-summary")?.unwrap().bounds;
        assert_eq!(row.size.height, px(44.));
        app.press("id:work-summary")?;
        app.wait_for("text:Full step")?;
        Ok(())
    }

    #[component]
    fn Links() -> impl IntoElement {
        crate::palette::install();
        provide_context(markdown_parts());
        view()
            .child(reply("[Answer](https://example.org)".into()))
            .child(bubble("[Question](https://example.org)".into()))
    }

    /// Markdown defaults to the button color, even on a pale background.
    #[test]
    fn links_and_their_underlines_follow_the_theme() -> Result<(), String> {
        use nsh_core::{Color, platform::ColorScheme};

        let mut app = Headless::start(EngineConfig::new(Root::of::<Links>())).unwrap();
        app.wait_for("Answer")?;
        for (scheme, link) in [
            (ColorScheme::Light, Color(0x375d_b2ff)),
            (ColorScheme::Dark, Color(0xa5bf_ffff)),
        ] {
            app.set_environment("appearance", |env| env.color_scheme = scheme)?;
            for label in ["text:Answer", "text:Question"] {
                let style = app.screen().span_style(label)?;
                assert_eq!((style.color, style.decoration_color), (link, Some(link)));
            }
        }
        Ok(())
    }

    #[test]
    fn a_tap_on_answer_survives_replay_of_the_same_question() -> Result<(), String> {
        use nsh_core::platform::Lifecycle;
        use rho_mobile_core::{Answers, FakeMachine};

        let desk = FakeMachine::start();
        desk.save_session("atlas", "Release");
        let mut app = crate::tests::phone(&desk, None);
        app.wait_for("label:Release")?;
        app.press("label:Release")?;
        app.wait_for("id:composer")?;
        app.type_text("id:composer", "gallery")?;
        app.press("id:send")?;
        app.wait_for("text:Here is every component.")?;

        app.set_environment("background", |e| e.lifecycle = Lifecycle::Background)?;
        crate::tests::wait_for_followers(&mut app, &desk, "atlas", 0);
        desk.deliver("atlas", "Caught up.");
        desk.hold(Answers::Attaches);
        app.set_environment("foreground", |e| e.lifecycle = Lifecycle::Active)?;

        let answer = "label:Answer Component gallery";
        let before = app.screen().layout(answer)?.unwrap().bounds;
        app.drag_and_hold(
            answer,
            nsh_core::geometry::point(px(0.), px(0.)),
            Default::default(),
        )?;
        desk.release(Answers::Attaches);
        app.wait_for("text:Caught up.")?;
        assert_eq!(app.screen().layout(answer)?.unwrap().bounds, before);
        app.drop_held()?;
        app.wait_for("label:Obscured")?;
        app.press("label:Back")?;
        app.wait_for(answer)
    }

    #[test]
    fn links_accept_mail_addresses_but_not_credentials() {
        let mail = "mailto:reader@example.org";
        assert_eq!(allowed_link(mail).as_deref(), Some(mail));
        assert!(allowed_link("mailto://reader@example.org").is_none());
        assert!(allowed_link("https://reader@example.org").is_none());
    }

    #[component]
    fn Messages() -> impl IntoElement {
        message_fixture(false)
    }

    #[component]
    fn BotMessages() -> impl IntoElement {
        message_fixture(true)
    }

    fn message_fixture(bot: bool) -> impl IntoElement {
        let open = Open::new(
            signal_with(Arc::new(Client::new()), SignalEquals::Never),
            "desk".into(),
            "work".into(),
        );
        open.messaging.set(rho_mobile_core::Messaging::Direct);
        let reply = |entry, text: &str| TimelineRow::Agent {
            entry,
            text: text.into(),
        };
        let post = |entry, text: &str, arrived| BotChatRow::Post {
            reaction: None,
            at: None,
            entry,
            text: text.into(),
            mentions: String::new(),
            arrived,
        };
        let chat = move |sent, delivered| {
            bot.then(|| {
                let mut rows = vec![post(1, "Earlier post", false)];
                if sent {
                    rows.push(BotChatRow::Person {
                        at: None,
                        entry: 80,
                        text: "Question".into(),
                        images: vec![],
                        files: vec![],
                        reaction: None,
                    });
                }
                if delivered {
                    rows.push(post(82, "Answer", true));
                }
                BotChat {
                    header: None,
                    rows,
                    activity: None,
                }
            })
        };
        let history = move || {
            open.apply(ClientEvent::TimelineReplaced {
                machine: "desk".into(),
                session: "work".into(),
                resume: Resume::Reset,
                timeline: SessionTimeline {
                    rows: (0..80).map(|i| reply(i, "Earlier")).collect(),
                    turns: vec![],
                    state: TurnState::Idle,
                    earlier: None,
                    bot_chat: chat(false, false),
                    inputs: vec![],
                    composing: Composing {
                        queued: None,
                        waiting: vec![],
                        handing_off: false,
                        writer: SessionWriter::Person,
                        agent: None,
                        model: None,
                        reasoning: None,
                        context: None,
                    },
                },
            })
        };
        history();
        let change = move |rows_from, row, bot_chat| {
            open.apply(ClientEvent::TimelineChanged {
                machine: "desk".into(),
                session: "work".into(),
                change: TimelineChange {
                    rows_from,
                    rows: vec![row],
                    truncated_entry: None,
                    turns_from: 0,
                    turns: vec![],
                    bot_chat,
                },
            })
        };
        let mounted = signal(true);
        view()
            .flex_1()
            .pb_keyboard()
            .child(when(mounted, move || transcript(open, element_ref())))
            .child(
                button()
                    .test_id("loading")
                    .on_press(move || {
                        open.timeline.update(|t| {
                            t.as_mut()
                                .unwrap()
                                .composing
                                .waiting
                                .push("Wait for me".into())
                        });
                        open.messaging.set(rho_mobile_core::Messaging::Unknown);
                    })
                    .child(text("Loading")),
            )
            .child(
                button()
                    .test_id("toggle")
                    .on_press(move || mounted.update(|m| *m = !*m))
                    .child(text("Toggle")),
            )
            .child(
                button()
                    .test_id("reset")
                    .on_press(history)
                    .child(text("Reset")),
            )
            .child(
                button()
                    .test_id("sent")
                    .on_press(move || {
                        change(
                            80,
                            TimelineRow::User {
                                entry: 80,
                                text: "Question".into(),
                                images: vec![],
                                files: vec![],
                                origin: None,
                            },
                            chat(true, false),
                        )
                    })
                    .child(text("Send")),
            )
            .child(
                button()
                    .test_id("reply")
                    .on_press(move || change(81, reply(81, "Start"), chat(true, false)))
                    .child(text("Reply")),
            )
            .child(
                button()
                    .test_id("chunk")
                    .on_press(move || change(81, reply(81, "Start here"), chat(true, true)))
                    .child(text("Chunk")),
            )
            .child(
                button()
                    .test_id("discard")
                    .on_press(move || {
                        open.apply(ClientEvent::TimelineChanged {
                            machine: "desk".into(),
                            session: "work".into(),
                            change: TimelineChange {
                                rows_from: 81,
                                rows: vec![],
                                truncated_entry: Some(81),
                                turns_from: 0,
                                turns: vec![],
                                bot_chat: chat(true, false),
                            },
                        })
                    })
                    .child(text("Discard")),
            )
            .child(
                button()
                    .test_id("post")
                    .on_press(move || change(81, reply(81, "Note to self"), chat(true, true)))
                    .child(text("Post")),
            )
    }

    fn entrances(app: &mut Headless) -> impl Fn() -> usize + use<> {
        let starts = Arc::new(AtomicUsize::new(0));
        let seen = starts.clone();
        app.observe(move |_, batch| {
            for item in &batch.items {
                if matches!(
                    item,
                    MountItem::Animation(AnimationOp::StartComposite { .. })
                ) {
                    seen.fetch_add(1, Ordering::Relaxed);
                }
            }
        });
        move || starts.load(Ordering::Relaxed)
    }

    /// Before we know whose chat it is, only the person's waiting text is safe.
    #[test]
    fn waiting_while_loading() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Messages>())).unwrap();
        app.wait_for("text:Earlier")?;
        app.press("id:loading")?;
        app.wait_for("text:Wait for me")?;
        app.wait_for("text:Loading…")?;
        assert!(!app.screen().matches("text:Earlier")?);
        Ok(())
    }

    #[test]
    fn only_live_chat_messages_enter_not_notes_or_replay() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<BotMessages>())).unwrap();
        let count = entrances(&mut app);
        app.wait_for("text:Earlier post")?;
        assert_eq!(count(), 0);
        app.press("id:sent")?;
        app.wait_for("text:Question")?;
        assert_eq!(count(), 1);
        app.press("id:reply")?;
        assert!(!app.screen().matches("text:Start")?);
        assert_eq!(count(), 1);
        app.press("id:post")?;
        app.wait_for("text:Answer")?;
        assert_eq!(count(), 2);
        app.press("id:toggle")?;
        assert!(!app.screen().matches("text:Answer")?);
        app.press("id:chunk")?;
        app.press("id:toggle")?;
        app.wait_for("text:Answer")?;
        assert_eq!(count(), 2);
        app.press("id:reset")?;
        app.wait_for("text:Earlier post")?;
        assert_eq!(count(), 2);
        Ok(())
    }

    #[test]
    fn focusing_the_composer_does_not_animate_message_layout() -> Result<(), String> {
        use nsh_core::{EventKind, EventPayload};
        let desk = rho_mobile_core::FakeMachine::start();
        desk.save_session("trails", "Plot a route");
        let mut app = crate::tests::phone(&desk, None);
        app.wait_for("label:Plot a route")?;
        app.press("label:Plot a route")?;
        app.wait_for("text:Small · Medium")?;
        let editor = app.screen().id("id:composer")?;
        let list = app.screen().id("id:transcript")?;
        let animated = Arc::new(std::sync::Mutex::new(std::collections::HashSet::new()));
        let frames = animated.clone();
        app.observe(move |_, batch| {
            let mut animating = false;
            for item in &batch.items {
                match item {
                    MountItem::LayoutAnimation(layout) => animating = layout.update.is_some(),
                    MountItem::Frame { id, .. } if animating => {
                        frames.lock().unwrap().insert(*id);
                    }
                    _ => (),
                }
            }
        });
        app.type_text("id:composer", "cards")?;
        app.wait_for("id:settings-label")?;
        app.press("id:send")?;
        app.engine()
            .control()
            .dispatch_event(editor, EventKind::Blur, EventPayload::None);
        app.wait_for("text:/One test fails/")?;
        assert_eq!(desk.prompts("trails"), 1);
        let animated = animated.lock().unwrap();
        assert!(animated.contains(&editor));
        let mut transcript = std::collections::HashSet::from([list]);
        for node in app.screen().layout_nodes() {
            if transcript.contains(&node.parent) {
                assert!(
                    !animated.contains(&node.id),
                    "animated transcript node {node:?}"
                );
                transcript.insert(node.id);
            }
        }
        assert!(transcript.len() > 1);
        Ok(())
    }

    /// A short scroll should not cover the text being read, even with the keyboard up.
    #[test]
    fn jump_waits_for_half_a_full_page_but_new_replies_do_not() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Messages>())).unwrap();
        let size = |height| Size {
            width: px(390.),
            height,
        };
        app.set_viewport(size(px(800.)))?;
        app.wait_for("text:Earlier")?;
        let controls = px(800.)
            - app
                .screen()
                .layout("id:transcript")?
                .unwrap()
                .bounds
                .size
                .height;
        app.set_viewport(size(controls + px(400.)))?;
        app.scroll("id:transcript", px(-199.))?;
        assert!(!app.screen().matches("id:jump-latest")?);
        app.scroll("id:transcript", px(-1.))?;
        assert!(!app.screen().matches("id:jump-latest")?);
        app.scroll("id:transcript", px(-1.))?;
        app.wait_for("label:Jump to latest")?;
        app.scroll("id:transcript", px(10000.))?;
        app.set_environment("keyboard", |e| e.keyboard_height = px(200.))?;
        app.scroll("id:transcript", px(-150.))?;
        assert!(!app.screen().matches("id:jump-latest")?);
        app.scroll("id:transcript", px(-100.))?;
        app.wait_for("label:Jump to latest")?;
        app.set_viewport(size(controls + px(399.)))?;
        assert!(!app.screen().matches("id:jump-latest")?);
        app.scroll("id:transcript", px(10000.))?;
        app.press("id:sent")?;
        app.scroll("id:transcript", px(-150.))?;
        app.press("id:reply")?;
        app.wait_for("label:New reply, jump to latest")
    }

    #[test]
    fn discarding_the_only_unread_reply_clears_the_notice() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Messages>())).unwrap();
        app.wait_for("text:Earlier")?;
        app.scroll("id:transcript", px(-10000.))?;
        app.press("id:sent")?;
        app.wait_for("label:Jump to latest")?;
        app.press("id:reply")?;
        app.wait_for("text:New reply")?;
        app.press("id:discard")?;
        app.wait_for("label:Jump to latest")
    }

    #[test]
    fn only_live_messages_at_the_end_enter_once() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Messages>())).unwrap();
        let count = entrances(&mut app);
        app.wait_for("id:sent")?;
        assert_eq!(count(), 0);
        app.press("id:sent")?;
        app.wait_for("text:Question")?;
        assert_eq!(count(), 1);
        app.press("id:reply")?;
        app.wait_for("text:Start")?;
        assert_eq!(count(), 2);
        app.press("id:chunk")?;
        app.wait_for("text:Start here")?;
        app.scroll("id:transcript", px(-10000.))?;
        app.scroll("id:transcript", px(10000.))?;
        app.press("id:reset")?;
        app.scroll("id:transcript", px(-10000.))?;
        app.press("id:sent")?;
        app.scroll("id:transcript", px(10000.))?;
        app.wait_for("text:Question")?;
        assert_eq!(count(), 2);
        app.set_environment("reduce motion", |env| env.reduce_motion = true)?;
        app.press("id:reply")?;
        app.wait_for("text:Start")?;
        assert_eq!(count(), 2);
        Ok(())
    }
}
