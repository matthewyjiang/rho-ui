//! What the session was told, as lines in the middle of its transcript: the
//! messages between it and other sessions on one, the news Rho gave it, such
//! as a merged pull request or a job that ended, on another under it.
//!
//! What came together is one block, at the first row of it. A session that
//! got a reply in the turn its message came in is on the "Messaged" line, and
//! one that got none on "Message from". A bot's chat has a block only over
//! what it shows of the bot's. What the bot posted in another channel has a line in
//! its place, whatever else its turn shows.

mod draw;

use std::{
    collections::{BTreeMap, VecDeque},
    ops::Range,
    rc::Rc,
};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::{App, SharedString};
use rho_ui_core::{
    speaks, CallLink, Entry, Notice, NotificationItem, NotificationOutcome as Outcome,
    NotificationSubject as Subject, Origin, Row, SessionId, ToolStatus, Urgency,
};

use super::{
    chat, child_card,
    find::{CardPart, Field},
    messaged::named,
    Transcript,
};
use crate::{link::Link, plain};

/// How many pieces of news a line names before it counts the rest.
const NAMED: usize = 3;

/// A session that messages went to or came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Contact {
    pub(super) session: SessionId,
    /// What to call it where the sidebar doesn't list it, if the message says.
    pub(super) name: Option<SharedString>,
    /// The entry its conversation opens at.
    pub(super) entry: usize,
    /// Whether it needs the person.
    pub(super) asks: bool,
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

/// One piece of news: an icon and a name.
#[derive(Clone, Debug, PartialEq, Eq)]
struct News {
    /// Later news of the same takes its place.
    about: Topic,
    icon: Lucide,
    /// The session it is about, whose mark it has instead.
    session: Option<SessionId>,
    name: SharedString,
    /// What happened, where the icon doesn't say.
    word: &'static str,
    /// All of it, for the list, the tooltip and a screen reader.
    whole: SharedString,
    urgent: bool,
    link: Option<Link>,
}

impl News {
    /// The `n`th of entry `entry`.
    fn new((entry, n): (usize, usize), icon: Lucide, name: SharedString) -> Self {
        Self {
            about: Topic::Own(entry, n),
            icon,
            session: None,
            whole: name.clone(),
            name,
            word: "",
            urgent: false,
            link: Some(Link::News(entry, n)),
        }
    }

    /// The news of `item`, the one `at` of `notice`.
    fn of(at: (usize, usize), notice: &Notice, item: &NotificationItem) -> Self {
        let whole = SharedString::from(item.text.clone());
        let mut news = match &item.subject {
            Subject::PullRequest { id, url } => {
                let icon = match item.outcome {
                    Outcome::Merged => Lucide::GitMerge,
                    Outcome::Closed => Lucide::GitPullRequestClosed,
                    _ => Lucide::GitPullRequest,
                };
                Self {
                    about: Topic::PullRequest(url.clone()),
                    whole: format!("{}#{}: {whole}", id.name, id.number).into(),
                    ..Self::new(at, icon, format!("#{}", id.number).into())
                }
            }
            subject => {
                let (icon, name) = match subject {
                    Subject::Trigger { name } => (Lucide::Zap, name.clone().into()),
                    Subject::Process { .. } => (Lucide::SquareTerminal, untitled(&item.text)),
                    Subject::Workflow { .. } => (Lucide::Workflow, untitled(&item.text)),
                    Subject::Subagent { .. } => (Lucide::Bot, untitled(&item.text)),
                    Subject::Session { .. } => (Lucide::MessageSquare, untitled(&item.text)),
                    Subject::Answer => (Lucide::MessageCircleQuestionMark, whole.clone()),
                    _ => (Lucide::Bell, whole.clone()),
                };
                Self {
                    whole,
                    ..Self::new(at, icon, name)
                }
            }
        };
        if let Subject::Session { id } = &item.subject {
            let session = SessionId::from(id.clone());
            news.about = Topic::Session(session.clone());
            news.link = Some(Link::Messages(session.clone(), at.0));
            news.session = Some(session);
        }
        // A question whose answer isn't known has nothing more to show.
        if matches!(item.subject, Subject::Answer) && notice.description().is_none() {
            news.link = None;
        }
        news.word = word(item.outcome);
        news.urgent = notice.item_urgency(item) == Urgency::NeedsYou;
        news
    }
}

