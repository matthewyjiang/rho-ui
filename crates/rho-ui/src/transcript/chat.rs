//! A bot's session as a chat: what the person and people on Discord wrote,
//! and a box for each message it sent. What it did for that, and wrote
//! without sending it, shows only with details; that a turn was cut short
//! always does, as does in a channel that one gave no answer to someone who
//! wrote. Others' messages are drawn as they were typed, never as Markdown.

mod participant;

pub(super) use participant::Avatars;

use std::{collections::HashMap, rc::Rc};

use chrono::{DateTime, Utc};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    bubble::{Bubble, BubbleReactionSide, BubbleReactions, BubbleVariant},
    button::{Button, ButtonVariants as _},
    h_flex,
    message::{Message, MessageAlignment, MessageAvatar, MessageContent, MessageHeader},
    tag::Tag,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, img, rems, AnyElement, App, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Rems, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{
    Asked, CutShort, DaemonId, DiscordMessage, Entry, Notice, Post, Row, SentMessage, ToolCall,
    ToolContent, ToolStatus,
};

use super::{
    find::{CardPart, Field},
    finished::Cut,
    message_style, message_text, more, reach_line, reason,
    scroll::Rows,
    small_text, Action, CopyText, Feed, Handlers, Ix, Place, Transcript, MESSAGE_GROUP,
    REACH_LINE_IN_GAP,
};
use crate::{
    bot::Details,
    bot_face::{self, face},
    design::space,
    link::{Link, OpenHandler},
    motion,
    on_reach::{OnReach, Reach},
    wide_tables,
    window_fit::Room,
    words::counted,
};

/// What of `entry` shows how work the bot asked for ended.
pub(super) fn work_ended(entry: &Entry) -> Option<&str> {
    match entry {
        Entry::Notice(notice) if notice.ends_bot_approval() => Some(notice.title()),
        _ => None,
    }
}

/// How many of the messages a turn read show before the rest open.
const SHOWN: usize = 4;

/// The size of an emoji the bot reacted with.
const REACTION: Rems = Rems(17. / 16.);
const RADIUS: Rems = Rems(14. / 16.);
/// Leave the previous row's controls clear of the top of the mark.
const ABOVE: Rems = Rems(11. / 16.);
/// The mark reaches half its width past the bubble.
const BESIDE: Rems = Rems(RADIUS.0 + space::PART.0);

/// Only presence changes animate. The original emoji survives its removal.
pub(super) struct Badge {
    at: motion::Arrival,
    from: f32,
    emoji: String,
}

impl Badge {
    fn size(&self, target: f32, cx: &App) -> f32 {
        self.at
            .sample(cx)
            .map_or(target, |p| p.bubble_size(self.from, target))
    }
}

pub(super) struct Reaction {
    mark: BubbleReactions,
    above: Rems,
}

pub(super) fn badge(reaction: Option<Reaction>) -> (Option<BubbleReactions>, Rems) {
    reaction.map_or((None, rems(0.)), |r| (Some(r.mark), r.above))
}

/// How the transcript of a bot's session looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Chat {
    /// The bot's person alone reads it: not a Discord channel's.
    pub(crate) private: bool,
    pub(crate) details: Details,
}

#[derive(Clone, Copy)]
pub(super) struct Delivery {
    at: motion::Arrival,
    typed: bool,
}

#[derive(Clone, Copy)]
struct Dots {
    progress: motion::Progress,
    origin: gpui_kit::Point<gpui_kit::Pixels>,
}

/// What a row of a chat is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChatRow {
    /// Said in it, by whomever, a surface to use, how what the bot asked for
    /// ended, or a handoff to another model.
    Said,
    /// A message on its way or refused, which shows with details alone.
    NotSent,
    /// What was done for the messages: likewise, and under the boxes.
    Detail,
}

/// How a turn ended that didn't end well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending<'a> {
    Cut(&'a CutShort),
    /// It sent nothing, not even a reaction, though someone in the channel
    /// wrote. In the private chat that is the bot's to decide: Rho reminded
    /// it once.
    Silent,
}

pub(super) use rho_ui_core::told::{is_from_person, posted_to};

/// The messages of `entry`, if it came from Discord.
pub(super) fn messages(entry: &Entry) -> &[DiscordMessage] {
    match entry {
        Entry::User(message) => message.asked().map_or(&[], |asked| &asked.messages),
        _ => &[],
    }
}

/// The task that `entry` is, in the Markdown of the bot that wrote it.
pub(super) fn task(entry: &Entry) -> Option<&str> {
    match entry {
        Entry::User(message) => message.asked()?.task().map(|task| &*task.text),
        _ => None,
    }
}

/// What `entry` sends as the bot, if it does.
pub(super) fn post(entry: &Entry) -> Option<&Post> {
    match entry {
        Entry::Tool(tool) => tool.post(),
        _ => None,
    }
}

