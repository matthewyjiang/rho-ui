//! What this session and another said to each other, over the transcript and
//! the composer: opened from the line of a turn's messages
//! (`transcript/messaged.rs`), and read from the same entries, so it follows
//! them live and needs nothing of the other session.

use chrono::{DateTime, Utc};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    bubble::{Bubble, BubbleVariant},
    button::{Button, ButtonVariants as _},
    h_flex,
    message::{Message, MessageAlignment, MessageAvatar, MessageContent, MessageHeader},
    message_scroller::{MessageScroller, MessageScrollerState},
    text::TextViewState,
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    StyleRefinement, Styled as _, WeakEntity, Window,
};
use rho_ui_core::{said_with, Entry, NoticeTone, Said, SessionId};

use super::{SessionEvent, SessionView};
use crate::{
    bot_face::face,
    design::{space, CONTENT_WIDTH},
    machines::SessionKey,
    session_list::Status,
    time,
    transcript::messaged::{mark, Party, MARK},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Ours,
    Theirs,
    /// Rho's own words of the other session.
    News {
        failed: bool,
    },
}

struct Part {
    entry: usize,
    side: Side,
    at: Option<DateTime<Utc>>,
    source: SharedString,
    text: Entity<TextViewState>,
}

/// The conversation with one session, while it is open.
pub(super) struct Messages {
    other: SessionId,
    parts: Vec<Part>,
    scroller: Entity<MessageScrollerState>,
    focus: FocusHandle,
    /// What had the keyboard before: the line, which gets it back.
    before: Option<FocusHandle>,
}

impl Messages {
    /// Takes what was said since, and keeps what is laid out.
    fn sync(&mut self, entries: &[Entry], cx: &mut App) {
        let said = said_with(entries, &self.other);
        let mut kept = 0;
        for (n, (entry, at, said)) in said.iter().enumerate() {
            let (side, source) = match said {
                Said::Ours(text) => (Side::Ours, *text),
                Said::Theirs(text) => (Side::Theirs, *text),
                Said::News(notice) => {
                    let failed = notice.tone() == NoticeTone::Error;
                    let said = notice.description().unwrap_or_else(|| notice.title());
                    (Side::News { failed }, said)
                }
            };
            if let Some(part) = self.parts.get_mut(n) {
                if part.side == side && part.source == source {
                    part.entry = *entry;
                    kept = n + 1;
                    continue;
                }
                self.parts.truncate(n);
            }
            self.parts.push(Part {
                entry: *entry,
                side,
                at: *at,
                source: source.to_owned().into(),
                text: cx.new(|cx| TextViewState::markdown(source, cx)),
            });
        }
        self.parts.truncate(said.len());
        let (count, shown) = (self.parts.len(), self.scroller.read(cx).item_count());
        // The last item is what the other session does now.
        if count + 1 != shown || kept < count {
            self.scroller.update(cx, |scroller, cx| {
                scroller.splice(kept..shown.max(1), count + 1 - kept, cx);
            });
        }
    }
}

