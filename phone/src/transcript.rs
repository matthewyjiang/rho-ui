//! The transcript, as rho-ui's `transcript.rs` and `work.rs` draw it: the
//! person's bubbles, runs of work that fold, and replies as Markdown.

mod events;
pub(crate) mod video;

use nsh_base::{TextViewCodeAction, TextViewPart, TextViewParts, button, text_view, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{
    BotChatRow, DeferredOutput, FileDiff, Lead, Origin, OutputKind, SearchLine, SessionTimeline,
    TimelineRow, ToolBody, ToolFact, ToolKind, ToolState, ToolStep, TurnState, WorkRow, WorkStep,
    took_text,
};

use crate::design::{
    self, BODY, CONTENT_WIDTH, GROUP, ICON_COLUMN, Icon, PART, SIBLING, SMALL, XSMALL, icon, ink,
    quiet, thought,
};
use crate::session::History;

mod conversation;

const FOLLOW: Points = px(40.0);

/// Opens a child session on the same machine, onto the existing children stack.
#[derive(Clone, Copy)]
pub(crate) struct OpenChild(pub Stored<Box<dyn Fn(String, String)>>);

impl OpenChild {
    pub(crate) fn new(open: impl Fn(String, String) + 'static) -> Self {
        Self(stored(Box::new(open)))
    }

    pub(crate) fn visit(self, id: String, title: String) {
        self.0.with(|open| open(id, title));
    }
}

#[derive(Clone, Copy)]
struct ReplyStreaming(Memo<bool>);

#[derive(Clone, Default)]
pub(crate) struct Arrivals {
    jump: Jump,
    pub pending: Vec<u32>,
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
        } else if direct && before.bot_chat.is_none() {
            let added = before.rows.len().saturating_sub(change.rows_from as usize);
            for (entry, sent) in change.rows.iter().skip(added).filter_map(message) {
                self.arrived(entry, sent);
            }
        }
    }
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

