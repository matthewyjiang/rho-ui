//! What this session and another said to each other, over the transcript:
//! opened from the line of a turn's messages (`transcript/messaged.rs`) or
//! a started session's card, and read from the same entries, so it follows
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
    div, AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled, Window,
};
use rho_ui_core::{said_with, Entry, Said, SessionId, Side};

use super::{SessionEvent, SessionView};
use crate::{
    design::{space, CONTENT_WIDTH},
    time,
    transcript::{
        messaged::{aside, mark, Party, MARK},
        Transcript,
    },
};

struct Part {
    entry: usize,
    side: Side,
    at: Option<DateTime<Utc>>,
    source: SharedString,
    text: Entity<TextViewState>,
}

/// Design trial: what news entry `at` brought, each time, and what this
/// session answered.
fn said_of(entries: &[Entry], at: usize) -> Vec<Said<'_>> {
    let subject = |entry: &Entry| match entry {
        Entry::Notice(notice) => notice.items().first().map(|item| item.subject.clone()),
        _ => None,
    };
    let about = subject(&entries[at]);
    let mut said = Vec::new();
    for (ix, entry) in entries.iter().enumerate() {
        let Entry::Notice(notice) = entry else {
            continue;
        };
        if ix != at && (about.is_none() || subject(entry) != about) {
            continue;
        }
        said.push(Said {
            entry: ix,
            at: notice.arrived(),
            side: Side::Theirs,
            text: notice.description().unwrap_or_else(|| notice.title()),
        });
        let opens = |entry: &Entry| matches!(entry, Entry::Wake(_) | Entry::User(_));
        let after = &entries[ix + 1..];
        let quiet = after
            .iter()
            .take_while(|entry| matches!(entry, Entry::Notice(_)))
            .count();
        let from = quiet + usize::from(after.get(quiet).is_some_and(opens));
        let turn = after[from..]
            .iter()
            .take_while(|entry| !opens(entry))
            .enumerate();
        let answer = turn.filter_map(|(n, entry)| match entry {
            Entry::Agent(message) if !message.text().trim().is_empty() => Some((n, message)),
            _ => None,
        });
        if let Some((n, message)) = answer.last() {
            said.push(Said {
                entry: ix + 1 + from + n,
                at: message.arrived(),
                side: Side::Ours,
                text: message.text(),
            });
        }
    }
    said
}

/// The conversation with one session, while it is open.
pub(super) struct Messages {
    other: SessionId,
    /// Design trial: the news it shows instead.
    news: Option<usize>,
    parts: Vec<Part>,
    scroller: Entity<MessageScrollerState>,
    pub(super) focus: FocusHandle,
    /// What had the keyboard before: the line, which gets it back.
    before: Option<FocusHandle>,
}

impl Messages {
    /// Takes what was said since, and keeps what is laid out.
    fn sync(&mut self, entries: &[Entry], cx: &mut App) {
        let said = match self.news {
            Some(at) => said_of(entries, at),
            None => said_with(entries, &self.other),
        };
        let kept = (self.parts.iter().zip(&said))
            .take_while(|(a, b)| (a.side, a.at, &*a.source) == (b.side, b.at, b.text))
            .count();
        self.parts.truncate(kept);
        for (part, said) in self.parts.iter_mut().zip(&said) {
            part.entry = said.entry;
        }
        self.parts.extend(said[kept..].iter().map(|said| Part {
            entry: said.entry,
            side: said.side,
            at: said.at,
            source: said.text.to_owned().into(),
            text: cx.new(|cx| TextViewState::markdown(said.text, cx)),
        }));
        let (count, shown) = (self.parts.len(), self.scroller.read(cx).item_count());
        // The last item is what the other session does now.
        if count + 1 != shown || kept < count {
            self.scroller.update(cx, |scroller, cx| {
                scroller.splice(kept..shown, count + 1 - kept, cx);
            });
        }
    }

    /// Scrolls `distance` down, or up: from a message's top, to the one
    /// before it.
    pub(super) fn scroll(&self, distance: Pixels, cx: &mut App) {
        self.scroller.update(cx, |scroller, cx| {
            let mut top = scroller.logical_scroll_top();
            if top.offset_in_item == Pixels::ZERO && distance < Pixels::ZERO {
                top.item_ix = top.item_ix.saturating_sub(1);
            }
            top.offset_in_item = (top.offset_in_item + distance).max(Pixels::ZERO);
            scroller.scroll_to_offset(top, cx);
        });
    }
}

impl SessionView {
    /// Design trial: opens what the news of entry `at` says.
    pub(super) fn open_news(&mut self, at: usize, window: &mut Window, cx: &mut Context<'_, Self>) {
        let own = self.session.id().clone();
        self.open_with(own, Some(at), at, window, cx);
    }

    /// Opens what was said with `other`, at the message of entry `at` or the
    /// next one to it.
    pub(super) fn open_messages(
        &mut self,
        other: SessionId,
        at: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.open_with(other, None, at, window, cx);
    }

