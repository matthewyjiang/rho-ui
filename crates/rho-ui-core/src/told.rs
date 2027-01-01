//! What the session was told, as lines in the middle of its transcript: the
//! messages between it and other sessions on one, the news Rho gave it, such
//! as a merged pull request or a job that ended, on another under it.
//!
//! What came together is one block, at the first row of it. A session that
//! got a reply in the turn its message came in is on the "Messaged" line, and
//! one that got none on "Message from". A bot's chat has a block only over
//! what it shows of the bot's. What the bot posted in another channel has a line in
//! its place, whatever else its turn shows.
use crate::{
    speaks, CallLink, Entry, NotificationSubject as Subject, Origin, Post, Row, SessionId,
    Timeline, ToolCall, ToolStatus, Urgency,
};
use std::{
    collections::{BTreeMap, VecDeque},
    ops::Range,
};
/// Whether a message came from a person in the chat rather than a note to the agent.
pub fn from_person(origin: Option<&Origin>) -> bool {
    matches!(origin, None | Some(Origin::Discord(_)))
}

/// Whether someone wrote `entry` in the chat, or answered so on a surface.
pub fn is_from_person(entry: &Entry) -> bool {
    match entry {
        Entry::User(message) => from_person(message.origin()),
        Entry::Notice(notice) => notice.is_answer(),
        _ => false,
    }
}

/// What `entry` posted in another channel, or failed to, once that is known:
/// the transcript has only a line of it.
pub fn posted_to(entry: &Entry) -> Option<(&ToolCall, &Post, &str)> {
    let Entry::Tool(tool) = entry else {
        return None;
    };
    let is_over = !matches!(tool.status(), ToolStatus::Pending | ToolStatus::Running);
    let post = tool.post().filter(|_| is_over)?;
    Some((tool, post, post.destination.as_deref()?))
}

/// A session that messages went to or came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contact {
    /// The other session.
    pub session: SessionId,
    /// What to call it where the sidebar doesn't list it, if the message says.
    pub name: Option<String>,
    /// The entry its conversation opens at.
    pub entry: usize,
    /// Whether it needs the person.
    pub asks: bool,
}

/// What a piece of news is about.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Topic {
    /// By its address.
    PullRequest(String),
    Session(SessionId),
    /// Only itself: the entry it is from, and its place there.
    Own(usize, usize),
}

/// An item in a notice, a message or the card of a child that returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct News {
    about: Topic,
    /// Entry of the message, notice or returned child card.
    pub entry: usize,
    /// Item within a notice, zero for a message or card.
    pub item: usize,
    /// Whether the person needs to act.
    pub urgent: bool,
}

impl News {
    fn new(entry: usize, item: usize) -> Self {
        Self {
            about: Topic::Own(entry, item),
            entry,
            item,
            urgent: false,
        }
    }
}

/// What a row says of what the session was told, or sent another one.
#[derive(Debug, Default)]
pub struct Told {
    /// Sessions this row addressed.
    pub to: Vec<Contact>,
    /// Sessions heard from on this row.
    pub from: Vec<Contact>,
    /// News before merging later updates.
    pub news: Vec<News>,
    /// A post to another channel, if any.
    pub posts: Option<Posts>,
}

/// What the bot posted in one channel, with nothing between, or failed to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Posts {
    /// By id.
    pub channel: String,
    /// Whether these posts failed.
    pub failed: bool,
    /// Entry indexes in transcript order.
    pub entries: Vec<usize>,
}

/// The lines of what came together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Block {
    /// Recipients, including sessions that got a reply.
    pub to: Vec<Contact>,
    /// Senders that did not get a reply.
    pub from: Vec<Contact>,
    /// How many messages those of `from` sent.
    pub heard: usize,
    /// One for each thing it is about, as it last stood, what needs the
    /// person first.
    pub news: Vec<News>,
    /// Whether it says what began its turn.
    pub opens: bool,
    /// With nothing of the above.
    pub posts: Option<Posts>,
}

impl Block {
    fn is_empty(&self) -> bool {
        self.to.is_empty() && self.from.is_empty() && self.news.is_empty() && self.posts.is_none()
    }