impl SessionView {
    /// Opens what was said with `other`, at the message of entry `at` or the
    /// next one to it.
    pub(super) fn open_messages(
        &mut self,
        other: SessionId,
        at: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let focus = cx.focus_handle();
        let mut messages = Messages {
            other,
            parts: Vec::new(),
            scroller: cx.new(|cx| MessageScrollerState::new(1, cx)),
            before: window.focused(cx),
            focus: focus.clone(),
        };
        messages.sync(self.session.entries(), cx);
        if let Some(first) = messages.parts.iter().position(|part| part.entry >= at) {
            messages
                .scroller
                .update(cx, |scroller, cx| scroller.scroll_to_item(first, cx));
        }
        self.messages = Some(messages);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(super) fn sync_messages(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(messages) = &mut self.messages {
            messages.sync(self.session.entries(), cx);
        }
    }

    fn close_messages(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(messages) = self.messages.take() else {
            return;
        };
        if let Some(before) = messages.before {
            window.focus(&before, cx);
        }
        cx.notify();
    }

    pub(super) fn render_messages(&self, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let messages = self.messages.as_ref()?;
        let links = self.transcript.links();
        let party = self.other_party(&messages.other, cx);
        let theme = cx.theme();
        let (own, own_name) = self.own_mark(cx);
        let key = {
            let links = links.read(cx);
            let id = messages.other.as_str();
            let id = id.rsplit_once(':').map_or(id, |(_, id)| id);
            links.session(id, cx).map_or_else(
                || SessionKey::new(links.machine().clone(), id.into()),
                |(_, row)| row.id.clone(),
            )
        };
        let pill = h_flex()
            .id("messages-between")
            .test_support()
            .aria_label(format!("{own_name} and {}", party.name))
            .max_w_full()
            .min_w_0()
            .p(space::PART)
            .pl(space::GROUP)
            .gap(space::SIBLING)
            .rounded_full()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .shadow_md()
            .text_sm()
            .child(own)
            .child(div().min_w_0().truncate().child(own_name))
            .child(
                Icon::new(Lucide::ArrowLeftRight)
                    .xsmall()
                    .flex_shrink_0()
                    .text_color(theme.muted_foreground),
            )
            .child(
                Button::new("messages-open-session")
                    .ghost()
                    .small()
                    .rounded_full()
                    .min_w_0()
                    .flex_shrink(1.)
                    .accessibility_label("Open session")
                    .tooltip("Open session")
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap(space::SIBLING)
                            .child(mark(
                                "messages-other".to_owned(),
                                &messages.other,
                                MARK,
                                links,
                                cx,
                            ))
                            .child(div().min_w_0().truncate().child(party.name))
                            .child(Icon::new(Lucide::ArrowUpRight).xsmall().flex_shrink_0()),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SessionEvent::GoToRow(key.clone()));
                    })),
            );
        let close = Button::new("messages-close")
            .outline()
            .rounded_full()
            .shadow_md()
            .label("Close")
            .on_click(cx.listener(|this, _, window, cx| this.close_messages(window, cx)));
        let view = cx.entity().downgrade();
        let list = MessageScroller::new("messages-list", messages.scroller.clone(), {
            move |ix, window, cx| Self::message_row(&view, ix, window, cx)
        })
        .with_row_style(StyleRefinement::default().pb_0())
        .with_list_style(crate::transcript::pad_row(StyleRefinement::default()).py_0())
        .jump_button(false)
        .size_full();
        let float = || {
            h_flex()
                .absolute()
                .left_0()
                .right_0()
                .px_4()
                .justify_center()
        };
        Some(
            div()
                .id("messages")
                .test_support()
                .aria_label("Messages")
                .track_focus(&messages.focus)
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.close_messages(window, cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &crate::GoBack, window, cx| {
                    this.close_messages(window, cx);
                }))
                .occlude()
                .absolute()
                .inset_0()
                .bg(theme.background)
                .child(list)
                .child(float().top(space::GROUP).child(pill))
                .child(float().bottom(space::GROUP).child(close))
                .into_any_element(),
        )
    }

    fn other_party(&self, other: &SessionId, cx: &App) -> Party {
        let called = || crate::transcript::Transcript::called(other, self.session.entries());
        Party::of(other, called, self.transcript.links(), cx)
    }

    /// This session's mark and name: its bot's, where it is one's.
    fn own_mark(&self, cx: &App) -> (AnyElement, SharedString) {
        match &self.bot.session {
            Some(bot) => (
                face(bot.face, MARK).into_any_element(),
                bot.name.clone().unwrap_or_else(|| self.title().into()),
            ),
            None => (
                mark(
                    "messages-own".to_owned(),
                    self.session.id(),
                    MARK,
                    self.transcript.links(),
                    cx,
                ),
                self.title().into(),
            ),
        }
    }

    fn message_row(view: &WeakEntity<Self>, ix: usize, _: &mut Window, cx: &mut App) -> AnyElement {
        let Some(view) = view.upgrade() else {
            return div().into_any_element();
        };
        let this = view.read(cx);
        let Some(messages) = &this.messages else {
            return div().into_any_element();
        };
        let row = div()
            .w_full()
            .max_w(CONTENT_WIDTH)
            .mx_auto()
            // Clear of the names and the button that float over the list.
            .when(ix == 0, |row| row.pt_16())
            .pb_3();
        let muted = cx.theme().muted_foreground;
        let Some(part) = messages.parts.get(ix) else {
            let status = this.other_party(&messages.other, cx).status;
            let doing = status
                .filter(|status| is_under_way(*status))
                .map(|status| aside("messages-status", status.word().into(), muted));
            return row.pb_16().children(doing).into_any_element();
        };
        let minute = |at: Option<DateTime<Utc>>| at.map(|at| at.timestamp() / 60);
        let above = ix
            .checked_sub(1)
            .and_then(|above| messages.parts.get(above));
        let when = part
            .at
            .filter(|_| above.is_none_or(|above| minute(above.at) != minute(part.at)))
            .map(|at| {
                let at = u64::try_from(at.timestamp()).unwrap_or_default();
                let now = u64::try_from(time::now_unix()).unwrap_or_default();
                let said = time::clock_beside(at, now);
                div()
                    .pb_3()
                    .child(aside(format!("said-{ix}-time"), said.into(), muted))
            });
        let said = this.render_said(ix, part, messages, cx);
        row.child(v_flex().children(when).child(said))
            .into_any_element()
    }

    fn render_said(&self, ix: usize, part: &Part, messages: &Messages, cx: &App) -> AnyElement {
        let id = format!("said-{ix}");
        let (alignment, variant, avatar) = match part.side {
            Side::News { failed } => {
                let theme = cx.theme();
                let color = if failed {
                    theme.danger
                } else {
                    theme.muted_foreground
                };
                return aside(id, part.source.clone(), color);
            }
            Side::Ours => (
                MessageAlignment::End,
                BubbleVariant::Muted,
                self.own_mark(cx).0,
            ),
            Side::Theirs => (
                MessageAlignment::Start,
                BubbleVariant::Outline,
                mark(
                    format!("{id}-mark"),
                    &messages.other,
                    MARK,
                    self.transcript.links(),
                    cx,
                ),
            ),
        };
        let name = (part.side == Side::Theirs).then(|| {
            let name = self.other_party(&messages.other, cx).name;
            MessageHeader::new().child(div().min_w_0().truncate().child(name))
        });
        let text = div()
            .id(SharedString::from(id))
            .test_support()
            .aria_label(part.source.clone())
            .child(self.transcript.said_text(&part.text, part.entry, cx));
        let bubble = Bubble::new().with_variant(variant).child(text);
        Message::new()
            .alignment(alignment)
            .avatar_slot(
                MessageAvatar::new()
                    .min_w(MARK)
                    .rounded_none()
                    .bg(gpui_kit::transparent_black())
                    .child(avatar),
            )
            .when_some(name, Message::header)
            .content(MessageContent::new().bubble(bubble))
            .into_any_element()
    }
}

/// Whether more may come of the session without another message to it.
fn is_under_way(status: Status) -> bool {
    match status {
        Status::Working(_)
        | Status::NeedsYou(_)
        | Status::Asking
        | Status::Background
        | Status::Queued(_) => true,
        Status::Watching
        | Status::Done
        | Status::CantRestore
        | Status::Failed
        | Status::Ended(_) => false,
    }
}

/// `said` in the middle, between the messages.
fn aside(id: impl Into<SharedString>, said: SharedString, color: gpui_kit::Hsla) -> AnyElement {
    h_flex()
        .id(id.into())
        .test_support()
        .aria_label(said.clone())
        .w_full()
        .justify_center()
        .text_xs()
        .text_color(color)
        .child(div().min_w_0().child(said))
        .into_any_element()
}