/// What `entry` sent as the bot, once it was taken.
pub(super) fn sent(entry: &Entry) -> Option<&Post> {
    match entry {
        Entry::Tool(tool) if tool.status() == ToolStatus::Done => tool.post(),
        _ => None,
    }
}

/// Why `tool` failed, as it says.
pub(crate) fn why_failed(tool: &ToolCall) -> Option<&str> {
    tool.content().iter().find_map(|content| match content {
        ToolContent::Text(why) => Some(why.as_str()),
        _ => None,
    })
}

fn task_author(asked: &Asked) -> String {
    let approved = if asked.approved {
        ", approved by you"
    } else {
        ""
    };
    format!(
        "Asked for by {} in #{}{approved}",
        asked.name, asked.channel
    )
}

fn reaction_edge(message: &DiscordMessage) -> MessageAlignment {
    if message.owner {
        MessageAlignment::Start
    } else {
        MessageAlignment::End
    }
}

fn reaction(entry: &Entry) -> Option<&str> {
    match entry {
        Entry::Tool(tool) => tool.reaction(),
        _ => None,
    }
}

/// Whether `text` @s `name`, where Rho puts the account as it posts: in any
/// case, but not within a longer name, as `@al` is not in `@alex` or `@al.b`.
fn ats(text: &str, name: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices('@').any(|(at, _)| {
        let Some((said, rest)) = text[at + 1..].split_at_checked(name.len()) else {
            return false;
        };
        let rest = rest.strip_prefix(['.', '-']).unwrap_or(rest);
        said.eq_ignore_ascii_case(name)
            && !rest.starts_with(is_word)
            && !text[..at].ends_with(is_word)
    })
}

/// How many of these `messages`, the oldest, fold.
pub(super) fn folded(messages: &[DiscordMessage]) -> usize {
    messages.len().saturating_sub(SHOWN)
}

impl Transcript {
    /// Reattach to unfinished posts without animating historical deliveries.
    pub(crate) fn resume_posts(&mut self, entries: &[Entry]) {
        let prior = std::mem::take(&mut self.sending);
        if self.chat.is_none() {
            return;
        }
        for entry in self.running(entries) {
            let Entry::Tool(tool) = entry else { continue };
            if tool.post().is_some()
                && matches!(tool.status(), ToolStatus::Pending | ToolStatus::Running)
            {
                let typing =
                    tool.status() == ToolStatus::Pending || prior.get(tool.id()) == Some(&true);
                self.sending.insert(tool.id().to_owned(), typing);
            }
        }
    }

    pub(crate) fn typing(&self, entries: &[Entry]) -> bool {
        !self.sending.is_empty() && self.running(entries).iter().any(|entry| {
            matches!(entry, Entry::Tool(tool) if self.sending.get(tool.id()) == Some(&true))
        })
    }

    /// Only live updates can start motion. A provider that sent no text
    /// preview goes straight to running, without a typing indication.
    pub(crate) fn post_changed(&mut self, ix: usize, entry: &Entry, cx: &App) {
        let Entry::Tool(tool) = entry else { return };
        if self.chat.is_none() || tool.post().is_none() {
            return;
        }
        match tool.status() {
            ToolStatus::Pending => {
                self.sending.insert(tool.id().to_owned(), true);
            }
            ToolStatus::Running => {
                self.sending.entry(tool.id().to_owned()).or_insert(false);
            }
            ToolStatus::Done | ToolStatus::Failed | ToolStatus::Cancelled => {
                // Before sync, a new call can arrive already complete. Updates
                // to existing calls only arrive once, when they leave sending.
                let typing = self.sending.remove(tool.id());
                let new = typing.is_some() || ix >= self.markdown.len();
                if new && tool.status() == ToolStatus::Done && self.scroll.follows(cx) {
                    let Some(at) = motion::Arrival::now(cx) else {
                        return;
                    };
                    let typed = typing == Some(true);
                    let rows = if typed {
                        Rows::Previous
                    } else {
                        Rows::Together
                    };
                    self.scroll.shift_rows(at, rows, cx);
                    self.arrivals.retain(|_, post| post.at.sample(cx).is_some());
                    self.arrivals
                        .insert(tool.id().to_owned(), Delivery { at, typed });
                }
            }
        }
    }

    /// Shows the session as `chat`, or as any other.
    pub(crate) fn set_chat(&mut self, chat: Option<Chat>, entries: &[Entry], cx: &mut App) {
        if self.chat == chat {
            return;
        }
        self.chat = chat;
        self.retell(0..self.timeline.rows().len(), entries, cx);
        self.remeasure(0..self.timeline.rows().len(), cx);
        self.find_changed(0..entries.len(), entries, cx);
    }