    /// Adds `told`, the news of one entry: its last word on each topic, but
    /// what needs the person before the rest.
    fn add_news(&mut self, told: Vec<News>) {
        let mut latest: Vec<News> = Vec::new();
        for new in told {
            match latest.iter_mut().find(|news| news.about == new.about) {
                Some(news) if news.urgent => {}
                Some(news) => *news = new,
                None => latest.push(new),
            }
        }
        if (latest.iter()).any(|new| !matches!(new.about, Topic::Own(..))) {
            (self.news).retain(|news| latest.iter().all(|new| new.about != news.about));
        }
        self.news.append(&mut latest);
    }

    /// Whether it stays as its turn's work folds.
    pub fn stays(&self) -> bool {
        self.opens
            || !(self.to.is_empty() && self.from.is_empty())
            || self.news.iter().any(|news| news.urgent)
    }
}

/// Adds `contact` to `to`, once for each session.
fn add(to: &mut Vec<Contact>, contact: Contact) {
    let known = (to.iter_mut()).find(|known| known.session.bare() == contact.session.bare());
    match known {
        Some(known) => {
            known.name = known.name.take().or(contact.name);
            known.asks |= contact.asks;
        }
        None => to.push(contact),
    }
}

/// Rows whose blocks depend on each other: a turn of the daemon's, with the
/// news that began it, and those before it that left nothing between.
#[derive(Debug)]
pub struct Scope {
    /// Rows covered by this scope.
    pub rows: Range<usize>,
    /// Each group keyed by the first row that shows it.
    pub blocks: BTreeMap<usize, Block>,
}

/// Facts that depend on what the reader is looking at, not the timeline.
pub trait View {
    /// Whether a plain chat hides this row under Details.
    fn detail(&self, row: usize, entries: &[Entry]) -> bool;
    /// Fallback name for a sender by message ID.
    fn sender(&self, id: &str) -> Option<String>;
}

/// Which rows tell the session something, and which belong together.
pub struct Grouping<'a> {
    /// Timeline built from the entries passed to the grouping methods.
    pub timeline: &'a Timeline,
    /// Whether the chat hides work and child cards.
    pub plain_chat: bool,
    /// Whether to join parts of the same daemon turn.
    pub tells_ends: bool,
    /// Presentation facts that the timeline alone cannot supply.
    pub view: &'a dyn View,
}

impl std::fmt::Debug for Grouping<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Grouping")
            .field("plain_chat", &self.plain_chat)
            .field("tells_ends", &self.tells_ends)
            .finish_non_exhaustive()
    }
}

