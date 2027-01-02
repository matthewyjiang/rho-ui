//! What a list of things shared shows: by day, newest first, narrowed to a
//! kind and to words.

use std::{collections::HashSet, sync::Arc};

use chrono::{Datelike as _, Local, NaiveDate};

use super::{Shared, SharedItem, SharedKey};
use crate::{
    text_links::{file_path, host_of, FileUrl},
    PullRequestSummary,
};

/// How many of a day's pull requests show before the rest folds, where they
/// stand among other things: a day of many would push the days before it
/// out of sight.
const PULL_REQUESTS_SHOWN: usize = 2;

/// Which of the things shared show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// All of them.
    All,
    /// Web pages.
    Links,
    /// Pull requests.
    PullRequests,
    /// Pictures and videos.
    Media,
    /// Other files.
    Files,
}

impl Kind {
    /// Each, as they are offered.
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Links,
        Self::PullRequests,
        Self::Media,
        Self::Files,
    ];

    /// What it is called.
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Links => "Links",
            Self::PullRequests => "Pull requests",
            Self::Media => "Media",
            Self::Files => "Files",
        }
    }

    /// What its control is known by.
    pub fn id(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Links => "links",
            Self::PullRequests => "pull-requests",
            Self::Media => "media",
            Self::Files => "files",
        }
    }

    /// What shows where the chat has none.
    pub fn none(self) -> &'static str {
        match self {
            Self::All => "Nothing shared yet",
            Self::Links => "No links yet",
            Self::PullRequests => "No pull requests yet",
            Self::Media => "No media yet",
            Self::Files => "No files yet",
        }
    }

    /// The one `what` is of.
    pub fn of(what: &Shared) -> Self {
        match what {
            Shared::Page { .. } => Self::Links,
            Shared::PullRequest { .. } => Self::PullRequests,
            Shared::Picture { .. } | Shared::Pasted(_) | Shared::Video { .. } => Self::Media,
            Shared::File { .. } => Self::Files,
        }
    }

    fn has(self, what: &Shared) -> bool {
        self == Self::All || self == Self::of(what)
    }
}

/// One thing shared, with what Rho UI knows of its pull request.
#[derive(Clone, Debug)]
pub struct Item {
    /// What it is known by.
    pub key: SharedKey,
    /// What was shared, and where.
    pub shared: Arc<SharedItem>,
    /// Its pull request, if that is known.
    pub pull_request: Option<Arc<PullRequestSummary>>,
}

/// Whether they draw alike. A pasted picture's bytes are its key's.
impl PartialEq for Item {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
            && self.shared.at == other.shared.at
            && self.shared.title == other.shared.title
            && self.shared.around == other.shared.around
            && self.pull_request == other.pull_request
    }
}

impl Item {
    /// `shared`, of whose pull request nothing is known.
    pub fn new(shared: SharedItem) -> Self {
        Self {
            key: shared.what.key(),
            shared: Arc::new(shared),
            pull_request: None,
        }
    }

    /// What its element is known by.
    pub fn id(&self) -> String {
        let (kind, key) = match &self.key {
            SharedKey::Page(url) => ("page", url),
            SharedKey::PullRequest(id) => ("pull-request", id),
            SharedKey::Picture(src) => ("picture", src),
            SharedKey::Pasted(message, nth) => {
                return format!("shared-pasted-{message}-{nth}");
            }
            SharedKey::Video(path) => ("video", path),
            SharedKey::File(url) => ("file", url),
        };
        format!("shared-{kind}-{key}")
    }

    /// The name it shows by: its message's, or else its own.
    pub fn name(&self) -> String {
        if let Some(pr) = &self.pull_request {
            return pr.title.clone();
        }
        let title = self.shared.title.as_ref();
        if let Some(title) = title.filter(|title| !self.is_number(title)) {
            return title.clone();
        }
        match &self.shared.what {
            Shared::Page { url } => {
                let place = url
                    .split_once("://")
                    .map_or(url.as_str(), |(_, place)| place);
                place.to_owned()
            }
            Shared::PullRequest { id, .. } => id.to_string(),
            Shared::Picture { src: path } | Shared::Video { path } => file_name(path),
            Shared::Pasted(_) => "Pasted image".to_owned(),
            Shared::File { name, .. } => name.clone(),
        }
    }

    /// Whether `title` is its pull request's number alone, which names it
    /// only where its repository is known.
    fn is_number(&self, title: &str) -> bool {
        match &self.shared.what {
            Shared::PullRequest { id, .. } => {
                title.strip_prefix('#') == Some(id.number.to_string().as_str())
            }
            _ => false,
        }
    }

    /// Where it is, where its name doesn't say: a page's host, a pull request's
    /// repository and number, a file's folder.
    pub fn place(&self) -> Option<String> {
        match &self.shared.what {
            // An address as the name begins with its host.
            Shared::Page { url } => self.shared.title.as_ref().map(|_| host_of(url)),
            Shared::PullRequest { id, .. } => {
                (self.name() != id.to_string()).then(|| format!("{} #{}", id.name, id.number))
            }
            Shared::File { url, .. } => {
                let path = FileUrl::parse(url)?.path;
                let (folder, _) = path.rsplit_once(['/', '\\'])?;
                (!folder.is_empty()).then(|| folder.to_owned())
            }
            Shared::Picture { .. } | Shared::Pasted(_) | Shared::Video { .. } => None,
        }
    }