    /// The machines' `bots`, by name, whose faces the tasks they gave show.
    /// Says whether that changed.
    pub(crate) fn set_bots(
        &mut self,
        bots: Vec<(SharedString, crate::bot_face::Portrait)>,
    ) -> bool {
        let changed = self.bots != bots;
        self.bots = bots;
        changed
    }

    /// What the bot's Discord channels, and the accounts there, are called,
    /// by id. Says whether that changed.
    pub(crate) fn name_discord(
        &mut self,
        names: HashMap<String, String>,
        entries: &[Entry],
        cx: &mut App,
    ) -> bool {
        let changed = self.discord != names;
        if changed {
            self.discord = names;
            // A longer name may take a line of its own.
            self.remeasure(0..self.timeline.rows().len(), cx);
            self.find_changed(0..entries.len(), entries, cx);
        }
        changed
    }

    /// The account `who`, as `@john`, by name where that is known.
    fn at(&self, who: &str) -> String {
        format!("@{}", self.discord.get(who).map_or(who, String::as_str))
    }

    /// What Discord calls channel `id`, as `#agents`.
    pub(crate) fn channel(&self, id: &str) -> SharedString {
        self.discord
            .get(id)
            .map_or("Discord", String::as_str)
            .to_owned()
            .into()
    }

    /// The accounts `post` @s, `@john @sam`, by name where that is known.
    pub(crate) fn mentions(&self, post: &Post) -> String {
        let names: Vec<_> = post.mentions.iter().map(|who| self.at(who)).collect();
        names.join(" ")
    }

    /// `post` as its Copy takes it: the accounts it @s above its Markdown, as
    /// they are drawn, but for those the text itself @s.
    pub(super) fn posted(&self, post: &Post) -> String {
        let is_said = |who: &str| {
            let name = self.discord.get(who);
            ats(&post.text, who) || name.is_some_and(|name| ats(&post.text, name))
        };
        let above = post.mentions.iter().filter(|who| !is_said(who));
        let above: Vec<_> = above.map(|who| self.at(who)).collect();
        if above.is_empty() {
            post.text.clone()
        } else {
            format!("{}\n{}", above.join(" "), post.text)
        }
    }

    /// The connected machines, by their daemons, whose sessions open from
    /// here. Says whether that changed.
    pub(crate) fn set_reached(&mut self, reached: Vec<DaemonId>, cx: &mut App) -> bool {
        if self.reached == reached {
            return false;
        }
        self.reached = reached;
        if self.chat.is_some() {
            // What says that one isn't connected may take a line of its own.
            self.remeasure(0..self.timeline.rows().len(), cx);
        }
        true
    }

    /// Whether only what was said shows, not what was done for it.
    pub(super) fn is_plain_chat(&self) -> bool {
        (self.chat.as_ref()).is_some_and(|chat| chat.details == Details::Hidden)
    }

    /// Whether `row` is there but doesn't show, as the details don't, nor
    /// what a line above has.
    pub(super) fn is_hidden(&self, row: usize, entries: &[Entry]) -> bool {
        if let Some(Row::Message(ix)) = self.timeline.rows().get(row) {
            if matches!(&entries[*ix], Entry::User(user) if rho_ui_core::chat::is_reaction(user.about()))
            {
                return true;
            }
        }
        if self.is_told(row, entries) {
            self.is_in_block(row, entries)
        } else {
            self.is_chat_detail(row, entries)
        }
    }

    /// Whether `row` is what a bot's chat leaves out.
    pub(super) fn is_chat_detail(&self, row: usize, entries: &[Entry]) -> bool {
        self.is_plain_chat()
            && matches!(
                self.chat_row(row, entries),
                ChatRow::NotSent | ChatRow::Detail
            )
    }

    /// Whether `row` stands under a chat's boxes ([`aside`]).
    pub(super) fn is_set_back(&self, row: usize, entries: &[Entry]) -> bool {
        self.chat.is_some()
            && self.chat_row(row, entries) == ChatRow::Detail
            && !self.is_told(row, entries)
    }

    /// The turn whose working `row` folds with once that finished, if it
    /// does: what a chat says stays.
    pub(super) fn folds(&self, row: usize, entries: &[Entry]) -> Option<usize> {
        let turn = self.timeline.turn_of(row)?;
        let stays = self.is_plain_chat()
            || !self.timeline.folds_in_working(turn, row, entries)
            || self.stays_told(row, entries);
        (!stays).then_some(turn)
    }

    /// How the daemon's turn that `turn` is of ended may read otherwise now:
    /// it did just then, or the history before it moved.
    pub(super) fn ending_changed(&mut self, turn: usize, entries: &[Entry], cx: &mut App) {
        if self.chat.is_none() || turn >= self.timeline.turns().len() {
            return;
        }
        let joined = self.timeline.joined(turn, entries);
        let first = self.timeline.turn_rows(joined.start).start;
        let last = self.timeline.turn_rows(joined.end - 1).end;
        self.retell(first..last, entries, cx);
        self.remeasure(first..last, cx);
        self.find_changed(self.timeline.entries_of(joined), entries, cx);
    }