impl Grouping<'_> {
    /// What `row` tells, if it does; empty for what only Rho needs.
    pub fn told(&self, row: usize, entries: &[Entry]) -> Option<Told> {
        let Row::Message(ix) = *self.timeline.rows().get(row)? else {
            return None;
        };
        let entry = entries.get(ix).filter(|entry| self.tells(entry))?;
        if let Some(to) = self.messaged(entry) {
            return Some(Told {
                to: vec![Contact {
                    session: to.clone(),
                    name: None,
                    entry: ix,
                    asks: false,
                }],
                ..Told::default()
            });
        }
        if let Some((tool, _, channel)) = posted_to(entry) {
            return Some(Told {
                posts: Some(Posts {
                    channel: channel.to_owned(),
                    failed: tool.status() != ToolStatus::Done,
                    entries: vec![ix],
                }),
                ..Told::default()
            });
        }
        let news = |news| {
            Some(Told {
                news,
                ..Told::default()
            })
        };
        match entry {
            Entry::Wake(wake) => news(
                wake.cards(entries)
                    .enumerate()
                    .map(|(n, (card, _))| News {
                        about: Topic::Own(ix, n),
                        ..News::new(card, 0)
                    })
                    .collect(),
            ),
            Entry::User(message) => match message.origin()? {
                Origin::Session { id, title, .. } => {
                    let name = title.clone().or_else(|| self.view.sender(message.id()));
                    Some(Told {
                        from: vec![Contact {
                            session: id.clone(),
                            name,
                            entry: ix,
                            asks: false,
                        }],
                        ..Told::default()
                    })
                }
                Origin::Rho(_) => Some(Told::default()),
                Origin::Discord(_) => None,
                Origin::Other => news(vec![News::new(ix, 0)]),
            },
            Entry::Notice(notice) if notice.items().is_empty() => news(vec![News {
                urgent: notice.urgency() == Urgency::NeedsYou,
                ..News::new(ix, 0)
            }]),
            Entry::Notice(notice) => {
                let mut told = Told::default();
                for (n, item) in notice.items().iter().enumerate() {
                    match &item.subject {
                        Subject::Session { id } if speaks(item.outcome) => {
                            told.from.push(Contact {
                                session: id.clone().into(),
                                name: Some(untitled(&item.text).to_owned()),
                                entry: ix,
                                asks: notice.item_urgency(item) == Urgency::NeedsYou,
                            });
                        }
                        subject => {
                            let mut story = News::new(ix, n);
                            story.urgent = notice.item_urgency(item) == Urgency::NeedsYou;
                            story.about = match subject {
                                Subject::PullRequest { url, .. } => Topic::PullRequest(url.clone()),
                                Subject::Session { id } => Topic::Session(id.clone().into()),
                                _ => story.about,
                            };
                            told.news.push(story);
                        }
                    }
                }
                Some(told)
            }
            _ => None,
        }
    }

    /// Whether this row belongs to the news, including silent notices.
    pub fn is_told(&self, row: usize, entries: &[Entry]) -> bool {
        matches!(self.timeline.rows().get(row), Some(Row::Message(ix))
            if entries.get(*ix).is_some_and(|entry| self.tells(entry)))
    }

    /// Whether `entry` tells something, or is one that only Rho needs.
    pub fn tells(&self, entry: &Entry) -> bool {
        match entry {
            Entry::Wake(_) => true,
            Entry::User(_) => !is_from_person(entry),
            Entry::Notice(notice) => notice.is_card() && !notice.is_said(),
            entry => self.messaged(entry).is_some() || posted_to(entry).is_some(),
        }
    }

    /// The first row of the daemon's turn that `turn` opens: the news and the
    /// answers right above its opener are what began it.
    fn turn_start(&self, turn: usize, entries: &[Entry]) -> usize {
        let is_news = |row: &usize| {
            matches!(self.timeline.rows()[*row], Row::Message(ix)
                if matches!(&entries[ix], Entry::Notice(notice)
                    if notice.is_answer() || self.is_told(*row, entries)))
        };
        let opener = self.timeline.turns()[turn];
        opener - (0..opener).rev().take_while(is_news).count()
    }

    /// The daemon's turn that `row` is in, by its turns here, with its rows.
    /// Rows before the first are one too.
    pub fn daemon_turn(&self, row: usize, entries: &[Entry]) -> (Range<usize>, Range<usize>) {
        let turns = self.timeline.turns().len();
        let start = |turn: usize| match turn {
            turn if turn < turns => self.turn_start(turn, entries),
            _ => self.timeline.rows().len(),
        };
        let joined = |turn: usize| {
            if self.tells_ends {
                self.timeline.joined(turn, entries)
            } else {
                turn..turn + 1
            }
        };
        let mut turn = match self.timeline.turn_of(row) {
            Some(turn) => joined(turn),
            None => 0..0,
        };
        if turn.end < turns && row >= start(turn.end) {
            turn = joined(turn.end);
        }
        let first = if turn.is_empty() {
            0
        } else {
            start(turn.start)
        };
        let end = start(turn.end);
        (turn, first..end)
    }

    /// News carries over a silent turn. In a plain chat it can also join
    /// a message or post at the end of a turn, up to the last bubble.
    fn carries_over(&self, (turn, rows): &(Range<usize>, Range<usize>), entries: &[Entry]) -> bool {
        if turn
            .end
            .checked_sub(1)
            .is_some_and(|turn| self.timeline.cut_short(turn, entries).is_some())
        {
            return false;
        }
        for row in rows.clone().rev() {
            if self.is_told(row, entries) {
                if let Row::Message(ix) = self.timeline.rows()[row] {
                    let entry = &entries[ix];
                    if posted_to(entry).is_some()
                        || (self.plain_chat && self.messaged(entry).is_some())
                    {
                        return self.plain_chat;
                    }
                }
            } else if !self.view.detail(row, entries) {
                return false;
            }
        }
        true
    }

    /// The complete set of blocks that can affect this row.
    pub fn scope(&self, row: usize, entries: &[Entry]) -> Scope {
        let mut turns = VecDeque::from([self.daemon_turn(row, entries)]);
        while let Some(above) = turns[0].1.start.checked_sub(1) {
            let above = self.daemon_turn(above, entries);
            let goes_on = self.is_told(turns[0].1.start, entries);
            if !goes_on || !self.carries_over(&above, entries) {
                break;
            }
            turns.push_front(above);
        }
        while let Some(last) = turns.back().filter(|last| self.carries_over(last, entries)) {
            let below = last.1.end;
            if !self.is_told(below, entries) {
                break;
            }
            turns.push_back(self.daemon_turn(below, entries));
        }
        let turns: Vec<_> = turns.into_iter().map(|(_, rows)| rows).collect();
        self.scoped(&turns, entries)
    }

    /// The scope of the daemon turns with the rows `turns`.
    fn scoped(&self, turns: &[Range<usize>], entries: &[Entry]) -> Scope {
        let rows = turns[0].start..turns.last().map_or(0, |turn| turn.end);
        let mut told = BTreeMap::new();
        for turn in turns {
            let says = |row| Some((row, self.told(row, entries)?));
            let mut says: BTreeMap<_, _> = turn.clone().filter_map(says).collect();
            join_replies(&mut says, |row| self.timeline.turn_of(row));
            told.append(&mut says);
        }

        let mut blocks = BTreeMap::new();
        let mut block = Block::default();
        let mut at = None;
        // Whether only what isn't the agent's came since a turn began.
        let mut opening = false;
        let mut has_shown = false;
        for row in rows.clone() {
            let entry = match self.timeline.rows()[row] {
                Row::Message(ix) => Some(&entries[ix]),
                Row::Work(_) => None,
            };
            if matches!(entry, Some(Entry::Wake(_) | Entry::User(_))) {
                opening = true;
                block.opens |= at.is_some();
            }
            if let Some(told) = told.remove(&row) {
                let Told {
                    to,
                    from,
                    news,
                    posts,
                } = told;
                if let Some(posts) = posts {
                    has_shown = true;
                    opening = false;
                    if let Some(above) = (block.posts.as_mut()).filter(|above| {
                        (&above.channel, above.failed) == (&posts.channel, posts.failed)
                    }) {
                        above.entries.extend(posts.entries);
                    } else {
                        close(&mut blocks, &mut at, &mut block);
                        at = Some(row);
                        block.posts = Some(posts);
                    }
                    continue;
                }
                if !(to.is_empty() && from.is_empty() && news.is_empty()) {
                    if block.posts.is_some() {
                        close(&mut blocks, &mut at, &mut block);
                    }
                    at.get_or_insert(row);
                    block.opens |= opening;
                }
                block.heard += from.len();
                for to in to {
                    add(&mut block.to, to);
                }
                for from in from {
                    add(&mut block.from, from);
                }
                block.add_news(news);
                continue;
            }
            if self.view.detail(row, entries) {
                continue;
            }
            // Nothing the bot wrote, for the lines over it.
            if self.plain_chat && entry.is_some_and(is_from_person) {
                block = Block {
                    to: std::mem::take(&mut block.to),
                    posts: block.posts.take(),
                    ..Block::default()
                };
            }
            has_shown = true;
            close(&mut blocks, &mut at, &mut block);
            opening &= matches!(
                entry,
                Some(Entry::Compaction(_) | Entry::Handoff(_) | Entry::User(_) | Entry::Wake(_))
            ) || entry.is_some_and(is_from_person);
        }
        let is_cut = || {
            let turn = rows
                .end
                .checked_sub(1)
                .and_then(|row| self.timeline.turn_of(row));
            turn.is_some_and(|turn| self.timeline.cut_short(turn, entries).is_some())
        };
        if self.plain_chat && !is_cut() {
            block.from.clear();
            block.news.clear();
            if !has_shown {
                block.to.clear();
            }
        }
        close(&mut blocks, &mut at, &mut block);
        for block in blocks.values_mut() {
            block.news.sort_by_key(|news| !news.urgent);
        }
        Scope { rows, blocks }
    }
    /// The session a message went to with `entry`, if the line of its turn's
    /// messages counts it. Only a plain chat, which has no cards, counts one
    /// that the message started.
    fn messaged<'a>(&self, entry: &'a Entry) -> Option<&'a SessionId> {
        match entry {
            Entry::Child(call) if self.plain_chat => match call.link() {
                CallLink::Started(session) => Some(session),
                CallLink::Named(_) | CallLink::Subagent { .. } => None,
            },
            entry => entry.sent_to(),
        }
    }
}

