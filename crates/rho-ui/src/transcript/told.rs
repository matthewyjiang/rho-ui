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

use std::{collections::BTreeMap, ops::Range, rc::Rc};

use super::{
    child_card,
    find::{CardPart, Field},
    messaged::named,
    Transcript,
};
use crate::{link::Link, plain};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::{App, SharedString};
use rho_ui_core::{
    told::{self, Contact, Grouping, Posts},
    Entry, Notice, NotificationItem, NotificationOutcome as Outcome,
    NotificationSubject as Subject, Row, SessionId,
};

/// How many pieces of news a line names before it counts the rest.
const NAMED: usize = 3;

/// One piece of news: an icon and a name.
#[derive(Clone, Debug, PartialEq, Eq)]
struct News {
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
            Subject::PullRequest { id, .. } => {
                let icon = match item.outcome {
                    Outcome::Merged => Lucide::GitMerge,
                    Outcome::Closed => Lucide::GitPullRequestClosed,
                    _ => Lucide::GitPullRequest,
                };
                Self {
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
            news.link = Some(Link::Messages(session.clone(), at.0));
            news.session = Some(session);
        }
        // A question whose answer isn't known has nothing more to show.
        if matches!(item.subject, Subject::Answer) && notice.description().is_none() {
            news.link = None;
        }
        news.word = word(item.outcome);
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
    told::untitled(text).to_owned().into()
}

fn post_verb(posts: &Posts) -> SharedString {
    match (posts.entries.len(), posts.failed) {
        (1, false) => "Posted to".into(),
        (1, true) => "Couldn't post to".into(),
        (many, false) => format!("{many} posts to").into(),
        (many, true) => format!("{many} failed posts to").into(),
    }
}

/// The lines of what came together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Block {
    stays: bool,
    to: Vec<Contact>,
    from: Vec<Contact>,
    /// How many messages those of `from` sent.
    heard: usize,
    /// One for each thing it is about, as it last stood, what needs the
    /// person first.
    news: Vec<News>,
    posts: Option<Posts>,
}
impl Block {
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

struct Scope {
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

impl told::View for Transcript {
    fn detail(&self, row: usize, entries: &[Entry]) -> bool {
        self.is_chat_detail(row, entries)
    }
    fn sender(&self, id: &str) -> Option<String> {
        self.senders.get(id).map(ToString::to_string)
    }
}
impl Transcript {
    fn grouping(&self) -> Grouping<'_> {
        Grouping {
            timeline: &self.timeline,
            plain_chat: self.is_plain_chat(),
            tells_ends: self.tells_ends,
            view: self,
        }
    }

    fn news_item(&self, source: &told::News, entries: &[Entry]) -> News {
        let at = (source.entry, source.item);
        let mut news = match &entries[source.entry] {
            Entry::Child(call) => News {
                link: call.link().session().cloned().map(Link::Session),
                ..News::new(at, Lucide::Bot, child_card::title(call, self.linked(call)))
            },
            Entry::User(message) => {
                let lead = plain::lead(message.text(), plain::Lead::Words);
                News::new(
                    at,
                    Lucide::MessageSquare,
                    lead.unwrap_or_else(|| "A message".into()),
                )
            }
            Entry::Notice(notice) if notice.items().is_empty() => {
                News::new(at, Lucide::Bell, notice.title().to_owned().into())
            }
            Entry::Notice(notice) => News::of(at, notice, &notice.items()[source.item]),
            _ => unreachable!("only a child card, message or notice has news"),
        };
        news.urgent = source.urgent;
        news
    }

    pub(super) fn is_told(&self, row: usize, entries: &[Entry]) -> bool {
        self.grouping().is_told(row, entries)
    }

    pub(super) fn daemon_turn(
        &self,
        row: usize,
        entries: &[Entry],
    ) -> (Range<usize>, Range<usize>) {
        self.grouping().daemon_turn(row, entries)
    }