    fn chat_row(&self, row: usize, entries: &[Entry]) -> ChatRow {
        let Some(&Row::Message(ix)) = self.timeline.rows().get(row) else {
            return ChatRow::Detail;
        };
        match &entries[ix] {
            // Rho's own prompts are none of the chat.
            entry @ Entry::User(_) if !is_from_person(entry) => ChatRow::Detail,
            // A handoff may take a while, and offers Retry if it fails.
            Entry::User(_) | Entry::Surface(_) | Entry::Handoff(_) => ChatRow::Said,
            Entry::Notice(notice) if notice.is_said() => ChatRow::Said,
            entry if sent(entry).is_some() => ChatRow::Said,
            entry if post(entry).is_some() => ChatRow::NotSent,
            Entry::Tool(tool) if tool.sent().is_some() => ChatRow::Said,
            _ => ChatRow::Detail,
        }
    }

    /// Whether the chat says how the session's latest turn was cut short,
    /// which the box over the composer would say too. An older turn's end
    /// may be the last here, as nothing tells of one that failed before it
    /// began.
    pub(crate) fn says_cut(&self, entries: &[Entry]) -> bool {
        let last = self.timeline.turns().len().checked_sub(1);
        let ending = last.and_then(|last| self.ending(last, entries));
        matches!(ending, Some(Ending::Cut(cut)) if self.boxed.as_ref() == Some(cut))
    }