/// A notification's name without the outcome that precedes it.
pub fn untitled(text: &str) -> &str {
    text.split_once(" · ").map_or(text, |(_, name)| name)
}

/// Puts the rows gathered in `block`, the first at `at`, in `blocks`.
fn close(blocks: &mut BTreeMap<usize, Block>, at: &mut Option<usize>, block: &mut Block) {
    let block = std::mem::take(block);
    if let Some(at) = at.take().filter(|_| !block.is_empty()) {
        blocks.insert(at, block);
    }
}

/// Joins what the rows of one turn, `told`, sent a session with what they
/// heard of it before, if a message followed that: where it came in. What
/// was sent to others is at the first of that since a message came in,
/// which `part` of the turn tells.
fn join_replies(told: &mut BTreeMap<usize, Told>, part: impl Fn(usize) -> Option<usize>) {
    let is = |a: &Contact, b: &Contact| a.session.bare() == b.session.bare();
    let mut sent = Vec::new();
    let mut heard = Vec::new();
    for (row, told) in told.iter_mut() {
        sent.extend(told.to.drain(..).map(|to| (*row, to)));
        heard.extend(told.from.iter().map(|from| (*row, from.clone())));
    }
    let first_heard = |of: &Contact| heard.iter().find(|(_, from)| is(from, of));
    let replies = |row: usize, to: &Contact| first_heard(to).is_some_and(|(heard, _)| *heard < row);
    let unasked: Vec<_> = (sent.iter())
        .filter(|(row, to)| !replies(*row, to))
        .collect();
    let unasked_at = |row| unasked.iter().find(|(first, _)| part(*first) == part(row));
    for (row, to) in &sent {
        let before = unasked.iter().find(|(_, first)| is(first, to));
        let line = match before {
            Some((first, _)) => {
                let row = if replies(*row, to) { first } else { row };
                unasked_at(*row).map(|(row, _)| (*row, to))
            }
            None => first_heard(to).map(|(row, from)| (*row, from)),
        };
        if let Some((row, contact)) = line {
            if let Some(told) = told.get_mut(&row) {
                let to = Contact {
                    asks: false,
                    ..contact.clone()
                };
                add(&mut told.to, to);
            }
        }
    }
    for told in told.values_mut() {
        (told.from).retain(|from| {
            !sent
                .iter()
                .any(|(row, to)| is(to, from) && replies(*row, to))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn news(about: Topic, entry: usize) -> News {
        News {
            about,
            ..News::new(entry, 0)
        }
    }
    /// A later card takes the place of what is there of the same pull
    /// request, and of its own news on it what needs the person stays. News
    /// about nothing else, as of two subagents that returned at once, all does.
    #[test]
    fn the_latest_of_each_topic_stays() {
        let pr = || Topic::PullRequest("5".to_owned());
        let mut block = Block::default();
        block.add_news(vec![news(pr(), 0)]);
        block.add_news(vec![news(Topic::Own(1, 0), 1), news(Topic::Own(1, 1), 2)]);
        block.add_news(vec![
            News {
                urgent: true,
                ..news(pr(), 3)
            },
            news(pr(), 4),
        ]);
        let left: Vec<_> = block.news.iter().map(|news| news.entry).collect();
        assert_eq!(left, [1, 2, 3]);
    }
}