    fn scope(&self, row: usize, entries: &[Entry]) -> Rc<Scope> {
        if let Some((_, scope)) = self.scopes.borrow().by_row.range(..=row).next_back() {
            if scope.rows.contains(&row) {
                return Rc::clone(scope);
            }
        }
        let grouped = self.grouping().scope(row, entries);
        let blocks = grouped
            .blocks
            .into_iter()
            .map(|(row, block)| {
                let drawn = Block {
                    stays: block.stays(),
                    to: block.to,
                    from: block.from,
                    heard: block.heard,
                    posts: block.posts,
                    news: block
                        .news
                        .iter()
                        .map(|n| self.news_item(n, entries))
                        .collect(),
                };
                (row, drawn)
            })
            .collect();
        let scope = Rc::new(Scope {
            rows: grouped.rows,
            blocks,
        });
        let mut scopes = self.scopes.borrow_mut();
        scopes.by_row.insert(scope.rows.start, Rc::clone(&scope));
        scope
    }

    /// The block at `row`, if one is there.
    pub(super) fn block(&self, row: usize, entries: &[Entry]) -> Option<Block> {
        let scope = self.scope(row, entries);
        scope.blocks.get(&row).cloned()
    }

    /// Hidden chat rows take no items. Look at the preceding item, not the
    /// preceding entry, to keep just the usual row gap after a quiet line.
    pub(super) fn after_told(&self, item: usize, entries: &[Entry]) -> bool {
        let above = item
            .checked_sub(1)
            .and_then(|item| self.items.borrow().locate(item));
        above.is_some_and(|place| {
            self.is_told(place.row, entries) && !self.is_in_block(place.row, entries)
        })
    }

    /// Whether `row` shows nothing, as a block above it has what it tells, or
    /// only Rho needs it.
    pub(super) fn is_in_block(&self, row: usize, entries: &[Entry]) -> bool {
        self.is_told(row, entries) && !self.scope(row, entries).blocks.contains_key(&row)
    }

    /// Whether `row` has a block that stays as its turn's work folds.
    pub(super) fn stays_told(&self, row: usize, entries: &[Entry]) -> bool {
        self.is_told(row, entries)
            && (self.scope(row, entries).blocks.get(&row)).is_some_and(|block| block.stays)
    }

    /// The names of sessions may have changed: finds them again in the lines.
    pub(crate) fn renamed(&mut self, entries: &[Entry], cx: &mut App) {
        if self.find.is_idle() {
            return;
        }
        for ix in 0..entries.len() {
            if self.grouping().tells(&entries[ix]) {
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
        let Some(told) = self.grouping().told(row, entries) else {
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
            self.news_item(told.news.first()?, entries).link?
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
        let mut names = Vec::new();
        for (n, whom) in [&block.to, &block.from].into_iter().enumerate() {
            if whom.is_empty() {
                continue;
            }
            let parties = self.parties(whom, entries, cx);
            if self.names_each(n, whom) {
                names.extend(parties.into_iter().enumerate().map(|(index, party)| {
                    (Field::Card(n, CardPart::Recipient(index)), party.name)
                }));
            } else {
                names.push((Field::Card(n, CardPart::Text), named(&parties)));
            }
        }
        let news = block
            .listed()
            .enumerate()
            .map(|(n, (_, name))| (n + 2, name));
        let posts = block
            .posts
            .iter()
            .map(|posts| (0, self.channel(&posts.channel)));
        names.extend(
            news.chain(posts)
                .map(|(n, name)| (Field::Card(n, CardPart::Text), name)),
        );
        names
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
        let told = self.grouping().told(self.timeline.row_of(ix)?, entries);
        let is_it = |news: &News| news.link == Some(Link::News(ix, item));
        match told.and_then(|told| {
            told.news
                .iter()
                .map(|n| self.news_item(n, entries))
                .find(is_it)
        }) {
            Some(news) => Some((news.icon, news.name)),
            None => Some((Lucide::Bell, plain_title(entries.get(ix)?))),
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