    /// How the daemon's turn that `turn` is of ended, if not well: said under
    /// the last that joined it.
    fn ending<'a>(&self, turn: usize, entries: &'a [Entry]) -> Option<Ending<'a>> {
        let chat = self.chat.as_ref()?;
        let joined = self.timeline.joined(turn, entries);
        if joined.end != turn + 1 {
            return None;
        }
        if let Some(cut) = self.timeline.cut_short(turn, entries) {
            return Some(Ending::Cut(cut));
        }
        // It may have begun, and sent something, in older history.
        let is_whole = joined.start > 0 || self.older == super::Older::None;
        if chat.private
            || !is_whole
            || !self.timeline.is_answered(turn, entries)
            // Nobody here waits for an answer of a turn that Rho or a
            // session began: what the bot wrote is a note of its own.
            || !self.asked_here(turn, entries)
        {
            return None;
        }
        let mut ran = entries[self.timeline.entries_of(joined)].iter();
        // A post elsewhere is no answer, but says enough alone.
        let acted = ran.any(|entry| sent(entry).is_some() || reaction(entry).is_some());
        (!acted).then_some(Ending::Silent)
    }

    /// Whether someone wrote in the daemon's turn that `turn` is of.
    fn asked_here(&self, turn: usize, entries: &[Entry]) -> bool {
        let (_, mut rows) = self.daemon_turn(self.timeline.turns()[turn], entries);
        rows.any(|row| {
            matches!(self.timeline.rows()[row], Row::Message(ix) if is_from_person(&entries[ix]))
        })
    }

    pub(super) fn button_gap(&self) -> Rems {
        if self.chat.is_some() {
            BESIDE
        } else {
            space::SIBLING
        }
    }

    pub(crate) fn set_reactions(
        &mut self,
        entries: &[Entry],
        marks: rho_ui_core::chat::Marks,
        feed: Feed,
        cx: &mut App,
    ) {
        if feed == Feed::Replay {
            self.finish_reactions(cx);
        }
        let previous = std::mem::replace(&mut self.reactions, marks);
        for ix in 0..entries.len() {
            let old = previous.get(ix);
            let new = self.reactions.get(ix);
            if old.is_some() == new.is_some() {
                continue;
            }
            let Some(item) = self.reaction_item(ix) else {
                continue;
            };
            let last = self.reacting.remove(&ix);
            if feed == Feed::Live && self.scroll.on_screen(item) {
                if let Some(at) = motion::Arrival::now(cx) {
                    let start = f32::from(old.is_some());
                    let from = last.map_or(start, |b| b.size(start, cx));
                    let emoji = old.or(new).expect("presence changed").emoji.clone();
                    self.reacting.insert(ix, Badge { at, from, emoji });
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
        for ix in std::mem::take(&mut self.reacting).into_keys() {
            if let Some(item) = self.reaction_item(ix) {
                self.reacted(item, cx);
            }
        }
    }

    pub(crate) fn advance_reactions(&mut self, window: &Window, cx: &mut App) {
        if self.reacting.is_empty() {
            return;
        }
        let mut moving = std::mem::take(&mut self.reacting);
        moving.retain(|&ix, badge| {
            let Some(item) = self.reaction_item(ix) else {
                return false;
            };
            self.reacted(item, cx);
            self.scroll.on_screen(item) && badge.at.sample(cx).is_some()
        });
        if !moving.is_empty() {
            window.request_animation_frame();
            self.reacting = moving;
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
        let reaction = self.reactions.get(ix);
        let moving = self.reacting.get(&ix);
        let emoji = reaction
            .map(|m| &m.emoji)
            .or_else(|| moving.map(|b| &b.emoji))?;
        let size = moving.map_or(1., |b| b.size(f32::from(reaction.is_some()), cx));
        let radius = RADIUS * size;
        let ink = REACTION * size;
        let resolution = REACTION.to_pixels(window.rem_size());
        let bitmap = emojis::get(emoji).and_then(|glyph| {
            self.reaction_images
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

    /// What was said beyond this session at `place`, if it is that: messages
    /// from Discord, what a bot sent or didn't, messages that didn't arrive,
    /// and what the person answered.
    pub(super) fn render_said(
        &self,
        place: Place,
        entries: &[Entry],
        handlers: &Handlers,
        window: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let Row::Message(ix) = *self.timeline.rows().get(place.row)? else {
            return None;
        };
        match &entries[ix] {
            entry if posted_to(entry).is_some() => None,
            Entry::User(message) => message
                .asked()
                .map(|asked| self.render_asked(ix, asked, entries, handlers, window, cx)),
            Entry::Tool(tool) => match tool.sent() {
                Some(SentMessage::To(_)) => None,
                Some(SentMessage::Failed(to)) => Some(self.render_undelivered(ix, tool, to, cx)),
                None => Some(self.render_post(ix, tool, entries, handlers, window, cx)),
            },
            Entry::Notice(notice) if notice.ends_bot_approval() => {
                Some(self.render_work_ended(ix, notice, &handlers.open, cx))
            }
            Entry::Notice(notice) => {
                self.render_answered(ix, notice, &handlers.copy_text, window, cx)
            }
            _ => None,
        }
    }

    /// Entry `ix`: how the work the bot asked to start ended, with what
    /// opens its session.
    fn render_work_ended(
        &self,
        ix: usize,
        notice: &Notice,
        open: &OpenHandler,
        cx: &App,
    ) -> AnyElement {
        let id = SharedString::from(format!("work-{}", self.ix(ix)));
        let said = SharedString::from(notice.title().to_owned());
        let marks = (self.find).marks(self.ix(ix), Field::Card(0, CardPart::Text), cx);
        let started = notice.started_work();
        let icon = match started {
            Some(_) => Lucide::CircleCheck,
            None => Lucide::CircleMinus,
        };
        let away = started
            .as_ref()
            .and_then(|(_, on)| *on)
            .is_some_and(|on| !self.reached.contains(on));
        let muted = cx.theme().muted_foreground;
        let why = away.then(|| {
            div()
                .id(SharedString::from(format!("{id}-unusable")))
                .test_support()
                .aria_label("Not connected")
                .flex_shrink_0()
                .text_color(muted)
                .child("Not connected")
        });
        let button = started.map(|(session, on)| {
            let link = match on {
                Some(on) => Link::SessionOn(on.clone(), session),
                None => Link::Session(session),
            };
            let open = Rc::clone(open);
            Button::new(SharedString::from(format!("{id}-open")))
                .outline()
                .with_size(crate::design::INLINE)
                .flex_shrink_0()
                .icon(Lucide::ArrowRight)
                .label("Open session")
                .disabled(away)
                .on_click(move |_, window, cx| open(&link, window, cx))
        });
        // The button goes under the words where both don't fit.
        let line = h_flex()
            .flex_wrap()
            .gap(space::SIBLING)
            .child(div().max_w_full().child(marks.text(said.clone(), cx)))
            .children(button)
            .children(why);
        aside(note_of(id, icon, said, line, muted)).into_any_element()
    }

    /// Entry `ix`, of messages from Discord: those the turn read.
    fn render_asked(
        &self,
        ix: usize,
        asked: &Asked,
        entries: &[Entry],
        handlers: &Handlers,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let messages = &asked.messages;
        let is_task = asked.task().is_some();
        let at = self.ix(ix);
        let key = SharedString::from(format!("asked-{at}"));
        let opens = folded(messages);
        let open = self.details.get(ix).is_some_and(|shows| shows.is_open());
        let toggle = (opens > 0).then(|| {
            let act = Rc::clone(&handlers.act);
            h_flex().child(
                Button::new(SharedString::from(format!("{key}-earlier")))
                    .ghost()
                    .with_size(crate::design::INLINE)
                    .icon(if open {
                        Lucide::ChevronDown
                    } else {
                        Lucide::ChevronRight
                    })
                    .label(counted(opens, "earlier message"))
                    .on_click(move |_, window, cx| act(Action::Card { entry: ix }, window, cx)),
            )
        });
        let left_out = (asked.older_left_out && (open || opens == 0)).then(|| {
            over(
                format!("{key}-left-out"),
                "Older messages left out".to_owned(),
                cx,
            )
        });
        let whose = is_task.then(|| over(format!("{key}-asked-for"), task_author(asked), cx));
        let mut reactions = messages
            .last()
            .and_then(|last| self.render_reaction(ix, window, reaction_edge(last), cx));
        let lines = (messages.iter().enumerate())
            .skip(if open { 0 } else { opens })
            .map(|(n, said)| {
                let part = |part, text: &str| {
                    let marks = self.find.marks(at, Field::Card(n, part), cx);
                    marks.text(text.to_owned(), cx)
                };
                let bot = if said.bot { " (bot)" } else { "" };
                let text = div()
                    .id(SharedString::from(format!("{key}-message-{n}")))
                    .test_support()
                    .aria_label(format!("{}{bot}: {}", said.name, said.text))
                    .child(if is_task {
                        self.written(ix, cx).into_any_element()
                    } else {
                        part(CardPart::Text, &said.text).into_any_element()
                    });
                // The last is the one that @ed the bot.
                let (reactions, above) = badge(reactions.take_if(|_| n + 1 == messages.len()));
                let (message, variant) = if said.owner {
                    // The side and the picture say whose it is.
                    let message = Message::new().alignment(MessageAlignment::End);
                    (message, BubbleVariant::Muted)
                } else {
                    let name = div().min_w_0().truncate();
                    let header = MessageHeader::new()
                        .pb(above)
                        .child(name.child(part(CardPart::Chip, &said.name)))
                        // A webhook takes any name, the person's too.
                        .children((said.bot).then(|| Tag::secondary().small().child("Bot")));
                    (Message::new().header(header), BubbleVariant::Outline)
                };
                let message = message.when(said.owner, |row| row.mt(above));
                let bubble = Bubble::new()
                    .with_variant(variant)
                    .child(text)
                    .when_some(reactions, Bubble::reactions);
                // A task is the bot's own, in a session not its own.
                let bot = self.bots.iter().find(|(name, _)| **name == said.name);
                let sender = match bot.filter(|_| is_task) {
                    Some((_, of)) => face(*of, bot_face::BESIDE).into_any_element(),
                    None => self.avatars.sender(said).into_any_element(),
                };
                let message = message
                    .avatar_slot(beside(sender))
                    .content(
                        MessageContent::new()
                            // Across first, as in [`Self::reply`].
                            .when(is_task, gpui_kit::Styled::flex_row)
                            .bubble(bubble),
                    )
                    .with_stack_style(gpui_kit::StyleRefinement::default().gap(space::PART));
                // Earlier lines are context, not separate Rho messages.
                if n + 1 == messages.len() {
                    self.discord_row(ix, entries, handlers, (message, said.owner), window, cx)
                } else {
                    message.into_any_element()
                }
            })
            .collect::<Vec<_>>();
        v_flex()
            .id(key)
            .gap(space::GROUP)
            .children(toggle.map(aside))
            .children(left_out.into_iter().chain(whose))
            .children(lines)
            .into_any_element()
    }

    /// A Discord message in the channel or in the opened list of posts.
    pub(crate) fn discord_row(
        &self,
        entry: usize,
        entries: &[Entry],
        handlers: &Handlers,
        (message, right): (Message, bool),
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let ix = self.ix(entry);
        let room = Room::of(window);
        let Some(controls) = self.controls(ix, entries, handlers, room) else {
            return message.into_any_element();
        };
        let reach = Reach::new(MESSAGE_GROUP);
        let menu = more(
            ("discord", Some(controls)),
            ix,
            &reach,
            &handlers.copy_text,
            None,
            None,
            cx,
        );
        let row = match room {
            Room::Sides => h_flex()
                .when(right, gpui_kit::Styled::flex_row_reverse)
                .gap(space::PART)
                .child(message)
                .child(menu),
            Room::Page => v_flex()
                .child(message)
                .child(reach_line(menu).when(right, gpui_kit::Styled::justify_end)),
        };
        reach
            .row(format!("discord-{ix}"), row.w_full())
            .into_any_element()
    }

    /// Entry `ix`, at `row`: the message `tool` sent as the bot. One on its
    /// way or refused, which shows with details, doesn't look sent.
    fn render_post(
        &self,
        ix: usize,
        tool: &ToolCall,
        entries: &[Entry],
        handlers: &Handlers,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let id = SharedString::from(format!("post-{}", self.ix(ix)));
        // The names are other people's text, so not part of the Markdown.
        let mentions = tool.post().map_or_default(|post| self.mentions(post));
        let mentions = (!mentions.is_empty()).then(|| {
            let marks = (self.find).marks(self.ix(ix), Field::Card(0, CardPart::Chip), cx);
            div()
                .id(SharedString::from(format!("{id}-mentions")))
                .test_support()
                .aria_label(mentions.clone())
                .truncate()
                .child(marks.text(mentions, cx))
        });
        let body = v_flex().children(mentions).child(self.written(ix, cx));
        let theme = cx.theme();
        let (said, color) = match tool.status() {
            ToolStatus::Done => {
                // The call's last news is that it was sent.
                let (ix, sent) = (self.ix(ix), tool.updated());
                let controls = self.controls(ix, entries, handlers, Room::of(window));
                let mark = self.render_reaction(ix.now, window, MessageAlignment::End, cx);
                let delivery = self
                    .arrivals
                    .get(tool.id())
                    .filter(|post| self.scroll.animates(post.at))
                    .copied();
                let dots = delivery.filter(|post| post.typed).and_then(|post| {
                    let progress = post.at.sample(cx)?;
                    let foot = self.foot().at(window)?;
                    let above = crate::live::ABOVE_LINE.to_pixels(window.rem_size());
                    Some(Dots {
                        progress,
                        origin: gpui_kit::point(foot.left(), foot.top() + above),
                    })
                });
                let bubble = Self::post_box(
                    ix,
                    (body, dots),
                    (sent, delivery),
                    &handlers.copy_text,
                    (controls, mark),
                    window,
                    cx,
                );
                if let Some(progress) = delivery
                    .filter(|post| !post.typed)
                    .and_then(|post| post.at.sample(cx))
                {
                    window.request_animation_frame();
                    return progress
                        .plain(div().w_full().child(bubble), cx)
                        .into_any_element();
                }
                return bubble;
            }
            ToolStatus::Pending | ToolStatus::Running => {
                ("Sending".to_owned(), theme.muted_foreground)
            }
            ToolStatus::Failed | ToolStatus::Cancelled => {
                let why = why_failed(tool).map(|why| format!("Couldn't send: {why}"));
                (
                    why.unwrap_or_else(|| "Couldn't send".to_owned()),
                    theme.danger,
                )
            }
        };
        v_flex()
            .gap(space::PART)
            .child(note(id, Lucide::Send, said, color))
            .when(
                tool.post()
                    .is_some_and(|post| !post.mentions.is_empty() || !post.text.is_empty()),
                |line| line.child(Self::reply(body, None, None, None, cx)),
            )
            .into_any_element()
    }

    /// The Markdown of entry `ix`, whole.
    pub(super) fn written(&self, ix: usize, cx: &App) -> gpui_kit::Div {
        let parts = self.markdown.get(ix).map_or(&[][..], Vec::as_slice);
        v_flex()
            .gap(space::SIBLING)
            .children(parts.iter().enumerate().map(|(n, part)| {
                let view = message_text(
                    &part.text,
                    ix,
                    self.shown_videos(ix, n),
                    &self.pictures,
                    &self.links,
                    &self.find,
                );
                wide_tables::draw_in_bubble(view, &part.text, message_style(small_text(cx), cx), cx)
            }))
    }

    /// The box of message `ix`, which the bot sent, with what shows once it is
    /// reached for ([`more`]): in the room the bubble leaves beside it, or on a
    /// phone's page on a line under it.
    fn post_box(
        ix: Ix,
        (body, dots): (impl IntoElement, Option<Dots>),
        (arrived, delivery): (Option<DateTime<Utc>>, Option<Delivery>),
        copy_text: &CopyText,
        (controls, mark): (Option<super::message_actions::Controls>, Option<Reaction>),
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let id = SharedString::from(format!("post-{ix}"));
        let reach = Reach::new(MESSAGE_GROUP);
        let body = div()
            .id(SharedString::from(format!("{id}-text")))
            .test_support()
            .child(body);
        let more = more(("post", controls), ix, &reach, copy_text, None, arrived, cx)
            .when_some(delivery, |more, post| more.after(post.at));
        let (mark, above) = badge(mark);
        let row = v_flex()
            .mt(above)
            .id(id.clone())
            .test_support()
            .w_full()
            .gap(space::PART);
        let row = match Room::of(window) {
            Room::Sides => row.child(Self::reply(body, Some(more), mark, dots, cx)),
            Room::Page => row
                .child(Self::reply(body, None, mark, dots, cx))
                .mb(-REACH_LINE_IN_GAP)
                .child(reach_line(more)),
        };
        reach.row(id, row).into_any_element()
    }

    /// `body` in the bot's bubble, and what is `beside` that.
    fn reply(
        body: impl IntoElement,
        beside: Option<OnReach>,
        mark: Option<BubbleReactions>,
        dots: Option<Dots>,
        cx: &App,
    ) -> Message {
        let bubble = Bubble::new()
            .with_variant(BubbleVariant::Outline)
            .when_some(mark, Bubble::reactions);
        let bubble = match dots {
            Some(dots) => dots.progress.reply(bubble, body, dots.origin, cx),
            None => bubble.child(body).into_any_element(),
        };
        // Size the bubble across first. In a column its height can be set
        // before it shrinks to the longest line, making the reply wrap again.
        let row = MessageContent::new()
            .flex_row()
            .items_center()
            .gap(BESIDE)
            .child(bubble)
            .children(beside);
        Message::new().content(row)
    }

    /// The row of `turn` that how it ended stands under: its last, but for a
    /// handoff after it, which that would seem to be about.
    pub(super) fn ending_row(&self, turn: usize, entries: &[Entry]) -> Option<usize> {
        let rows = self.timeline.rows();
        self.timeline.turn_rows(turn).rev().find(
            |&row| !matches!(rows[row], Row::Message(ix) if matches!(entries[ix], Entry::Handoff(_))),
        )
    }

    /// Whether a plain chat shows nothing of `row`, nor under it.
    pub(super) fn is_left_out(&self, row: usize, entries: &[Entry]) -> bool {
        let ends = |turn: usize| {
            self.ending_row(turn, entries) == Some(row) && self.ending(turn, entries).is_some()
        };
        self.is_plain_chat()
            && self.is_hidden(row, entries)
            && !self.timeline.turn_of(row).is_some_and(ends)
    }

    /// Under [`Self::ending_row`] of `turn`: that it failed or stopped, or in
    /// a channel sent nothing.
    pub(super) fn render_ending(
        &self,
        turn: usize,
        entries: &[Entry],
        cx: &App,
    ) -> Option<AnyElement> {
        let theme = cx.theme();
        let id = SharedString::from(format!("ending-{}", self.turn_ix(turn)));
        let muted = theme.muted_foreground;
        let (icon, said, color, whole) = match self.ending(turn, entries)? {
            Ending::Silent => {
                let said = "Ended without an answer.".to_owned();
                (Lucide::CircleMinus, said, muted, None)
            }
            Ending::Cut(CutShort::Failed { reason }) => {
                let whole = reason
                    .as_deref()
                    .map(str::trim)
                    .filter(|why| !why.is_empty());
                let said = whole.map_or_else(
                    || "Couldn't answer.".to_owned(),
                    |why| format!("Couldn't answer. {}", reason::in_short(why)),
                );
                (Lucide::CircleX, said, theme.danger, whole)
            }
            Ending::Cut(cut) => (
                Lucide::CircleMinus,
                Cut::new(cut, None).words(),
                muted,
                None,
            ),
        };
        let whole = whole.map(|whole| SharedString::from(whole.to_owned()));
        let line = note(id, icon, said, color)
            .when_some(whole, |line, whole| line.tooltip(reason::tooltip(whole)));
        Some(line.into_any_element())
    }
}

/// `sender` in the column beside a message's box.
fn beside(sender: impl IntoElement) -> MessageAvatar {
    MessageAvatar::new()
        .min_w(bot_face::BESIDE)
        .rounded_none()
        .bg(gpui_kit::transparent_black())
        .child(sender)
}

/// `body` under the boxes, clear of the column beside them.
pub(super) fn aside(body: impl IntoElement) -> gpui_kit::Div {
    div().pl(bot_face::BESIDE + space::SIBLING).child(body)
}

/// A quiet line over messages from Discord, which says `said` of them.
fn over(id: String, said: String, cx: &App) -> gpui_kit::Div {
    aside(
        div()
            .id(SharedString::from(id))
            .aria_label(said.clone())
            .test_support()
            .min_w_0()
            .truncate()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(said),
    )
}

/// A line of Rho's own words under the boxes.
fn note(
    id: SharedString,
    icon: Lucide,
    said: String,
    color: Hsla,
) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<gpui_kit::Div>> {
    note_of(id, icon, said.clone().into(), said, color)
}

/// [`note`] of `words`, which assistive technology reads as `said`.
fn note_of(
    id: SharedString,
    icon: Lucide,
    said: SharedString,
    words: impl IntoElement,
    color: Hsla,
) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<gpui_kit::Div>> {
    h_flex()
        .id(id)
        .test_support()
        .aria_label(said)
        .items_start()
        .gap(space::SIBLING)
        .text_sm()
        .text_color(color)
        .child(Icon::new(icon).small().flex_shrink_0().mt(rems(0.25)))
        .child(div().min_w_0().child(words))
}

#[cfg(test)]
mod tests {
    use super::ats;

    /// Copy leaves out a name only where Rho put the account in the text.
    #[test]
    fn a_text_ats_a_whole_name() {
        for (text, is_in) in [
            ("John, thanks. @Matt, ready?", true),
            ("Ask @matt.", true),
            ("Ask @matt.smith or @matt-lee", false),
            ("Ask @matthew", false),
            ("Mail me@matt", false),
            ("Ask matt", false),
            ("@m\u{e9}", false),
        ] {
            assert_eq!(ats(text, "matt"), is_in, "{text}");
        }
    }
}
