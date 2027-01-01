//! What this session and another said to each other, or what some news told
//! it and what it answered, over the transcript: opened from a line there
//! (`transcript/told.rs`) or a started session's card, and read from the same
//! entries, so it follows them live and needs nothing of the other session.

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
    StatefulInteractiveElement as _, StyleRefinement, Styled, Task, Window,
};
use rho_ui_core::{
    said_about, said_with, Entry, NotificationSubject, Origin, Post, ProcessOutputParams, Said,
    SessionId, Side, ToolCall, ToolStatus,
};

use super::{SessionEvent, SessionView};
use crate::{
    design::{self, space, CONTENT_WIDTH},
    link::Link,
    right_panel::{PanelRequest, Surface},
    time,
    transcript::{
        chat::why_failed,
        messaged::{aside, mark, Party, MARK},
        Handlers, Transcript,
    },
};

struct Part {
    entry: usize,
    side: Side,
    at: Option<DateTime<Utc>>,
    source: SharedString,
    text: Entity<TextViewState>,
}

/// Whom or what the messages are about.
#[derive(Clone)]
enum About {
    Session(SessionId),
    News {
        /// The entry that brought it.
        entry: usize,
        /// Which of its items it is.
        item: usize,
        /// The job it is of, once Rho says it still has all of its output.
        output: Option<String>,
    },
    /// What the bot posted in a channel, by the first entry of its line.
    Posts(usize),
}

/// The conversation with one session, or the story of some news, while it is
/// open.
pub(super) struct Messages {
    about: About,
    /// Asks Rho for the job's output, until this closes.
    asks: Option<Task<()>>,
    parts: Vec<Part>,
    scroller: Entity<MessageScrollerState>,
    pub(super) focus: FocusHandle,
    /// What had the keyboard before: the line, which gets it back.
    before: Option<FocusHandle>,
}