fn row_space(previous: Option<&TimelineRow>, item: &Item) -> Points {
    let gap = match (previous, item) {
        (_, Item::Row(TimelineRow::User { origin: None, .. }, _) | Item::Waiting(_)) => px(24.),
        (Some(TimelineRow::User { origin: None, .. }) | None, _) => px(14.),
        _ => GROUP,
    };
    if matches!(previous, Some(TimelineRow::Work(_)))
        || matches!(item, Item::Row(TimelineRow::Work(_), _))
    {
        gap - GROUP
    } else {
        gap
    }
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
    let visible = move || {
        if !details && open.has_bot_chat.get() {
            return open.chat_count.get() + usize::from(open.chat_has_footer.get());
        }
        if waiting() {
            return 0;
        }
        open.row_count.get()
            + usize::from(matches!(
                open.turn_state.get(),
                TurnState::Failed { .. } | TurnState::Cancelled
            ))
    };
    let count = move || {
        if !open.has_timeline.get() {
            return 0;
        }
        visible()
            + open.waiting_count.get()
            + timeline.with_untracked(|t| {
                t.as_ref()
                    .and_then(|t| open.unlisted(&t.composing.waiting))
                    .is_some() as usize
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
    }
    let loading = computed(move || {
        !details
            && match open.has_timeline.get() {
                false => open.error.with(String::is_empty),
                true => !open.has_bot_chat.get() && waiting(),
            }
    });
    let older = computed(move || {
        open.epoch.get();
        open.history.get();
        if open.detached.get() || loading.get() {
            return None;
        }
        timeline.with_untracked(|t| {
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
        let rev = signal(0u64);
        let watched = stored(None::<(bool, i64)>);
        let row_key = computed(move || {
            open.epoch.get();
            let chat = !details && open.has_bot_chat.get();
            let start = if chat {
                open.chat_first.get()
            } else {
                open.first.get()
            };
            (chat, start + at.index() as i64)
        });
        effect(move || {
            let next = row_key.get();
            if let Some(prev) = watched.get()
                && prev != next
            {
                open.unwatch_row(prev.0, prev.1, rev);
            }
            if watched.get() != Some(next) {
                open.watch_row(next.0, next.1, rev);
                watched.replace(Some(next));
            }
        });
        cleanup(move || {
            if let Some((chat, key)) = watched.get() {
                open.unwatch_row(chat, key, rev);
            }
        });
        let item = computed(move || {
            rev.get();
            open.epoch.get();
            timeline.with_untracked(|t| {
                let t = t.as_ref()?;
                let index = at.index();
                if let Some(i) = index.checked_sub(visible()) {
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
        let space = computed(move || {
            rev.get();
            timeline.with_untracked(|t| {
                let Some(t) = t else { return GROUP };
                if !details && let Some(chat) = &t.bot_chat {
                    let index = at.index();
                    let previous = index.checked_sub(1).and_then(|i| chat.rows.get(i));
                    return match (previous, chat.rows.get(index)) {
                        (Some(BotChatRow::Person { .. }), Some(BotChatRow::Person { .. }))
                        | (Some(BotChatRow::Post { .. }), Some(BotChatRow::Post { .. })) => PART,
                        _ => px(14.),
                    };
                }
                let previous = at.index().checked_sub(1).and_then(|i| t.rows.get(i));
                item.with(|item| {
                    item.as_ref()
                        .map_or(GROUP, |item| row_space(previous, item))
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
                Some(Item::Row(row, _)) => message(row),
                Some(Item::Chat(BotChatRow::Person { entry, .. })) => Some((*entry, true)),
                Some(Item::Chat(BotChatRow::Post { entry, .. })) => Some((*entry, false)),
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
        let in_chat = computed(move || !details && open.has_bot_chat.get());
        let streaming = computed(move || {
            let (chat, key) = row_key.get();
            open.is_streaming_key(chat, key)
        });
        provide_context(ReplyStreaming(streaming));
        dynamic(move || {
            let mut entrance = None;
            if let Some((entry, sent)) = identity.get() {
                open.arrivals.update(|a| {
                    if let Some(index) = a.pending.iter().position(|id| *id == entry) {
                        a.pending.swap_remove(index);
                        entrance = Some(sent);
                    }
                });
            }
            let mut cell = view()
                .pl(|| safe_area().left + px(16.))
                .pr(|| safe_area().right + px(16.))
                .items_center();
            if let Some(sent) = entrance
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
            cell.child(dynamic(move || {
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
                            provide_context(
                                markdown_parts()
                                    .part(TextViewPart::CodeBlock, |s| s.bg(|| theme().background)),
                            );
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
                        let content = text(message.clone())
                            .text_size(BODY)
                            .line_height(px(22.))
                            .text_color(quiet);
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
            }))
        })
    })
    .element_ref(&handle)
    .on_scroll_drag_start(move |_: &Point<Points>| search.cancel())
    .translate_y(move || open.menu.shift())
    .when(!reduce_motion(), |v| {
        v.transition_transform()
            .duration(crate::bot_chat::actions::MENU_MS)
    })
    .key_at(move |i| {
        let start = if !details && open.has_bot_chat.get() {
            open.chat_first.get()
        } else {
            open.first.get()
        };
        start + i as i64
    })
    .on_viewable_items_change(move |rows: &ViewableItems| {
        if !details {
            open.surfaces.visible.set(rows.viewable);
        }
    })
    .header(dynamic(move || {
        if open.detached.get() || (!loading.get() && older.get().is_none()) {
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
    view()
        .flex_1()
        .overflow_hidden()
        .child(rows)
        .children(main.then(|| jump(open, handle, show_arrow)))
        .child(when(showing, move || {
            let details = scroll()
                .h(move || window().height * 0.55)
                .child(dynamic(move || {
                    steps.with(|items| view().children(items.iter().map(step)))
                }));
            crate::panel(showing, "Work", details)
        }))
        .child(conversation.sheet())
        .children(main.then(|| status_bar(open)))
}

fn status_bar(open: crate::session::Open) -> impl IntoElement {
    let reason = computed(move || open.closed_reason());
    let reconnect = computed(move || {
        open.detached.get()
            || matches!(open.turn_state.get(), TurnState::NotRestored { .. })
            || matches!(
                open.writer(),
                rho_mobile_core::SessionWriter::Ended { continuable: false }
            )
    });
    when(
        move || reason.get().is_some(),
        move || {
            view()
                .px_4()
                .pt(SIBLING)
                .pb(SIBLING)
                .border_t_1()
                .border_color(|| theme().border)
                .flex_row()
                .items_center()
                .gap(SIBLING)
                .child(
                    text(move || reason.get().unwrap_or_default())
                        .flex_1()
                        .text_size(SMALL)
                        .text_color(quiet)
                        .number_of_lines(2),
                )
                .child(when(
                    move || reconnect.get(),
                    move || {
                        button()
                            .test_id("reconnect")
                            .accessibility_label("Reconnect")
                            .min_h(px(44.0))
                            .px(GROUP)
                            .rounded(GROUP)
                            .bg(|| theme().primary)
                            .active(|s| s.opacity(0.8))
                            .justify_center()
                            .items_center()
                            .on_press(move || open.reconnect())
                            .child(
                                text("Reconnect")
                                    .text_size(SMALL)
                                    .text_color(|| theme().primary_foreground),
                            )
                    },
                ))
        },
    )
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
        .bottom(move || {
            if state.get() == Jump::Away && !open.writable() {
                GROUP + (safe_area().bottom - keyboard_height()).max(px(0.))
            } else {
                GROUP
            }
        })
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
        TimelineRow::Child { label, session, .. } => child_row(label, session),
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
        view()
            .max_w(relative(0.86))
            .px(px(14.))
            .py(SIBLING)
            .rounded(px(18.))
            .bg(design::chat_fill)
            .child(content),
    )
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
    let streaming = use_context::<ReplyStreaming>();
    crate::images::markdown(text_view())
        .markdown(move || Some(SharedString::from(markdown.get())))
        .options(move || nsh_base::MarkdownOptions {
            streaming: streaming.is_some_and(|flag| flag.0.get()),
            ..Default::default()
        })
        .classes(nsh_base::TextViewClasses {
            link: Some("text-link underline decoration-link".into()),
            ..Default::default()
        })
}

fn child_row(label: String, session: Option<String>) -> AnyElement {
    let Some(id) = session else {
        return line(Icon::Sessions, label).into_element();
    };
    let Some(open_child) = use_context::<OpenChild>() else {
        return line(Icon::Sessions, label).into_element();
    };
    let title = label.clone();
    button()
        .test_id("child-row")
        .accessibility_label(label.clone())
        .min_h(px(44.))
        .on_press(move || open_child.visit(id.clone(), title.clone()))
        .child(line(Icon::Sessions, label))
        .into_element()
}

/// Text that won't change while it shows.
pub(crate) fn still(text: String) -> Memo<String> {
    computed(move || text.clone())
}

fn filled_markdown(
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

pub(crate) fn bot_reply(markdown: String) -> impl IntoElement {
    video::reply(still(markdown), |text| {
        filled_markdown(text, design::bot_fill)
    })
}

fn answer(view: nsh_base::TextViewElement) -> impl IntoElement {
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

#[derive(Clone)]
enum StepContent {
    Thought(String),
    Tool {
        title: Option<String>,
        notes: Vec<(bool, String)>,
        body: ToolBody,
        diffs: Vec<FileDiff>,
        deferred: Vec<DeferredOutput>,
    },
}

impl StepContent {
    fn is_empty(&self) -> bool {
        match self {
            Self::Thought(text) => text.is_empty(),
            Self::Tool {
                title,
                notes,
                body,
                diffs,
                deferred,
            } => {
                let body_empty = match body {
                    ToolBody::None => true,
                    ToolBody::Text { text }
                    | ToolBody::Code { text, .. }
                    | ToolBody::Markdown { text } => text.is_empty(),
                    ToolBody::Search { lines } => lines.is_empty(),
                };
                title.is_none()
                    && notes.is_empty()
                    && body_empty
                    && diffs.is_empty()
                    && deferred.is_empty()
            }
        }
    }
}

fn step(step: &WorkStep) -> AnyElement {
    let expanded = signal(false);
    let (mark, color, label, content, facts) = match step {
        WorkStep::Thought { line, text, .. } => (
            Icon::Think,
            thought as fn() -> AdaptiveColor,
            line,
            StepContent::Thought(text.clone()),
            &[][..],
        ),
        WorkStep::Tool(tool) => {
            let (mark, color) = tool_icon(tool);
            let notes = tool
                .facts
                .iter()
                .filter_map(|fact| match fact {
                    ToolFact::Error(note) => Some((true, note.clone())),
                    ToolFact::Note(note) => Some((false, note.clone())),
                    ToolFact::Changed { .. } | ToolFact::Stat(_) => None,
                })
                .collect();
            (
                mark,
                color,
                &tool.line,
                StepContent::Tool {
                    title: tool.title.clone(),
                    notes,
                    body: tool.body.clone(),
                    diffs: tool.diffs.clone(),
                    deferred: tool.deferred.clone(),
                },
                tool.facts.as_slice(),
            )
        }
    };
    let empty = content.is_empty();
    let line = view()
        .flex_row()
        .items_center()
        .gap(PART)
        .min_h(px(48.0))
        .child(column(mark, color))
        .child(
            text(label.clone())
                .number_of_lines(if empty { 0 } else { 1 })
                .text_size(SMALL)
                .text_color(ink)
                .flex_1(),
        )
        .children(facts.iter().filter_map(fact));
    if empty {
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
                        when(expanded, || icon(Icon::Open, 18.0, quiet))
                            .otherwise(|| icon(Icon::Folded, 18.0, quiet)),
                    ),
                ),
        )
        .child(when(expanded, move || render_step_content(&content)))
        .into_element()
}

fn render_step_content(content: &StepContent) -> AnyElement {
    let mut box_view = view()
        .ml(ICON_COLUMN)
        .p(SIBLING)
        .gap(SIBLING)
        .rounded(px(8.0))
        .bg(move || theme().secondary);
    match content {
        StepContent::Thought(text) => {
            box_view = box_view.child(reply(text.clone()));
        }
        StepContent::Tool {
            title,
            notes,
            body,
            diffs,
            deferred,
        } => {
            if let Some(title) = title {
                box_view = box_view.child(
                    text(title.clone())
                        .font_family("monospace")
                        .text_size(SMALL)
                        .text_color(ink)
                        .select_text(),
                );
            }
            for (is_error, note) in notes {
                let is_error = *is_error;
                box_view = box_view.child(
                    text(note.clone())
                        .text_size(SMALL)
                        .text_color(move || {
                            if is_error {
                                theme().destructive
                            } else {
                                quiet()
                            }
                        })
                        .select_text(),
                );
            }
            match body {
                ToolBody::None => {}
                ToolBody::Text { text: body } | ToolBody::Code { text: body, .. } => {
                    if !body.is_empty() {
                        box_view = box_view.child(
                            text(body.clone())
                                .font_family("monospace")
                                .text_size(SMALL)
                                .text_color(ink)
                                .select_text(),
                        );
                    }
                }
                ToolBody::Markdown { text } => {
                    if !text.is_empty() {
                        box_view = box_view.child(reply(text.clone()));
                    }
                }
                ToolBody::Search { lines } => {
                    if !lines.is_empty() {
                        box_view = box_view.child(search_lines(lines));
                    }
                }
            }
            for diff in diffs {
                box_view = box_view.child(diff_patch(diff));
            }
            for item in deferred {
                let kind = match item.kind {
                    OutputKind::Text => "Output",
                    OutputKind::Image => "Image",
                    OutputKind::Diff => "Diff",
                };
                box_view =
                    box_view.child(line(Icon::Other, format!("{kind} · {} bytes", item.bytes)));
            }
        }
    }
    box_view.into_element()
}

fn search_lines(lines: &[SearchLine]) -> impl IntoElement {
    let mut rows = view().gap(PART);
    for entry in lines {
        match entry {
            SearchLine::File { path } => {
                rows = rows.child(
                    text(path.clone())
                        .text_size(SMALL)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink),
                );
            }
            SearchLine::Hit {
                line: number,
                text: content,
                ..
            } => {
                rows = rows.child(
                    view()
                        .flex_row()
                        .gap(PART)
                        .child(
                            text(number.to_string())
                                .font_family("monospace")
                                .text_size(SMALL)
                                .text_color(quiet)
                                .flex_shrink_0(),
                        )
                        .child(
                            text(content.clone())
                                .font_family("monospace")
                                .text_size(SMALL)
                                .text_color(ink)
                                .flex_1()
                                .truncate(),
                        ),
                );
            }
            SearchLine::Note { text: note } => {
                rows = rows.child(text(note.clone()).text_size(SMALL).text_color(quiet));
            }
        }
    }
    rows
}

fn diff_patch(diff: &FileDiff) -> impl IntoElement {
    let mut rows = view().gap(px(2.));
    rows = rows.child(
        text(diff.path.clone())
            .text_size(SMALL)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(ink),
    );
    for line in diff.patch.lines() {
        let color = if line.starts_with('+') && !line.starts_with("+++") {
            design::added
        } else if line.starts_with('-') && !line.starts_with("---") {
            design::removed
        } else {
            quiet
        };
        rows = rows.child(
            text(line.to_owned())
                .font_family("monospace")
                .text_size(SMALL)
                .text_color(color),
        );
    }
    rows
}

fn column(which: Icon, color: fn() -> AdaptiveColor) -> impl IntoElement {
    view()
        .w(ICON_COLUMN)
        .items_center()
        .flex_shrink_0()
        .child(icon(which, 14.0, color))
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
    let page = color(theme().background);
    let fill = theme().secondary;
    if page.contrast_ratio(page.blend(color(fill))) < 1.08 {
        design::chat_fill()
    } else {
        fill
    }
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
        BotChat, Client, ClientEvent, Composing, FileDiff, Lead, Resume, SearchLine, SessionWriter,
        TimelineChange, ToolBody, ToolFact, ToolKind, ToolState, ToolStep, WorkRow, WorkStep,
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
                        open.publish_timeline();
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

    /// A later chunk of the same reply must update the mounted cell in place.
    #[test]
    fn streaming_chunk_updates_text_without_creating_new_cell() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Messages>())).unwrap();
        app.wait_for("id:sent")?;
        app.press("id:sent")?;
        app.wait_for("text:Question")?;
        app.press("id:reply")?;
        app.wait_for("text:Start")?;
        let deleted = Arc::new(AtomicUsize::new(0));
        let counter = deleted.clone();
        app.observe(move |_, batch| {
            for item in &batch.items {
                if matches!(item, MountItem::Delete { .. }) {
                    counter.fetch_add(1, Ordering::Relaxed);
                }
            }
        });
        app.press("id:chunk")?;
        app.wait_for("text:Start here")?;
        assert_eq!(
            deleted.load(Ordering::Relaxed),
            0,
            "streaming chunk tore down existing nodes instead of updating in place"
        );
        Ok(())
    }

    #[component]
    fn ToolsAndClosed() -> impl IntoElement {
        crate::palette::install();
        let open = Open::new(
            signal_with(Arc::new(Client::new()), SignalEquals::Never),
            "desk".into(),
            "demo".into(),
        );
        open.messaging.set(rho_mobile_core::Messaging::Direct);
        open.apply(ClientEvent::TimelineReplaced {
            machine: "desk".into(),
            session: "demo".into(),
            resume: Resume::Reset,
            timeline: SessionTimeline {
                rows: vec![
                    TimelineRow::Work(WorkRow {
                        entry: 0,
                        summary: rho_mobile_core::Summary {
                            text: "Searched and edited".into(),
                            lead: Some(Lead::Tool(ToolKind::Search)),
                        },
                        worst_ending: None,
                        steps: vec![
                            WorkStep::Tool(ToolStep {
                                recipient: None,
                                entry: 1,
                                line: "rg".into(),
                                title: Some("rg needle".into()),
                                lead: Lead::Tool(ToolKind::Search),
                                status: ToolState::Done,
                                facts: vec![ToolFact::Note("3 matches".into())],
                                body: ToolBody::Search {
                                    lines: vec![
                                        SearchLine::File {
                                            path: "src/lib.rs".into(),
                                        },
                                        SearchLine::Hit {
                                            line: 42,
                                            text: "fn needle() {}".into(),
                                            matches: vec![],
                                        },
                                        SearchLine::Note {
                                            text: "truncated".into(),
                                        },
                                    ],
                                },
                                diffs: vec![FileDiff {
                                    path: "src/lib.rs".into(),
                                    patch: "@@ -1,1 +1,2 @@\n-old line\n+new line".into(),
                                }],
                                images: vec![],
                                deferred: vec![rho_mobile_core::DeferredOutput {
                                    kind: rho_mobile_core::OutputKind::Text,
                                    bytes: 2048,
                                }],
                                has_details: true,
                            }),
                            WorkStep::Tool(ToolStep {
                                recipient: None,
                                entry: 2,
                                line: "doc".into(),
                                title: Some("README".into()),
                                lead: Lead::Tool(ToolKind::Read),
                                status: ToolState::Done,
                                facts: vec![],
                                body: ToolBody::Markdown {
                                    text: "**Rendered markdown**".into(),
                                },
                                diffs: vec![],
                                images: vec![],
                                deferred: vec![],
                                has_details: true,
                            }),
                        ],
                    }),
                    TimelineRow::Child {
                        entry: 3,
                        label: "Explore workspace".into(),
                        run: None,
                        session: Some("explore".into()),
                        status: Some(ToolState::Running),
                        result: None,
                    },
                ],
                bot_chat: None,
                turns: vec![],
                state: TurnState::NotRestored {
                    message: "session closed: lost".into(),
                },
                earlier: None,
                inputs: vec![],
                composing: Composing {
                    queued: None,
                    waiting: vec![],
                    handing_off: false,
                    writer: SessionWriter::Ended { continuable: false },
                    agent: None,
                    model: None,
                    reasoning: None,
                    context: None,
                },
            },
        });
        view()
            .flex_1()
            .child(super::transcript(open, element_ref()))
    }

    /// Search hits, Markdown, diffs and deferred output open under Work, and a
    /// session that did not restore offers Reconnect.
    #[test]
    fn not_restored_work_search_diffs_and_child_card() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<ToolsAndClosed>())).unwrap();
        app.wait_for("text:session closed: lost")?;
        app.wait_for("id:reconnect")?;
        app.wait_for("text:Explore workspace")?;
        app.press("id:work-summary")?;
        app.wait_for("text:rg")?;
        app.press("label:rg")?;
        app.wait_for("text:src/lib.rs")?;
        app.wait_for("text:fn needle() {}")?;
        app.wait_for("text:+new line")?;
        app.wait_for("text:Output · 2048 bytes")?;
        app.press("label:doc")?;
        app.wait_for("text:Rendered markdown")?;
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