    /// Where it is, as it is written.
    pub fn address(&self) -> &str {
        match &self.shared.what {
            Shared::Page { url } | Shared::PullRequest { url, .. } | Shared::File { url, .. } => {
                url
            }
            Shared::Picture { src: path } | Shared::Video { path } => path,
            Shared::Pasted(_) => "",
        }
    }

    /// Whether each word of `query`, in lowercase, is in its name, its
    /// address or its paragraph: who searches remembers what was said, also
    /// where the row doesn't show it.
    fn matches(&self, query: &str) -> bool {
        let text = [&self.name(), self.address(), &self.shared.paragraph].join("\n");
        let text = text.to_lowercase();
        query.split_whitespace().all(|word| text.contains(word))
    }
}

/// `day` as a heading over what it has, as of `today`: "Today",
/// "Yesterday", "Saturday, Nov 28", with its year where that is another.
pub fn day_name(day: NaiveDate, today: NaiveDate) -> String {
    if day == today {
        "Today".to_owned()
    } else if Some(day) == today.pred_opt() {
        "Yesterday".to_owned()
    } else if day.year() == today.year() {
        day.format("%A, %b %-d").to_string()
    } else {
        day.format("%A, %b %-d, %Y").to_string()
    }
}

/// The last name of `path`, with its `%` escapes decoded.
fn file_name(path: &str) -> String {
    let path = file_path(path).unwrap_or_else(|_| path.to_owned());
    let name = path.rsplit(['/', '\\']).next();
    name.unwrap_or(&path).to_owned()
}

/// The room over a line, by what comes before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Above {
    /// Nothing: it is the first.
    Nothing,
    /// The day before.
    Day,
    /// Its day's heading, which has its own room under it.
    Heading,
    /// More of its kind.
    Same,
    /// Another kind of the same day.
    Kind,
}

/// Whether the rest of a day's pull requests shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    /// It doesn't.
    Folded,
    /// It does.
    Open,
}

/// One line of the list, which its scroll measures as a whole.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// A day's heading.
    Day(Above, NaiveDate),
    /// Pictures and videos side by side.
    Tiles(Above, Vec<Item>),
    /// Anything else.
    Row(Above, Item),
    /// Folds the rest of a day's pull requests, which are under it.
    More(NaiveDate, Fold),
    /// What is read of the messages before.
    Older,
}

/// What the person chose to see of the items.
#[derive(Debug)]
pub struct Shown<'a> {
    /// Of which kind.
    pub kind: Kind,
    /// In lowercase.
    pub query: &'a str,
    /// How many pictures stand side by side.
    pub columns: usize,
    /// The days whose pull requests are all shown.
    pub open: &'a HashSet<NaiveDate>,
}

/// The lines of `items`, newest first.
pub fn lines(items: &[Item], shown: &Shown<'_>) -> Vec<Line> {
    let mut days: Vec<(NaiveDate, Vec<&Item>)> = Vec::new();
    for item in items {
        // One that doesn't say when it came stands with the one after it.
        let day = item.shared.at.map_or_else(
            || {
                let last = days.last().map(|(day, _)| *day);
                last.unwrap_or_else(|| Local::now().date_naive())
            },
            |at| at.with_timezone(&Local).date_naive(),
        );
        if !shown.kind.has(&item.shared.what) || !item.matches(shown.query) {
            continue;
        }
        match days.iter_mut().find(|(other, _)| *other == day) {
            Some((_, items)) => items.push(item),
            None => days.push((day, vec![item])),
        }
    }
    let mut lines = Vec::new();
    for (day, items) in days {
        let over = if lines.is_empty() {
            Above::Nothing
        } else {
            Above::Day
        };
        lines.push(Line::Day(over, day));
        let of = |kinds: &'static [Kind]| {
            let items = items.iter().copied();
            items.filter(|item| kinds.contains(&Kind::of(&item.shared.what)))
        };
        let mut over = Above::Heading;
        let media: Vec<Item> = of(&[Kind::Media]).cloned().collect();
        for tiles in media.chunks(shown.columns.max(1)) {
            lines.push(Line::Tiles(over, tiles.to_vec()));
            over = Above::Same;
        }
        if !media.is_empty() {
            over = Above::Kind;
        }
        let pages: Vec<&Item> = of(&[Kind::Links, Kind::Files]).collect();
        for item in &pages {
            lines.push(Line::Row(over, (*item).clone()));
            over = Above::Same;
        }
        if !pages.is_empty() {
            over = Above::Kind;
        }
        let pull_requests: Vec<&Item> = of(&[Kind::PullRequests]).collect();
        // A fold over one row would save no room.
        let folds = shown.kind == Kind::All
            && shown.query.is_empty()
            && pull_requests.len() > PULL_REQUESTS_SHOWN + 1;
        for (ix, item) in pull_requests.into_iter().enumerate() {
            if folds && ix == PULL_REQUESTS_SHOWN {
                if !shown.open.contains(&day) {
                    lines.push(Line::More(day, Fold::Folded));
                    break;
                }
                lines.push(Line::More(day, Fold::Open));
            }
            lines.push(Line::Row(over, item.clone()));
            over = Above::Same;
        }
    }
    lines
}

#[cfg(test)]
#[path = "lines_tests.rs"]
mod tests;