impl Messages {
    /// Takes what was said since, and keeps what is laid out.
    fn sync(&mut self, transcript: &Transcript, entries: &[Entry], cx: &mut App) {
        let said = match &self.about {
            About::Session(other) => said_with(entries, other),
            About::News { entry, item, .. } => said_about(entries, *entry, *item),
            About::Posts(first) => (transcript.posts_of(*first, entries).into_iter())
                .filter_map(|entry| {
                    let (tool, post) = posted(entries, entry)?;
                    Some(Said {
                        entry,
                        at: tool.updated(),
                        side: Side::Ours,
                        text: &post.text,
                    })
                })
                .collect(),
        };
        let mut kept = (self.parts.iter().zip(&said))
            .take_while(|(a, b)| (a.side, a.at, &*a.source) == (b.side, b.at, b.text))
            .count();
        // One that grows, as an answer does while it streams, stays in place.
        if let (Some(part), Some(said)) = (self.parts.get_mut(kept), said.get(kept)) {
            if (part.entry, part.side) == (said.entry, said.side) {
                part.at = said.at;
                part.source = said.text.to_owned().into();
                (part.text).update(cx, |text, cx| text.set_text(said.text, cx));
                (self.scroller).update(cx, |scroller, cx| {
                    scroller.splice(kept..kept + 1, 1, cx);
                });
                kept += 1;
            }
        }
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

    /// `added` entries went before the others.
    pub(super) fn entries_moved(&mut self, added: usize) {
        if let About::News { entry, .. } | About::Posts(entry) = &mut self.about {
            *entry += added;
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
    /// Opens what was said with `other`, at the message of entry `at` or the
    /// next one to it.
    pub(super) fn open_messages(
        &mut self,
        other: SessionId,
        at: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.open_about(About::Session(other), at, window, cx);
    }

    /// Opens what the news says that item `item` of entry `at` is.
    pub(super) fn open_news(
        &mut self,
        at: usize,
        item: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let news = About::News {
            entry: at,
            item,
            output: None,
        };
        self.open_about(news, at, window, cx);
        let Some(NotificationSubject::Process { id: job }) = self.subject(at, item).cloned() else {
            return;
        };
        let (daemon, id) = (self.daemon.clone(), self.session.id().clone());
        let asks = cx.spawn(async move |this, cx| {
            // Only whether it still has it. A job whose end the agent got
            // is no longer among the session's processes.
            let asked = ProcessOutputParams {
                process: job.clone(),
                from: u64::MAX,
            };
            // A session Rho no longer has loaded has none.
            let has = daemon.processes(&id, Some(asked)).await;
            if has.map_or(true, |has| has.output.is_none()) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                if let Some(About::News { output, .. }) =
                    this.messages.as_mut().map(|messages| &mut messages.about)
                {
                    *output = Some(job);
                    cx.notify();
                }
            });
        });
        if let Some(messages) = &mut self.messages {
            messages.asks = Some(asks);
        }
    }

    /// What item `item` of the card of entry `at` is about.
    fn subject(&self, at: usize, item: usize) -> Option<&NotificationSubject> {
        let Entry::Notice(notice) = self.drawn().get(at)? else {
            return None;
        };
        Some(&notice.items().get(item)?.subject)
    }

    /// Opens what the line of entry `at` says was posted.
    pub(super) fn open_posts(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.open_about(About::Posts(at), at, window, cx);
    }

    fn open_about(
        &mut self,
        about: About,
        at: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entries) = self.loading.drawn(&self.session) else {
            return;
        };
        let focus = cx.focus_handle();
        let mut messages = Messages {
            about,
            asks: None,
            parts: Vec::new(),
            scroller: cx.new(|cx| MessageScrollerState::new(1, cx)),
            before: window.focused(cx),
            focus: focus.clone(),
        };
        messages.sync(&self.transcript, entries, cx);
        if let Some(first) = messages.parts.iter().position(|part| part.entry >= at) {
            messages
                .scroller
                .update(cx, |scroller, cx| scroller.scroll_to_item(first, cx));
        }
        self.messages = Some(messages);
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Opens the story the current match is in, over the transcript, and
    /// closes any other. The keyboard stays where it is.
    pub(super) fn show_found_story(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let open = self.messages.as_ref().map(|messages| &messages.focus);
        let keyboard = window
            .focused(cx)
            .filter(|at| open.is_none_or(|open| !open.contains(at, window)));
        self.close_messages(window, cx);
        let keyboard = keyboard.or_else(|| window.focused(cx));
        if let Some(story) = self.transcript.found_story(self.drawn()) {
            self.open_link(story, window, cx);
        }
        if let Some(keyboard) = keyboard {
            window.focus(&keyboard, cx);
        }
    }

    pub(super) fn sync_messages(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(messages) = &mut self.messages {
            messages.sync(&self.transcript, self.session.entries(), cx);
        }
    }

    /// Closes news or posts: they are known by their place among the entries,
    /// which a replay of the whole conversation may have moved.
    pub(super) fn close_story(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let about = self.messages.as_ref().map(|messages| &messages.about);
        if matches!(about, Some(About::News { .. } | About::Posts(_))) {
            self.close_messages(window, cx);
        }
    }

    /// The entries the transcript shows.
    fn drawn(&self) -> &[Entry] {
        self.loading.drawn(&self.session).unwrap_or_default()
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
        let close = design::floating_button("messages-close", cx)
            .label("Close")
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_messages(window, cx);
            }));
        let view = cx.entity().downgrade();
        let posts = matches!(messages.about, About::Posts(_)).then(|| {
            let mut handlers = self.transcript_handlers(&view);
            let owner = view.clone();
            handlers.message = std::rc::Rc::new(move |action, window, cx| {
                let _ = owner.update(cx, |this, cx| {
                    this.close_messages(window, cx);
                    this.chat_action(action, window, cx);
                });
            });
            handlers
        });
        let list = MessageScroller::new("messages-list", messages.scroller.clone(), {
            move |ix, window, cx| {
                let view = view.upgrade();
                let row =
                    view.and_then(|view| view.read(cx).message_row(ix, posts.as_ref(), window, cx));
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
                        .child(self.render_between(&messages.about, cx).into_any_element())
                        .child(close),
                )
                .into_any_element(),
        )
    }

    /// Who speaks here: this session and the other, or the news alone, which
    /// nobody speaks for. The other or the news opens.
    fn render_between(&self, about: &About, cx: &Context<'_, Self>) -> impl IntoElement {
        let links = self.transcript.links();
        let theme = cx.theme();
        let own = (!matches!(about, About::News { .. })).then(|| {
            let own = self.session.id();
            (own, self.party(own, cx).name)
        });
        let (mark_of, name) = self.speaker(about, "messages-other", cx);
        let opens = match about {
            About::Session(_) => Some("Open session"),
            About::News {
                entry,
                item,
                output,
            } => match self.subject(*entry, *item) {
                Some(NotificationSubject::PullRequest { .. }) => Some("Open pull request"),
                _ => output.as_ref().map(|_| "Show output"),
            },
            About::Posts(_) => None,
        };
        let about = about.clone();
        let name_of = |arrow: Option<Icon>| {
            h_flex()
                .min_w_0()
                .gap(space::SIBLING)
                .child(mark_of)
                .child(div().min_w_0().truncate().child(name.clone()))
                .children(arrow)
        };
        let other = match opens {
            Some(opens) => Button::new("messages-open-session")
                .ghost()
                .small()
                .rounded_full()
                .min_w_0()
                .flex_shrink(1.)
                .accessibility_label(opens)
                .tooltip(opens)
                .child(name_of(Some(
                    Icon::new(Lucide::ArrowUpRight).xsmall().flex_shrink_0(),
                )))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_other(&about, window, cx);
                }))
                .into_any_element(),
            None => name_of(None)
                .py(space::PART)
                .pr(space::GROUP)
                .into_any_element(),
        };
        let label = match &own {
            Some((_, own_name)) => format!("{own_name} and {name}").into(),
            None => name,
        };
        let own = own.map(|(own, own_name)| {
            h_flex()
                .min_w_0()
                .gap(space::SIBLING)
                .child(mark("messages-own".to_owned(), own, MARK, links, cx))
                .child(div().min_w_0().truncate().child(own_name))
                .child(
                    Icon::new(Lucide::ArrowLeftRight)
                        .xsmall()
                        .flex_shrink_0()
                        .text_color(theme.muted_foreground),
                )
        });
        h_flex()
            .id("messages-between")
            .test_support()
            .aria_label(label)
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
            .children(own)
            .child(other)
    }

    /// Opens the other session, or the pull request or the output of the job
    /// the news is of.
    fn open_other(&mut self, about: &About, window: &mut Window, cx: &mut Context<'_, Self>) {
        let event = match about {
            About::Session(other) => {
                let on = self.session.entries().iter().find_map(|entry| match entry {
                    Entry::User(message) => match message.origin()? {
                        Origin::Session { id, on, .. } if id.bare() == other.bare() => on.clone(),
                        _ => None,
                    },
                    _ => None,
                });
                match on {
                    Some(on) => SessionEvent::GoToSessionOn(on, other.bare().into()),
                    None => SessionEvent::GoToSession(other.clone()),
                }
            }
            About::News {
                entry,
                item,
                output,
            } => {
                if let Some(NotificationSubject::PullRequest { id, url }) =
                    self.subject(*entry, *item)
                {
                    let (id, url) = (id.clone(), url.clone());
                    return self.open_link(Link::PullRequest { id, url }, window, cx);
                }
                let Some(job) = output else { return };
                self.processes
                    .update(cx, |processes, cx| processes.follow(job, cx));
                SessionEvent::Panel(PanelRequest::Surface(Surface::Background))
            }
            About::Posts(_) => return,
        };
        cx.emit(event);
    }

    /// The mark, as element `id`, and the name of whom or what `about` is.
    fn speaker(&self, about: &About, id: &str, cx: &App) -> (AnyElement, SharedString) {
        match about {
            About::Session(other) => (
                mark(id.to_owned(), other, MARK, self.transcript.links(), cx),
                self.party(other, cx).name,
            ),
            About::News { entry, item, .. } => {
                let news = self.transcript.news_of(*entry, *item, self.drawn());
                let (icon, name) = news.unwrap_or((Lucide::Bell, "News".into()));
                let icon = Icon::new(icon).small().flex_shrink_0();
                (icon.into_any_element(), name)
            }
            About::Posts(entry) => {
                let to = posted(self.drawn(), *entry);
                let to = to.and_then(|(_, post)| post.destination.as_deref());
                let icon = Icon::new(Lucide::Send).small().flex_shrink_0();
                let name = self.transcript.channel(to.unwrap_or_default());
                (icon.into_any_element(), name)
            }
        }
    }

    fn party(&self, session: &SessionId, cx: &App) -> Party {
        let called = || match self.session.id() {
            own if own == session => self.title().into(),
            _ => Transcript::called(session, self.session.entries()),
        };
        Party::of(session, called, self.transcript.links(), cx)
    }

    fn message_row(
        &self,
        ix: usize,
        posts: Option<&Handlers>,
        window: &Window,
        cx: &App,
    ) -> Option<Div> {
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
            let status = match &messages.about {
                About::Session(other) => self.party(other, cx).status,
                About::News { .. } | About::Posts(_) => None,
            };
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
        let said = self.render_said(ix, part, messages, posts, window, cx);
        Some(row.children(when).child(said))
    }

    fn render_said(
        &self,
        ix: usize,
        part: &Part,
        messages: &Messages,
        posts: Option<&Handlers>,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        use {BubbleVariant as Bubbles, MessageAlignment as At};
        let id = format!("said-{ix}");
        let mark_id = format!("{id}-mark");
        let (alignment, variant, (avatar, name)) = match part.side {
            Side::Rho => return said_aside(id, part.source.clone(), cx),
            Side::Ours => {
                let own = About::Session(self.session.id().clone());
                let (avatar, _) = self.speaker(&own, &mark_id, cx);
                (At::End, Bubbles::Muted, (avatar, None))
            }
            Side::Theirs => {
                let (avatar, name) = self.speaker(&messages.about, &mark_id, cx);
                // The heading names the news.
                let name = matches!(messages.about, About::Session(_)).then_some(name);
                (At::Start, Bubbles::Outline, (avatar, name))
            }
        };
        let name =
            name.map(|name| MessageHeader::new().child(div().min_w_0().truncate().child(name)));
        let text = div()
            .id(SharedString::from(id))
            .test_support()
            .aria_label(part.source.clone())
            .child(self.transcript.said_text(&part.text, part.entry, cx));
        let post = posted(self.drawn(), part.entry);
        // Other people's names, so no part of the Markdown.
        let whom = post.map(|(_, post)| self.transcript.mentions(post));
        let whom = whom.filter(|whom| !whom.is_empty()).map(|whom| {
            div()
                .id(SharedString::from(format!("said-{ix}-mentions")))
                .test_support()
                .aria_label(whom.clone())
                .child(whom)
        });
        let body = v_flex().children(whom).child(text);
        let bubble = Bubble::new().with_variant(variant).child(body);
        let under = post.and_then(|(tool, _)| {
            if tool.status() != ToolStatus::Done {
                let why = SharedString::from(why_failed(tool)?.to_owned());
                let line = div()
                    .id(SharedString::from(format!("said-{ix}-failed")))
                    .test_support()
                    .aria_label(why.clone());
                let line = line.text_xs().text_color(cx.theme().danger).child(why);
                return Some(line.into_any_element());
            }
            let url = tool.post_url()?.to_owned();
            let open = Button::new(SharedString::from(format!("said-{ix}-discord")))
                .custom(design::quiet(cx))
                .with_size(crate::design::INLINE)
                .label("Open in Discord")
                .on_click(move |_, _, cx| cx.open_url(&url));
            Some(open.into_any_element())
        });
        let message = Message::new()
            .alignment(alignment)
            .avatar_slot(
                MessageAvatar::new()
                    .min_w(MARK)
                    .rounded_none()
                    .bg(gpui_kit::transparent_black())
                    .child(avatar),
            )
            .when_some(name, Message::header)
            .content(MessageContent::new().bubble(bubble));
        let message = match posts {
            Some(handlers) => self.transcript.discord_row(
                part.entry,
                self.drawn(),
                handlers,
                (message, true),
                window,
                cx,
            ),
            None => message.into_any_element(),
        };
        // Clear of the mark beside the bubble, which it stands under.
        let under = under.map(|under| {
            h_flex()
                .justify_end()
                .pr(MARK + space::SIBLING)
                .child(under)
        });
        v_flex()
            .gap(space::PART)
            .child(message)
            .children(under)
            .into_any_element()
    }
}

/// What entry `ix` posted in another channel.
fn posted(entries: &[Entry], ix: usize) -> Option<(&ToolCall, &Post)> {
    let Entry::Tool(tool) = entries.get(ix)? else {
        return None;
    };
    let post = tool.post().filter(|post| post.destination.is_some())?;
    Some((tool, post))
}

/// `said` in the middle, between the messages.
fn said_aside(id: String, said: impl Into<SharedString>, cx: &App) -> AnyElement {
    let said = said.into();
    let line = aside(id, &said, cx);
    line.child(div().min_w_0().child(said)).into_any_element()
}