/// `outcome` in a word, where the icon doesn't say it.
fn word(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Merged => "merged",
        Outcome::Closed => "closed",
        Outcome::ChecksPassed => "passed",
        Outcome::ChecksFailed | Outcome::Failed | Outcome::FailedToStart => "failed",
        Outcome::ChecksFinished => "checked",
        Outcome::NewCommits => "pushed",
        Outcome::NewComments => "commented",
        Outcome::MergeConflict => "conflicts",
        Outcome::WatchStopped => "unwatched",
        Outcome::Unreadable => "unreadable",
        Outcome::TimedOut => "timed out",
        Outcome::Interrupted => "interrupted",
        Outcome::Cancelled => "stopped",
        _ => "",
    }
}

/// `text`, "Completed · cargo test", without how it ended.
fn untitled(text: &str) -> SharedString {
    let name = text.split_once(" · ").map_or(text, |(_, name)| name);
    name.to_owned().into()
}

/// What a row says of what the session was told, or sent another one.
#[derive(Default)]
struct Told {
    to: Vec<Contact>,
    from: Vec<Contact>,
    news: Vec<News>,
    posts: Option<Posts>,
}

/// What the bot posted in one channel, with nothing between, or failed to.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Posts {
    /// By id.
    channel: String,
    failed: bool,
    entries: Vec<usize>,
}

impl Posts {
    fn verb(&self) -> SharedString {
        match (self.entries.len(), self.failed) {
            (1, false) => "Posted to".into(),
            (1, true) => "Couldn't post to".into(),
            (many, false) => format!("{many} posts to").into(),
            (many, true) => format!("{many} failed posts to").into(),
        }
    }
}

