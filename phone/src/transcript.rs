//! The transcript, as rho-ui's `transcript.rs` and `work.rs` draw it: the
//! person's bubbles, runs of work that fold, and replies as Markdown.

use nsh_base::{TextViewCodeAction, TextViewPart, TextViewParts, button, text_view, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{
    HandoffStage, ImageRef, Lead, Origin, SessionTimeline, TimelineRow, ToolBody, ToolFact,
    ToolKind, ToolState, ToolStep, TurnState, WorkRow, WorkStep, took_text,
};

use crate::design::{
    self, BODY, BODY_LINE, CONTENT_WIDTH, GROUP, ICON_COLUMN, Icon, PART, SIBLING, SMALL,
    SMALL_LINE, XSMALL, icon, ink, link, quiet, thought,
};

#[derive(Clone, PartialEq)]
enum Item {
    Row(TimelineRow, Option<String>),
    Chat(rho_mobile_core::BotChatRow),
    Activity(rho_mobile_core::BotChatActivity),
    Failed(String),
    Stopped,
}

// A failure before the turn starts has no row in the projection.
fn chat_footer(t: &SessionTimeline, chat: &rho_mobile_core::BotChat) -> Option<Item> {
    if chat.shows_cut(&t.state) {
        return None;
    }
    match &t.state {
        TurnState::Failed { message } => Some(Item::Failed(message.clone())),
        TurnState::Cancelled => Some(Item::Stopped),
        _ => chat.activity.map(Item::Activity),
    }
}

pub(crate) fn transcript(open: crate::session::Open, handle: ElementRef) -> impl IntoElement {
    provide_context(markdown_parts());
    view()
        .flex_1()
        .child(messages(open, handle, false))
        .child(crate::panel(
            open.details,
            "Details",
            when(open.details, move || {
                view()
                    .h(move || window().height * 0.55)
                    .child(messages(open, element_ref(), true))
            }),
        ))
}

fn messages(open: crate::session::Open, handle: ElementRef, details: bool) -> impl IntoElement {
    let timeline = open.timeline;
    let showing = signal(false);
    let steps = signal(Vec::new());
    let count = move || {
        timeline.with(|t| {
            t.as_ref().map_or(0, |t| {
                if !details && let Some(chat) = &t.bot_chat {
                    return chat.rows.len() + usize::from(chat_footer(t, chat).is_some());
                }
                t.rows.len()
                    + usize::from(matches!(
                        t.state,
                        TurnState::Failed { .. } | TurnState::Cancelled
                    ))
            })
        })
    };
    let rows = list(count, move |at| {
        let item = computed(move || {
            timeline.with(|t| {
                let t = t.as_ref()?;
                let index = at.index();
                if !details && let Some(chat) = &t.bot_chat {
                    return chat
                        .rows
                        .get(index)
                        .cloned()
                        .map(Item::Chat)
                        .or_else(|| chat_footer(t, chat));
                }
                if let Some(row) = t.rows.get(index) {
                    return Some(Item::Row(row.clone(), took(t, index)));
                }
                match &t.state {
                    TurnState::Failed { message } => Some(Item::Failed(message.clone())),
                    TurnState::Cancelled => Some(Item::Stopped),
                    _ => None,
                }
            })
        });
        view().px_4().items_center().child(dynamic(move || {
            let body = match item.get()? {
                Item::Row(
                    TimelineRow::Wake {
                        explained: true, ..
                    },
                    _,
                ) => return None,
                Item::Row(TimelineRow::Surface { surface, call, .. }, _)
                    if !open
                        .surfaces
                        .with(|calls| calls.get(&surface) == Some(&call)) =>
                {
                    return None;
                }
                Item::Chat(row) => crate::bot_chat::draw(row, open, showing, steps)?,
                Item::Activity(activity) => crate::bot_chat::activity(activity),
                Item::Row(row, took) => draw(row, took, showing, steps),
                Item::Failed(message) => {
                    line(Icon::Failed, format!("Failed · {message}")).into_element()
                }
                Item::Stopped => line(Icon::Stopped, "Stopped".into()).into_element(),
            };
            Some(view().w_full().max_w(CONTENT_WIDTH).pb(GROUP).child(body))
        }))
    })
    .element_ref(&handle)
    .keys(move || {
        let start =
            if !details && timeline.with(|t| t.as_ref().is_some_and(|t| t.bot_chat.is_some())) {
                open.chat_first.get()
            } else {
                open.first.get()
            };
        start..start + count() as i64
    })
    .on_load_more_at_start(move || open.earlier())
    .initial_scroll_at_end()
    .follow_end(px(40.0))
    .keyboard_dismiss_mode(KeyboardDismissMode::Interactive)
    .estimated_item_size(px(120.0))
    .content_padding_top(px(16.0))
    .test_id(if details {
        "chat-transcript"
    } else {
        "transcript"
    })
    .flex_1();
    let details = scroll()
        .h(move || window().height * 0.55)
        .child(dynamic(move || {
            steps.with(|items| view().children(items.iter().map(step)))
        }));
    view()
        .flex_1()
        .child(rows)
        .child(crate::panel(showing, "Work", details))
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

pub(crate) fn draw(
    row: TimelineRow,
    took: Option<String>,
    showing: Signal<bool>,
    steps: Signal<Vec<WorkStep>>,
) -> AnyElement {
    match row {
        TimelineRow::User {
            text,
            images,
            origin,
            ..
        } => {
            let mut message = view().gap(SIBLING);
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
            for image in images {
                let name = match image {
                    ImageRef::Held { index, .. } => format!("Image {}", index + 1),
                    ImageRef::File { src, .. } => src,
                    ImageRef::Surface { surface, .. } => surface,
                };
                message = message.child(line(Icon::Read, name));
            }
            message.into_element()
        }
        TimelineRow::Agent { text, .. } => reply(text).into_element(),
        TimelineRow::Work(work) => run(work, took, showing, steps).into_element(),
        TimelineRow::Notice { lines, detail, .. } => {
            let title = view().children(
                lines
                    .into_iter()
                    .map(|notice| line(Icon::Mark, notice.text)),
            );
            if let Some(detail) = detail {
                let expanded = signal(false);
                view()
                    .gap(SIBLING)
                    .child(
                        button()
                            .test_id("notice")
                            .min_h(px(44.0))
                            .active(|s| s.opacity(0.65))
                            .flex_row()
                            .items_center()
                            .on_press(move || expanded.update(|v| *v = !*v))
                            .child(title.flex_1())
                            .child(
                                when(expanded, || icon(Icon::Open, 16.0, quiet))
                                    .otherwise(|| icon(Icon::Folded, 16.0, quiet)),
                            ),
                    )
                    .child(when(expanded, move || reply(detail.clone())))
                    .into_element()
            } else {
                title.into_element()
            }
        }
        TimelineRow::Compaction { before, after, .. } => line(
            Icon::Think,
            format!("Compacted · {before} to {after} messages"),
        )
        .into_element(),
        TimelineRow::Handoff(row) => {
            let name = row.to.name;
            let (glyph, label) = match row.stage {
                HandoffStage::Running => (Icon::Think, format!("Handing off to {name}")),
                HandoffStage::Done { .. } => (Icon::Other, format!("Handed off to {name}")),
                HandoffStage::Failed { reason, .. } => {
                    (Icon::Failed, format!("Handoff failed · {reason}"))
                }
            };
            line(glyph, label).into_element()
        }
        TimelineRow::Child { label, .. } => view()
            .rounded(GROUP)
            .p(GROUP)
            .border_1()
            .border_color(|| theme().border)
            .child(line(Icon::Sessions, label))
            .into_element(),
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
    view().flex_row().justify_end().child(
        view()
            .max_w(relative(0.86))
            .px(GROUP)
            .py(SIBLING)
            .rounded(px(12.0))
            .bg(move || theme().muted)
            .child(
                text_view()
                    .markdown(markdown)
                    .options(nsh_base::MarkdownOptions {
                        preserve_line_breaks: true,
                        ..Default::default()
                    })
                    .selectable(true)
                    .text_size(BODY)
                    .line_height(SMALL_LINE)
                    .text_color(ink),
            ),
    )
}

pub(crate) fn reply(markdown: String) -> impl IntoElement {
    text_view()
        .markdown(markdown)
        .selectable(true)
        .code_block_actions(vec![
            TextViewCodeAction::new("copy").with_label("Copy code"),
        ])
        .gap(px(16.0))
        .text_size(BODY)
        .line_height(BODY_LINE)
        .text_color(ink)
}

fn run(
    work: WorkRow,
    took: Option<String>,
    showing: Signal<bool>,
    steps: Signal<Vec<WorkStep>>,
) -> impl IntoElement {
    let count = work.steps.len();
    let mut label = if count == 1 {
        work.summary.text
    } else {
        format!("{count} steps")
    };
    if let Some(took) = took {
        label.push_str(&format!(" · {took}"));
    }
    let failed = work
        .steps
        .iter()
        .filter(|step| matches!(step, WorkStep::Tool(tool) if tool.status == ToolState::Failed))
        .count();
    button()
        .test_id("work-summary")
        .active(|s| s.opacity(0.6))
        .flex_row()
        .items_center()
        .gap(SIBLING)
        .min_h(px(48.0))
        .on_press(move || {
            dismiss_keyboard();
            steps.set(work.steps.clone());
            showing.set(true);
        })
        .child(icon(Icon::Execute, 18.0, quiet))
        .child(text(label).text_size(BODY).text_color(quiet).flex_1())
        .child(when(failed > 0, move || {
            text(format!("{failed} failed"))
                .text_color(design::removed)
                .text_size(SMALL)
        }))
        .child(icon(Icon::Folded, 18.0, quiet))
}

fn step(step: &WorkStep) -> AnyElement {
    let expanded = signal(false);
    let (mark, color, label, body, facts) = match step {
        WorkStep::Thought { line, text, .. } => (
            Icon::Think,
            thought as fn() -> AdaptiveColor,
            line,
            text.clone(),
            &[][..],
        ),
        WorkStep::Tool(tool) => {
            let (mark, color) = tool_icon(tool);
            let mut details = Vec::new();
            if let Some(title) = &tool.title {
                details.push(title.clone());
            }
            for fact in &tool.facts {
                if let ToolFact::Error(note) | ToolFact::Note(note) = fact {
                    details.push(note.clone());
                }
            }
            match &tool.body {
                ToolBody::Text { text }
                | ToolBody::Code { text, .. }
                | ToolBody::Markdown { text } => details.push(text.clone()),
                ToolBody::None | ToolBody::Search { .. } => {}
            }
            for diff in &tool.diffs {
                details.push(diff.patch.clone());
            }
            (
                mark,
                color,
                &tool.line,
                details.join("\n"),
                tool.facts.as_slice(),
            )
        }
    };
    let line = view()
        .flex_row()
        .items_center()
        .gap(PART)
        .min_h(px(48.0))
        .child(column(mark, color))
        .child(
            text(label.clone())
                .number_of_lines(if body.is_empty() { 0 } else { 1 })
                .text_size(SMALL)
                .text_color(ink)
                .flex_1(),
        )
        .children(facts.iter().filter_map(fact));
    if body.is_empty() {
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
        .child(when(expanded, move || {
            view()
                .ml(ICON_COLUMN)
                .p(SIBLING)
                .rounded(px(8.0))
                .bg(move || theme().secondary)
                .child(
                    text(body.clone())
                        .font_family("monospace")
                        .text_size(SMALL)
                        .text_color(ink)
                        .select_text(),
                )
        }))
        .into_element()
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

/// How Markdown's parts look, after rho-ui's `message_style`.
fn markdown_parts() -> TextViewParts {
    TextViewParts::new()
        .part(TextViewPart::Strong, |s| s.font_weight(FontWeight::BOLD))
        .part(TextViewPart::Code, |s| {
            s.bg(theme().accent).rounded(px(4.0))
        })
        .part(TextViewPart::Link, |s| s.text_color(link()))
        .part(TextViewPart::CodeBlock, |s| {
            s.bg(theme().muted).border(px(0.0)).rounded(px(6.0))
        })
        .part(TextViewPart::CodeBlockCode, |s| {
            s.px(px(18.0))
                .pt(px(26.0))
                .pb(px(21.0))
                .text_size(px(13.0))
                .line_height(px(22.0))
        })
}
