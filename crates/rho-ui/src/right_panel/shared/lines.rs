//! The lines of the Shared tab: what was shared, by day, newest first.

use std::{collections::HashSet, rc::Rc};

use chrono::{Local, NaiveDate};
use gpui_kit::SharedString;
use rho_ui_core::{
    shared::{Shared, SharedItem, SharedKey},
    PullRequestSummary,
};

use crate::work::Disclosure;

/// How many of a day's pull requests show before the rest folds, where they
/// stand among other things: a day of many would push the days before it
/// out of sight.
const PULL_REQUESTS_SHOWN: usize = 2;

/// Which of the things shared show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    All,
    Links,
    PullRequests,
    Media,
    Files,
}

impl Kind {
    pub(super) const ALL: [Self; 5] = [
        Self::All,
        Self::Links,
        Self::PullRequests,
        Self::Media,
        Self::Files,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Links => "Links",
            Self::PullRequests => "Pull requests",
            Self::Media => "Media",
            Self::Files => "Files",
        }
    }

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Links => "links",
            Self::PullRequests => "pull-requests",
            Self::Media => "media",
            Self::Files => "files",
        }
    }

    /// What shows where the chat has none.
    pub(super) fn none(self) -> &'static str {
        match self {
            Self::All => "Nothing shared yet",
            Self::Links => "No links yet",
            Self::PullRequests => "No pull requests yet",
            Self::Media => "No media yet",
            Self::Files => "No files yet",
        }
    }

    pub(super) fn of(what: &Shared) -> Self {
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
pub(super) struct Item {
    pub(super) key: SharedKey,
    pub(super) shared: Rc<SharedItem>,
    pub(super) pull_request: Option<Rc<PullRequestSummary>>,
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
    /// What its element is known by.
    pub(super) fn id(&self) -> SharedString {
        let (kind, key) = match &self.key {
            SharedKey::Page(url) => ("page", url),
            SharedKey::PullRequest(id) => ("pull-request", id),
            SharedKey::Picture(src) => ("picture", src),
            SharedKey::Pasted(message, nth) => {
                return format!("shared-pasted-{message}-{nth}").into();
            }
            SharedKey::Video(path) => ("video", path),
            SharedKey::File(url) => ("file", url),
        };
        format!("shared-{kind}-{key}").into()
    }

    /// The name it shows by: its message's, or else its own.
    pub(super) fn name(&self) -> String {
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

    /// Where it is, as it is written.
    fn address(&self) -> &str {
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

/// The last name of `path`, with its `%` escapes decoded.
fn file_name(path: &str) -> String {
    let path = rho_ui_core::text_links::file_path(path).unwrap_or_else(|_| path.to_owned());
    let name = path.rsplit(['/', '\\']).next();
    name.unwrap_or(&path).to_owned()
}

/// The room over a line, by what comes before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Above {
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

/// One line of the list, which its scroll measures as a whole.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Line {
    Day(Above, NaiveDate),
    /// Pictures and videos side by side.
    Tiles(Above, Vec<Item>),
    Row(Above, Item),
    /// Folds the rest of a day's pull requests, which are under it.
    More(NaiveDate, Disclosure),
    /// What is read of the messages before.
    Older,
}

/// What of a line the keyboard goes to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RowId {
    Item(SharedKey),
    More(NaiveDate),
}

impl Line {
    pub(super) fn rows(&self) -> Vec<RowId> {
        match self {
            Self::Day(..) | Self::Older => Vec::new(),
            Self::Tiles(_, items) => {
                let keys = items.iter().map(|item| item.key.clone());
                keys.map(RowId::Item).collect()
            }
            Self::Row(_, item) => vec![RowId::Item(item.key.clone())],
            Self::More(day, _) => vec![RowId::More(*day)],
        }
    }
}

/// What the person chose to see of the items.
pub(super) struct Shown<'a> {
    pub(super) kind: Kind,
    /// In lowercase.
    pub(super) query: &'a str,
    /// How many pictures stand side by side.
    pub(super) columns: usize,
    /// The days whose pull requests are all shown.
    pub(super) open: &'a HashSet<NaiveDate>,
}

/// The lines of `items`, newest first.
pub(super) fn lines(items: &[Item], shown: &Shown<'_>) -> Vec<Line> {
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
                    lines.push(Line::More(day, Disclosure::Folded));
                    break;
                }
                lines.push(Line::More(day, Disclosure::Open));
            }
            lines.push(Line::Row(over, item.clone()));
            over = Above::Same;
        }
    }
    lines
}

/// A way the arrows go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Way {
    Up,
    Down,
    Left,
    Right,
}

/// Where the arrow `way` goes from `at`: up and down by lines, keeping its
/// place among pictures side by side, left and right between those.
pub(super) fn step(lines: &[Line], at: &RowId, way: Way) -> Option<RowId> {
    let rows: Vec<Vec<RowId>> = lines.iter().map(Line::rows).collect();
    let (line, column) = rows.iter().enumerate().find_map(|(line, rows)| {
        let column = rows.iter().position(|row| row == at)?;
        Some((line, column))
    })?;
    let in_line = |rows: &Vec<RowId>| rows.get(column).or(rows.last()).cloned();
    match way {
        Way::Up => rows[..line].iter().rev().find_map(in_line),
        Way::Down => rows[line + 1..].iter().find_map(in_line),
        Way::Left => column.checked_sub(1).map(|at| rows[line][at].clone()),
        Way::Right => rows[line].get(column + 1).cloned(),
    }
}

#[cfg(test)]
#[path = "lines_tests.rs"]
mod tests;