/// The lines of what came together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Block {
    to: Vec<Contact>,
    from: Vec<Contact>,
    /// How many messages those of `from` sent.
    heard: usize,
    /// One for each thing it is about, as it last stood, what needs the
    /// person first.
    news: Vec<News>,
    /// Whether it says what began its turn.
    opens: bool,
    /// With nothing of the above.
    posts: Option<Posts>,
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
    fn stays(&self) -> bool {
        self.opens
            || !(self.to.is_empty() && self.from.is_empty())
            || self.news.iter().any(|news| news.urgent)
    }

    fn verb(&self) -> SharedString {
        match (self.heard, self.from.len()) {
            (1, _) => "Message from".into(),
            (heard, 1) => format!("{heard} messages from").into(),
            _ => "Messages from".into(),
        }
    }

    /// The news its line names, each as it reads there.
    fn listed(&self) -> impl Iterator<Item = (&News, SharedString)> {
        let alone = self.news.len() == 1;
        self.news.iter().take(NAMED).map(move |news| {
            let says = !news.word.is_empty() && (alone || news.urgent);
            let name = if says {
                format!("{} {}", news.name, news.word).into()
            } else {
                news.name.clone()
            };
            (news, name)
        })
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
pub(super) struct Scope {
    rows: Range<usize>,
    blocks: BTreeMap<usize, Block>,
}

/// The scopes looked at since the transcript last changed.
#[derive(Default)]
pub(super) struct Scopes {
    by_row: BTreeMap<usize, Rc<Scope>>,
}

impl Scopes {
    pub(super) fn clear(&mut self) {
        self.by_row.clear();
    }
}

impl Transcript {
    /// What `row` tells, if it does; empty for what only Rho needs.
    fn told(&self, row: usize, entries: &[Entry]) -> Option<Told> {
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
        if let Some((tool, _, channel)) = chat::posted_to(entry) {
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
                (wake.children(entries).enumerate())
                    .map(|(n, call)| News {
                        link: call.link().session().cloned().map(Link::Session),
                        ..News::new(
                            (ix, n),
                            Lucide::Bot,
                            child_card::title(call, self.linked(call)),
                        )
                    })
                    .collect(),
            ),
            Entry::User(message) => match message.origin()? {
                Origin::Session { id, title, .. } => {
                    let title = title.clone().map(SharedString::from);
                    let name = title.or_else(|| self.senders.get(message.id()).cloned());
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
                Origin::Other => {
                    let lead = plain::lead(message.text(), plain::Lead::Words);
                    news(vec![News::new(
                        (ix, 0),
                        Lucide::MessageSquare,
                        lead.unwrap_or_else(|| "A message".into()),
                    )])
                }
            },
            Entry::Notice(notice) if notice.items().is_empty() => {
                let mut card = News::new((ix, 0), Lucide::Bell, notice.title().to_owned().into());
                card.urgent = notice.urgency() == Urgency::NeedsYou;
                news(vec![card])
            }
            Entry::Notice(notice) => {
                let mut told = Told::default();
                for (n, item) in notice.items().iter().enumerate() {
                    match &item.subject {
                        Subject::Session { id } if speaks(item.outcome) => {
                            told.from.push(Contact {
                                session: id.clone().into(),
                                name: Some(untitled(&item.text)),
                                entry: ix,
                                asks: notice.item_urgency(item) == Urgency::NeedsYou,
                            });
                        }
                        _ => told.news.push(News::of((ix, n), notice, item)),
                    }
                }
                Some(told)
            }
            _ => None,
        }
    }

    pub(super) fn is_told(&self, row: usize, entries: &[Entry]) -> bool {
        matches!(self.timeline.rows().get(row), Some(Row::Message(ix))
            if entries.get(*ix).is_some_and(|entry| self.tells(entry)))
    }

    /// Whether `entry` tells something, or is one that only Rho needs.
    fn tells(&self, entry: &Entry) -> bool {
        match entry {
            Entry::Wake(_) => true,
            Entry::User(message) => message.origin().is_some() && message.asked().is_none(),
            Entry::Notice(notice) => notice.is_card() && !notice.is_said(),
            entry => self.messaged(entry).is_some() || chat::posted_to(entry).is_some(),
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
    pub(super) fn daemon_turn(
        &self,
        row: usize,
        entries: &[Entry],
    ) -> (Range<usize>, Range<usize>) {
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

    /// Whether nothing shows of a daemon turn but what it was told, so that
    /// the next one's news goes on from its own.
    fn is_silent(&self, (turn, rows): &(Range<usize>, Range<usize>), entries: &[Entry]) -> bool {
        let cut = |turn| self.timeline.cut_short(turn, entries).is_some();
        let is_post = |row: usize| matches!(self.timeline.rows()[row], Row::Message(ix) if chat::posted_to(&entries[ix]).is_some());
        let shows = |row| {
            if self.is_told(row, entries) {
                is_post(row)
            } else {
                !self.is_chat_detail(row, entries)
            }
        };
        !(turn.end.checked_sub(1)).is_some_and(cut) && !rows.clone().any(shows)
    }

    fn scope(&self, row: usize, entries: &[Entry]) -> Rc<Scope> {
        if let Some((_, scope)) = self.scopes.borrow().by_row.range(..=row).next_back() {
            if scope.rows.contains(&row) {
                return Rc::clone(scope);
            }
        }
        let mut turns = VecDeque::from([self.daemon_turn(row, entries)]);
        while let Some(above) = turns[0].1.start.checked_sub(1) {
            let above = self.daemon_turn(above, entries);
            let goes_on = self.is_told(turns[0].1.start, entries);
            if !goes_on || !self.is_silent(&above, entries) {
                break;
            }
            turns.push_front(above);
        }
        while let Some(last) = turns.back().filter(|last| self.is_silent(last, entries)) {
            let below = last.1.end;
            if !self.is_told(below, entries) {
                break;
            }
            turns.push_back(self.daemon_turn(below, entries));
        }
        let turns: Vec<_> = turns.into_iter().map(|(_, rows)| rows).collect();
        let scope = Rc::new(self.scoped(&turns, entries));
        let mut scopes = self.scopes.borrow_mut();
        scopes.by_row.insert(scope.rows.start, Rc::clone(&scope));
        scope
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
            if self.is_chat_detail(row, entries) {
                continue;
            }
            // Nothing the bot wrote, for the lines over it.
            if self.is_plain_chat() && entry.is_some_and(chat::is_from_person) {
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
            ) || entry.is_some_and(chat::is_from_person);
        }
        let is_cut = || {
            let turn = rows
                .end
                .checked_sub(1)
                .and_then(|row| self.timeline.turn_of(row));
            turn.is_some_and(|turn| self.timeline.cut_short(turn, entries).is_some())
        };
        if self.is_plain_chat() && !is_cut() {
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

    /// The block at `row`, if one is there.
    pub(super) fn block(&self, row: usize, entries: &[Entry]) -> Option<Block> {
        let scope = self.scope(row, entries);
        scope.blocks.get(&row).cloned()
    }

    /// Whether `row` shows nothing, as a block above it has what it tells, or
    /// only Rho needs it.
    pub(super) fn is_in_block(&self, row: usize, entries: &[Entry]) -> bool {
        self.is_told(row, entries) && !self.scope(row, entries).blocks.contains_key(&row)
    }

    /// Whether `row` has a block that stays as its turn's work folds.
    pub(super) fn stays_told(&self, row: usize, entries: &[Entry]) -> bool {
        self.is_told(row, entries)
            && (self.scope(row, entries).blocks.get(&row)).is_some_and(Block::stays)
    }

    /// The names of sessions may have changed: finds them again in the lines.
    pub(crate) fn renamed(&mut self, entries: &[Entry], cx: &mut App) {
        if self.find.is_idle() {
            return;
        }
        for ix in 0..entries.len() {
            if self.tells(&entries[ix]) {
                self.find_again(ix..ix + 1, entries, cx);
            }
        }
    }

    /// What `rows` tell may have changed, or moved to other lines: gives the
    /// rows whose lines depend on it the items they take now, and measures
    /// and searches what they tell again.
    pub(super) fn retell(&mut self, rows: Range<usize>, entries: &[Entry], cx: &mut App) {
        self.scopes.get_mut().clear();
        let count = self.timeline.rows().len();
        let Some(last) = count.checked_sub(1) else {
            return;
        };
        // The scopes beside them too, which may have given or taken some.
        let mut start = self.scope(rows.start.min(last), entries).rows.start;
        if let Some(above) = start.checked_sub(1) {
            start = self.scope(above, entries).rows.start;
        }
        let below = rows.end.saturating_sub(1).min(last);
        let mut end = self.scope(below, entries).rows.end;
        if end < count {
            end = self.scope(end, entries).rows.end;
        }
        for row in start..end {
            let items = self.item_count(row, entries);
            if self.items.borrow().of(row..row + 1).len() != items {
                let resized = self.items.borrow_mut().resize(row, items);
                self.splice(resized, cx);
            }
            let Row::Message(ix) = self.timeline.rows()[row] else {
                continue;
            };
            if self.is_told(row, entries) {
                self.remeasure(row..row + 1, cx);
                self.find_again(ix..ix + 1, entries, cx);
            }
        }
    }

    /// The row of the line that entry `ix` is in, and what opens all of it
    /// there, if it is in one that opens.
    pub(super) fn story(&self, ix: usize, entries: &[Entry]) -> Option<(usize, Link)> {
        let row = self.timeline.row_of(ix)?;
        let Some(told) = self.told(row, entries) else {
            let opens = matches!(&entries[ix], Entry::Notice(notice)
                if !notice.is_card() && notice.description().is_some());
            return (opens && !self.is_hidden(row, entries)).then_some((row, Link::News(ix, 0)));
        };
        let scope = self.scope(row, entries);
        let (head, _) = scope.blocks.range(..=row).next_back()?;
        let link = if told.posts.is_some() {
            Link::Posts(ix)
        } else if let Some(whom) = told.to.first().or(told.from.first()) {
            Link::Messages(whom.session.clone(), ix)
        } else {
            told.news.into_iter().next()?.link?
        };
        Some((*head, link))
    }

    /// What can be found in the lines of the block at `row`: the names.
    pub(super) fn told_names(
        &self,
        row: usize,
        entries: &[Entry],
        cx: &App,
    ) -> Vec<(Field, SharedString)> {
        let Some(block) = self.block(row, entries) else {
            return match self.timeline.rows()[row] {
                Row::Message(ix) if matches!(&entries[ix], Entry::Notice(it) if !it.is_card()) => {
                    vec![(Field::Card(0, CardPart::Text), plain_title(&entries[ix]))]
                }
                _ => Vec::new(),
            };
        };
        let whom = [&block.to, &block.from].into_iter().enumerate();
        let whom = whom
            .filter(|(_, whom)| !whom.is_empty())
            .map(|(n, whom)| (n, named(&self.parties(whom, entries, cx))));
        let news = block
            .listed()
            .enumerate()
            .map(|(n, (_, name))| (n + 2, name));
        let posts = block
            .posts
            .iter()
            .map(|posts| (0, self.channel(&posts.channel)));
        whom.chain(news)
            .chain(posts)
            .map(|(n, name)| (Field::Card(n, CardPart::Text), name))
            .collect()
    }

    /// The entries whose posts the line of entry `ix` stands for.
    pub(crate) fn posts_of(&self, ix: usize, entries: &[Entry]) -> Vec<usize> {
        let scope = (self.timeline.row_of(ix)).map(|row| self.scope(row, entries));
        let blocks = scope.iter().flat_map(|scope| scope.blocks.values());
        let mut posts = blocks.filter_map(|block| block.posts.as_ref());
        let posts = posts.find(|posts| posts.entries.contains(&ix));
        posts.map_or_else(|| vec![ix], |posts| posts.entries.clone())
    }

    /// The icon and the name of the news that item `item` of entry `ix` is.
    pub(crate) fn news_of(
        &self,
        ix: usize,
        item: usize,
        entries: &[Entry],
    ) -> Option<(Lucide, SharedString)> {
        let told = self.told(self.timeline.row_of(ix)?, entries);
        let is_it = |news: &News| news.link == Some(Link::News(ix, item));
        match told.and_then(|told| told.news.into_iter().find(is_it)) {
            Some(news) => Some((news.icon, news.name)),
            None => Some((Lucide::Bell, plain_title(entries.get(ix)?))),
        }
    }

    /// The session a message went to with `entry`, if the line of its turn's
    /// messages counts it. Only a plain chat, which has no cards, counts one
    /// that the message started.
    fn messaged<'a>(&self, entry: &'a Entry) -> Option<&'a SessionId> {
        match entry {
            Entry::Child(call) if self.is_plain_chat() => match call.link() {
                CallLink::Started(session) => Some(session),
                CallLink::Named(_) | CallLink::Subagent { .. } => None,
            },
            entry => entry.sent_to(),
        }
    }
}

/// The title of `entry`, a plain notice.
fn plain_title(entry: &Entry) -> SharedString {
    match entry {
        Entry::Notice(notice) => notice.title().to_owned().into(),
        _ => SharedString::default(),
    }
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

    fn news(about: Topic, name: &'static str) -> News {
        News {
            about,
            ..News::new((0, 0), Lucide::Bell, name.into())
        }
    }

    /// A later card takes the place of what is there of the same pull
    /// request, and of its own news on it what needs the person stays. News
    /// about nothing else, as of two subagents that returned at once, all does.
    #[test]
    fn the_latest_of_each_topic_stays() {
        let pr = || Topic::PullRequest("5".to_owned());
        let mut block = Block::default();
        block.add_news(vec![news(pr(), "pushed")]);
        block.add_news(vec![
            news(Topic::Own(1, 0), "one"),
            news(Topic::Own(1, 1), "two"),
        ]);
        block.add_news(vec![
            News {
                urgent: true,
                ..news(pr(), "failed")
            },
            news(pr(), "unwatched"),
        ]);
        let left: Vec<_> = block.news.iter().map(|news| &*news.name).collect();
        assert_eq!(left, ["one", "two", "failed"]);
    }
}