    fn open_with(
        &mut self,
        other: SessionId,
        news: Option<usize>,
        at: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let focus = cx.focus_handle();
        let mut messages = Messages {
            other,
            news,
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

    /// Closes it, if it is open; whether it was.
    pub(crate) fn close_messages(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Some(messages) = self.messages.take() else {
            return false;
        };
        let before = messages.before;
        window.focus(&before.unwrap_or_else(|| self.focus_target(window, cx)), cx);
        cx.notify();
        true
    }

    pub(super) fn render_messages(&self, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let messages = self.messages.as_ref()?;
        let close = Button::new("messages-close")
            .outline()
            .rounded_full()
            .shadow_md()
            .label("Close")
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_messages(window, cx);
            }));
        let view = cx.entity().downgrade();
        let list = MessageScroller::new("messages-list", messages.scroller.clone(), {
            move |ix, _, cx| {
                let view = view.upgrade();
                let row = view.and_then(|view| view.read(cx).message_row(ix, cx));
                row.unwrap_or_else(div).into_any_element()
            }
        })
        .with_row_style(StyleRefinement::default().pb_0())
        .with_list_style(crate::transcript::pad_row(StyleRefinement::default()).py_0())
        .jump_button(false)
        .size_full();
        Some(
            div()
                .id("messages")
                .test_support()
                .aria_label("Messages")
                .track_focus(&messages.focus)
                .occlude()
                .absolute()
                .inset_0()
                .bg(cx.theme().background)
                .child(list)
                .child(
                    v_flex()
                        .absolute()
                        .inset_0()
                        .p(space::GROUP)
                        .items_center()
                        .justify_between()
                        .child(self.render_between(&messages.other, cx).into_any_element())
                        .child(close),
                )
                .into_any_element(),
        )
    }

    /// Who speaks here: this session, and `other`, which it opens.
    fn render_between(&self, other: &SessionId, cx: &Context<'_, Self>) -> impl IntoElement {
        let links = self.transcript.links();
        let party = self.party(other, cx);
        let theme = cx.theme();
        let own = self.session.id();
        let own_name = self.party(own, cx).name;
        let session = other.clone();
        let news = self.news(cx);
        let (name, link) = match &news {
            Some((_, name, link)) => (name.clone(), link.clone()),
            None => (party.name.clone(), None),
        };
        let icon = match &news {
            Some((icon, ..)) => Icon::new(icon.clone())
                .small()
                .flex_shrink_0()
                .into_any_element(),
            None => mark("messages-other".to_owned(), other, MARK, links, cx),
        };
        let goes = news.is_none() || link.is_some();
        let opens = if news.is_none() {
            "Open session"
        } else {
            "Open"
        };
        h_flex()
            .id("messages-between")
            .test_support()
            .aria_label(format!("{own_name} and {name}"))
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
            .child(mark("messages-own".to_owned(), own, MARK, links, cx))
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
                    .accessibility_label(opens)
                    .when(goes, |button| button.tooltip(opens))
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap(space::SIBLING)
                            .child(icon)
                            .child(div().min_w_0().truncate().child(name))
                            .children(
                                goes.then(|| {
                                    Icon::new(Lucide::ArrowUpRight).xsmall().flex_shrink_0()
                                }),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| match &link {
                        Some(link) => this.open_link(link.clone(), window, cx),
                        None if goes => cx.emit(SessionEvent::GoToSession(session.clone())),
                        None => {}
                    })),
            )
    }

    fn news(&self, _: &App) -> Option<(Lucide, SharedString, Option<crate::rail::Link>)> {
        let at = self.messages.as_ref()?.news?;
        self.transcript.news_of(at, self.session.entries())
    }

    fn party(&self, session: &SessionId, cx: &App) -> Party {
        let called = || match self.session.id() {
            own if own == session => self.title().into(),
            _ => Transcript::called(session, self.session.entries()),
        };
        Party::of(session, called, self.transcript.links(), cx)
    }

    fn message_row(&self, ix: usize, cx: &App) -> Option<Div> {
        let messages = self.messages.as_ref()?;
        let row = v_flex()
            .w_full()
            .max_w(CONTENT_WIDTH)
            .mx_auto()
            // Clear of the names and the button that float over the list.
            .when(ix == 0, Styled::pt_16)
            .gap_3()
            .pb_3();
        let Some(part) = messages.parts.get(ix) else {
            let status = (messages.news.is_none())
                .then(|| self.party(&messages.other, cx).status)
                .flatten();
            let doing =
                status.map(|status| said_aside("messages-status".into(), status.word(), cx));
            return Some(row.pb_16().children(doing));
        };
        let minute = |at: Option<DateTime<Utc>>| at.map(|at| at.timestamp() / 60);
        let above = ix.checked_sub(1).map(|above| &messages.parts[above]);
        let when = part
            .at
            .filter(|_| above.is_none_or(|above| minute(above.at) != minute(part.at)))
            .map(|at| {
                let at = u64::try_from(at.timestamp()).unwrap_or_default();
                let now = u64::try_from(time::now_unix()).unwrap_or_default();
                said_aside(format!("said-{ix}-time"), time::clock_beside(at, now), cx)
            });
        let said = self.render_said(ix, part, messages, cx);
        Some(row.children(when).child(said))
    }

    fn render_said(&self, ix: usize, part: &Part, messages: &Messages, cx: &App) -> AnyElement {
        use {BubbleVariant as Bubbles, MessageAlignment as At};
        let id = format!("said-{ix}");
        let (alignment, variant, speaker) = match part.side {
            Side::Rho => return said_aside(id, part.source.clone(), cx),
            Side::Ours => (At::End, Bubbles::Muted, self.session.id()),
            Side::Theirs => (At::Start, Bubbles::Outline, &messages.other),
        };
        let links = self.transcript.links();
        let theirs = self.news(cx).filter(|_| part.side == Side::Theirs);
        let avatar = match &theirs {
            Some((icon, ..)) => Icon::new(icon.clone()).small().into_any_element(),
            None => mark(format!("{id}-mark"), speaker, MARK, links, cx),
        };
        let name = (part.side == Side::Theirs).then(|| {
            let name = match theirs {
                Some((_, name, _)) => name,
                None => self.party(speaker, cx).name,
            };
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

/// `said` in the middle, between the messages.
fn said_aside(id: String, said: impl Into<SharedString>, cx: &App) -> AnyElement {
    let said = said.into();
    let line = aside(id, &said, cx);
    line.child(div().min_w_0().child(said)).into_any_element()
}
