//! Find in the transcript: the matches of the find bar's query in the
//! session's entries, the one the user is on, and how the transcript marks
//! and reveals them.
//!
//! It searches what the user can read, in the session's data rather than in
//! laid-out rows, so it finds what lies off screen or folded away: prompts,
//! replies and notices as their Markdown renders (the text Kit's view of
//! each holds, parsed whether or not it is drawn), thoughts and tools'
//! Markdown as it would render, and each step's line, command, notes,
//! output and code as [`work::searched`] lists them. Output a step doesn't
//! show isn't searched, and the bar says so ([`Found::skipped`]). A match the user moves
//! to opens the folds around it, which stay open, as a browser's
//! hidden-until-found text does. Diffs, compactions, surfaces and images
//! aren't searched.
//!
//! A match is known by its entry, the [`Field`] of the entry it lies in,
//! and its byte range there. Markdown is marked with Kit's range
//! highlights; text rho-ui draws itself, through [`Marks`].
//!
//! A step's Markdown details have no text view until they open, so until
//! then a thought or a tool's Markdown body is searched in the text its
//! view would show ([`shown::shown_text`]), worked out as the bar opens
//! and kept until the step changes. Once they open, it is searched in its
//! view's text, as a reply is.

mod shown;

use std::{cell::Cell, collections::BTreeSet, ops::Range, rc::Rc, time::Duration};

use gpui_kit::base::{text::RangeHighlight, SelectableText};
use gpui_kit::component::{text::TextViewState, ActiveTheme as _};
use gpui_kit::{
    combine_highlights, AnyElement, App, Bounds, Div, ElementId, Entity, HighlightStyle, Hsla,
    IntoElement, Rems, SharedString,
};
use regex::{Regex, RegexBuilder};
use rho_ui_core::{Entry, Row};
use web_time::Instant;

use super::{answered, chat, Ix, Transcript};
use crate::{
    link::Link,
    themes::MatchColors,
    work::{self, Disclosure},
};

/// Which part of a card's line a match lies in, in the order a line
/// draws them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum CardPart {
    /// Who it is from, whom it @s, or the question it answers.
    Chip,
    /// One name in a chat’s outgoing messages.
    Recipient(usize),
    /// What it says.
    Text,
}

/// Where in an entry a match lies, in the order the transcript draws them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Field {
    /// Name `n` in the lines of what the session was told, message `n`
    /// from Discord, its writer or its text, or answer `n`, its question or
    /// what was answered.
    Card(usize, CardPart),
    /// What a line of what the session was told opens: its source.
    Story,
    /// Part `n` of the entry's Markdown: a reply's part, or a prompt's text. Its ranges index the text Kit renders.
    Part(usize),
    /// A tool call's line.
    Line,
    /// A tool call's command as written.
    Command,
    /// A tool card's note or error `n`.
    Note(usize),
    /// Text `n` of a tool call's output: its text body, a line of its
    /// search results, or a text it read without a card.
    Output(usize),
    /// A thought, or a tool card's Markdown body. Its ranges index the
    /// text its view renders, or would ([`shown::shown_text`]) before its
    /// details open.
    Body,
    /// A tool card's code body. Its ranges index the code
    /// [`work::searched`] gives, which its view draws as it is.
    Code,
}

impl Field {
    /// The scroller's item, of those its entry's row takes, the field is in.
    fn item(self) -> usize {
        match self {
            Self::Part(part) => part,
            _ => 0,
        }
    }

    /// Whether it lies in a step's details, which fold.
    fn in_details(self) -> bool {
        matches!(
            self,
            Self::Command | Self::Note(_) | Self::Output(_) | Self::Body | Self::Code
        )
    }
}

/// A match: where it lies in its entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hit {
    pub(crate) field: Field,
    pub(crate) range: Range<usize>,
}

impl Hit {
    /// What the match is known by while its entry changes around it.
    fn key(&self) -> (Field, usize) {
        (self.field, self.range.start)
    }
}

/// A match, by its entry and its index among the entry's matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct At {
    pub(crate) entry: usize,
    pub(crate) ix: usize,
}

/// Which way to move from the current match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Next,
    Previous,
}

/// What a query finds: its text anywhere, ignoring case.
pub(crate) struct Matcher(Regex);

impl Matcher {
    /// The matcher for `query`; `None` for an empty one, which finds
    /// nothing.
    pub(crate) fn new(query: &str) -> Option<Self> {
        if query.is_empty() {
            return None;
        }
        // An escaped literal compiles unless it outgrows the regex size
        // limit (10 MiB), far beyond anything typed in the bar.
        let regex = RegexBuilder::new(&regex::escape(query))
            .case_insensitive(true)
            .build()
            .ok()?;
        Some(Self(regex))
    }

    /// The byte ranges of the matches in `text`, in order.
    pub(crate) fn find<'a>(&'a self, text: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
        self.0.find_iter(text).map(|found| found.range())
    }
}

/// Every match, per entry, and the one the user is on.
#[derive(Debug, Default)]
pub(crate) struct Hits {
    /// Per entry: its matches, in drawing order.
    entries: Vec<Vec<Hit>>,
    total: usize,
    /// `Some` whenever there is a match.
    current: Option<At>,
}

impl Hits {
    /// Sets entry `entry`'s matches. The current match stays the one it
    /// was, known by its field and start; if it went, the next one after
    /// it is current. With no current match, the first becomes current.
    pub(crate) fn set(&mut self, entry: usize, hits: Vec<Hit>) {
        if self.entries.len() <= entry {
            self.entries.resize_with(entry + 1, Vec::new);
        }
        let key = self
            .current
            .filter(|at| at.entry == entry)
            .and_then(|at| self.hit(at))
            .map(Hit::key);
        self.total = self.total - self.entries[entry].len() + hits.len();
        self.entries[entry] = hits;
        if let Some(key) = key {
            let hits = &self.entries[entry];
            self.current = match hits.iter().position(|hit| hit.key() >= key) {
                Some(ix) => Some(At { entry, ix }),
                None => self.after(entry).or_else(|| self.last()),
            };
        }
        // With none current, no entry had a match: this one's first is it.
        if self.current.is_none() && !self.entries[entry].is_empty() {
            self.current = Some(At { entry, ix: 0 });
        }
    }

    /// Makes room for `added` entries put before the first, with no
    /// matches until searched.
    fn prepend(&mut self, added: usize) {
        self.entries
            .splice(0..0, std::iter::repeat_with(Vec::new).take(added));
        if let Some(at) = &mut self.current {
            at.entry += added;
        }
    }

    /// Forgets the matches in entries from `from` on.
    pub(crate) fn truncate(&mut self, from: usize) {
        if from >= self.entries.len() {
            return;
        }
        let gone: usize = self.entries[from..].iter().map(Vec::len).sum();
        self.entries.truncate(from);
        self.total -= gone;
        if self.current.is_some_and(|at| at.entry >= from) {
            self.current = self.last();
        }
    }

    pub(crate) fn of(&self, entry: usize) -> &[Hit] {
        self.entries.get(entry).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn hit(&self, at: At) -> Option<&Hit> {
        self.entries.get(at.entry)?.get(at.ix)
    }

    pub(crate) fn current(&self) -> Option<At> {
        self.current
    }

    /// Makes current the first match `wanted` takes, or the last match if
    /// it takes none.
    pub(crate) fn pick(&mut self, wanted: impl Fn(usize, &Hit) -> bool) {
        let first = self.entries.iter().enumerate().find_map(|(entry, hits)| {
            let ix = hits.iter().position(|hit| wanted(entry, hit))?;
            Some(At { entry, ix })
        });
        self.current = first.or_else(|| self.last());
    }

    /// Moves the current match one way, wrapping around at either end.
    pub(crate) fn step(&mut self, direction: Direction) {
        let Some(At { entry, ix }) = self.current else {
            return;
        };
        self.current = match direction {
            Direction::Next if ix + 1 < self.of(entry).len() => Some(At { entry, ix: ix + 1 }),
            Direction::Next => self.after(entry).or_else(|| self.first()),
            Direction::Previous if ix > 0 => Some(At { entry, ix: ix - 1 }),
            Direction::Previous => self.before(entry).or_else(|| self.last()),
        };
    }

    /// Which match is current, counting from 1, and how many there are;
    /// `None` with none.
    pub(crate) fn count(&self) -> Option<(usize, usize)> {
        self.current.map(|At { entry, ix }| {
            let before: usize = self.entries[..entry].iter().map(Vec::len).sum();
            (before + ix + 1, self.total)
        })
    }

    fn first(&self) -> Option<At> {
        self.after_or_at(0)
    }

    fn last(&self) -> Option<At> {
        self.before(self.entries.len())
    }

    /// The first match of the first entry after `entry` that has any.
    fn after(&self, entry: usize) -> Option<At> {
        self.after_or_at(entry + 1)
    }

    fn after_or_at(&self, entry: usize) -> Option<At> {
        let mut found = self.entries.iter().enumerate().skip(entry);
        let (entry, _) = found.find(|(_, hits)| !hits.is_empty())?;
        Some(At { entry, ix: 0 })
    }

    /// The last match of the last entry before `entry` that has any.
    fn before(&self, entry: usize) -> Option<At> {
        let end = entry.min(self.entries.len());
        let mut found = self.entries[..end].iter().enumerate().rev();
        let (entry, hits) = found.find(|(_, hits)| !hits.is_empty())?;
        Some(At {
            entry,
            ix: hits.len() - 1,
        })
    }
}

/// How long after moving to a match the transcript still scrolls it into
/// view once its text is drawn: as long as Kit's text view tries for its
/// own reveals. Past it, a text scrolled back into view stays where the
/// user scrolled.
const REVEAL_FOR: Duration = Duration::from_secs(1);

/// The find bar's state in the transcript.
#[derive(Default)]
pub(crate) struct Find {
    pub(super) open: bool,
    matcher: Option<Matcher>,
    hits: Hits,
    /// Entries whose Kit text views it set highlights on.
    painted: BTreeSet<usize>,
    /// Entries whose Markdown hadn't parsed its latest text when searched:
    /// they are searched again once it has ([`Transcript::find_reparsed`]).
    pending: BTreeSet<usize>,
    /// Entries with output it didn't search ([`work::Searched::skipped`]).
    skipped: BTreeSet<usize>,
    /// Per entry: the text a thought or Markdown body shows, which it is
    /// searched in while it has no view. Kept while the bar is closed,
    /// until the entry changes.
    shown: Vec<Option<String>>,
    /// The entry [`Transcript::find_from`] keeps the current match at or
    /// after, while entries from it on are still parsing: their matches
    /// may come before the one it picked, so it picks again as they parse.
    from: Option<usize>,
    /// Since when the current match is to be scrolled into view, until a
    /// Kit text view holding it has done so ([`Transcript::reveal_text`]).
    /// Text rho-ui draws asks Kit to while it is due ([`Find::marks`]).
    reveal: Cell<Option<Instant>>,
    /// Flips each time it scrolls to a match. Kit's `SelectableText` scrolls
    /// to the line a range starts on, but not again for the same range the
    /// next frame: so it asks for the match, then for its start alone.
    start_only: bool,
}

impl Find {
    /// Works out the text entry `entry` shows, if it is a thought or a
    /// Markdown body and that isn't known.
    fn index_shown(&mut self, entry: usize, entries: &[Entry], release: Option<&super::Release>) {
        if self.shown.len() < entries.len() {
            self.shown.resize(entries.len(), None);
        }
        let Some(slot @ None) = self.shown.get_mut(entry) else {
            return;
        };
        let step = entries
            .get(entry)
            .and_then(|item| work::Step::shown(item, entry, release));
        *slot = step.and_then(work::rendered_body).map(shown::shown_text);
    }

    /// Whether it looks for nothing.
    pub(super) fn is_idle(&self) -> bool {
        self.matcher.is_none()
    }

    /// Forgets every match, to search with `matcher`, or for nothing.
    fn reset(&mut self, matcher: Option<Matcher>) {
        self.matcher = matcher;
        self.hits = Hits::default();
        self.pending.clear();
        self.skipped.clear();
        self.from = None;
    }

    /// The current match's field in entry `entry`, if it lies there.
    pub(crate) fn current_in(&self, entry: usize) -> Option<Field> {
        let at = self.hits.current().filter(|at| at.entry == entry)?;
        Some(self.hits.hit(at)?.field)
    }

    /// The color of entry `entry`'s muted Markdown while it holds the
    /// current match, whose own color is only sure to show main text
    /// ([`MatchColors`]).
    pub(super) fn text_color(&self, entry: usize, cx: &App) -> Option<Hsla> {
        matches!(self.current_in(entry), Some(Field::Part(_))).then(|| cx.theme().foreground)
    }

    /// Whether the current match is to be scrolled into view: within
    /// [`REVEAL_FOR`] of moving to it, until it has been.
    fn reveal_due(&self, cx: &App) -> bool {
        self.reveal.get().is_some_and(|since| {
            let now = cx.background_executor().now();
            now.saturating_duration_since(since) <= REVEAL_FOR
        })
    }

    /// What to mark in `field` of entry `entry`.
    pub(crate) fn marks(&self, ix: Ix, field: Field, cx: &App) -> Marks {
        let entry = ix.now;
        let current = self.hits.current().filter(|at| at.entry == entry);
        let mut marks = Marks::unmarked(SharedString::from(format!("find-{ix}-{field:?}")));
        for (ix, hit) in self.hits.of(entry).iter().enumerate() {
            if hit.field != field {
                continue;
            }
            let is_current = current.is_some_and(|at| at.ix == ix);
            if is_current && self.reveal_due(cx) {
                let Range { start, end } = hit.range;
                marks.reveal = Some(start..if self.start_only { start } else { end });
            }
            marks.ranges.push((hit.range.clone(), is_current));
        }
        marks
    }

    pub(crate) fn count(&self) -> Count {
        match (&self.matcher, self.hits.count()) {
            (None, _) => Count::NoQuery,
            (Some(_), None) => Count::NoMatches,
            (Some(_), Some((current, total))) => Count::At { current, total },
        }
    }
}

/// What find found, as its bar says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Count {
    /// Nothing is typed.
    NoQuery,
    NoMatches,
    /// Match `current` of `total` is current, counting from 1.
    At {
        current: usize,
        total: usize,
    },
}

/// What find found, and what it couldn't look in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) count: Count,
    /// Whether the session has output that no step shows, and so find
    /// didn't search: the lines a long output hides, and what a remote
    /// daemon keeps until its step opens.
    pub(crate) skipped: bool,
}

/// How much of the transcript stays between a match and the view's edges
/// when it scrolls to one: the height of the fade Kit draws over the bottom
/// (gpui-component 1.1.0's `message_scroller.rs`), which also clears the
/// jump button.
pub(super) const CLEAR: Rems = Rems(3.);

/// `row`, one of the transcript's, which asks for [`CLEAR`] around a line in
/// it that is to be scrolled into view. Kit's texts ask for the line alone,
/// which the list then puts right at its edge.
pub(super) fn keeps_clear(row: Div) -> Div {
    row.on_children_prepainted(|_, window, _| {
        if let Some(line) = window.take_autoscroll() {
            let clear = CLEAR.to_pixels(window.rem_size());
            window.request_autoscroll(Bounds::from_corners(
                gpui_kit::point(line.left(), line.top() - clear),
                gpui_kit::point(line.right(), line.bottom() + clear),
            ));
        }
    })
}

/// `base` less what `marks` cover, both in order: a mark's background is
/// the one that shows, and `combine_highlights` picks either.
fn uncovered(
    base: Vec<(Range<usize>, HighlightStyle)>,
    marks: &[(Range<usize>, bool)],
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut left = Vec::with_capacity(base.len());
    for (range, style) in base {
        let mut start = range.start;
        for (mark, _) in marks {
            if mark.end <= start || mark.start >= range.end {
                continue;
            }
            if start < mark.start {
                left.push((start..mark.start, style));
            }
            start = mark.end;
        }
        if start < range.end {
            left.push((start..range.end, style));
        }
    }
    left
}

/// What find marks in one text rho-ui draws: its matches, and whether one
/// is current. The text draws as Kit's `SelectableText`, so it can be
/// selected and copied whether or not find runs.
pub(crate) struct Marks {
    /// The text's element id, stable across frames, which its selection
    /// and its reveal are kept under.
    id: ElementId,
    /// Each match's range, and whether it is the current one.
    ranges: Vec<(Range<usize>, bool)>,
    /// The current match's range, or its start alone, if it is here and to
    /// be scrolled into view ([`Find::start_only`]).
    reveal: Option<Range<usize>>,
}

impl Marks {
    /// No matches, for a text find doesn't search, drawn under `id`.
    pub(crate) fn unmarked(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            ranges: Vec::new(),
            reveal: None,
        }
    }

    /// Whether no match is here.
    pub(crate) fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// `text` in a button, with the matches marked: it can be selected only
    /// while it has one, as a drag is the button's.
    pub(crate) fn label(self, text: SharedString, cx: &App) -> AnyElement {
        if self.ranges.is_empty() {
            return text.into_any_element();
        }
        self.text(text, cx)
    }

    /// `text`, with the matches marked.
    pub(crate) fn text(self, text: impl Into<SharedString>, cx: &App) -> AnyElement {
        self.text_over(text.into(), Vec::new(), cx)
    }

    /// `text` with `base` highlights, such as a search result's own, and
    /// the matches marked over them.
    pub(crate) fn text_over(
        self,
        text: SharedString,
        base: Vec<(Range<usize>, HighlightStyle)>,
        cx: &App,
    ) -> AnyElement {
        let highlights = if self.ranges.is_empty() {
            base
        } else {
            let MatchColors { current, other } = MatchColors::of(cx.theme());
            let base = uncovered(base, &self.ranges);
            let marks = self.ranges.into_iter().map(|(range, is_current)| {
                let style = HighlightStyle {
                    // The current match is only sure to show main text.
                    color: is_current.then_some(cx.theme().foreground),
                    background_color: Some(if is_current { current } else { other }),
                    ..HighlightStyle::default()
                };
                (range, style)
            });
            combine_highlights(base, marks).collect()
        };
        let text = SelectableText::new(self.id, text).highlights(highlights);
        // Kit scrolls to the range once, when it first draws it.
        match self.reveal {
            Some(range) => text.reveal_range(range),
            None => text,
        }
        .into_any_element()
    }
}

/// Sets `marks` on `text`'s view, or clears its marks when there are none.
/// The ranges come from its rendered text as it is: a view whose text has
/// changed since is searched again once its parse lands
/// ([`Transcript::find_reparsed`]), so a stale set is only dropped.
fn set_marks(text: &Entity<TextViewState>, marks: Vec<RangeHighlight>, cx: &mut App) {
    text.update(cx, |state, cx| {
        if marks.is_empty() {
            state.clear_range_highlights(cx);
        } else {
            let _stale = state.set_range_highlights(marks, cx);
        }
    });
}

impl Transcript {
    /// Finds `query` in `entries`, and makes current the first match from
    /// the top of the transcript's view on, or the last above it, which it
    /// scrolls to.
    pub(crate) fn find(&mut self, query: &str, entries: &[Entry], cx: &mut App) {
        let was = self.find.hits.current();
        self.search_all(query, entries, cx);
        let top = self.scroll.top(cx).item_ix;
        let items = Rc::clone(&self.items);
        let timeline = &self.timeline;
        self.find.hits.pick(|entry, hit| {
            timeline
                .row_of(entry)
                .is_some_and(|row| items.borrow().of(row..row + 1).start + hit.field.item() >= top)
        });
        self.paint_all(cx);
        self.reveal(entries, None, cx);
        // The last query's current match let its row grow to hold it.
        if let Some(row) = was.and_then(|at| self.timeline.row_of(at.entry)) {
            self.remeasure(row..row + 1, cx);
        }
    }

    /// Finds `query` in `entries`, and makes current the first match in
    /// entry `from` or after it, or the last before it, which it scrolls
    /// to. With no match at all, it scrolls to entry `from`.
    pub(crate) fn find_from(&mut self, query: &str, entries: &[Entry], from: usize, cx: &mut App) {
        let was = self.find.hits.current();
        self.search_all(query, entries, cx);
        self.find.hits.pick(|entry, _| entry >= from);
        self.find.from = self.find.pending.range(from..).next().map(|_| from);
        self.paint_all(cx);
        if self.find.hits.current().is_some() {
            self.reveal(entries, None, cx);
        } else if let Some(row) = self.timeline.row_of(from) {
            self.let_scroll();
            let item = self.items.borrow().of(row..row + 1).start;
            self.scroll.to_item(item, cx);
        }
        // As in `find`: the last query's current match let its row grow.
        if let Some(row) = was.and_then(|at| self.timeline.row_of(at.entry)) {
            self.remeasure(row..row + 1, cx);
        }
    }

    /// Searches every entry for `query`, forgetting the matches before.
    fn search_all(&mut self, query: &str, entries: &[Entry], cx: &mut App) {
        let was = self.find.count();
        self.find.open = true;
        self.find.reset(Matcher::new(query));
        if (was == Count::NoQuery) != (self.find.count() == Count::NoQuery) {
            self.relink(entries, cx);
        }
        for entry in 0..entries.len() {
            self.search(entry, entries, cx);
        }
    }

    /// Moves to the next or previous match, and scrolls to it.
    pub(crate) fn find_step(&mut self, direction: Direction, entries: &[Entry], cx: &mut App) {
        let was = self.find.hits.current();
        self.find.from = None;
        self.find.hits.step(direction);
        self.repaint_current(was, cx);
        self.reveal(entries, was, cx);
    }

    /// Works out the text each thought and Markdown body shows, those it
    /// lacks, as the bar opens, so typing only searches. It parses their
    /// Markdown at once, the first time, which takes as long as they are
    /// long, without a bound: 0.23 s for a real session of 3,851 thoughts
    /// (2.4 MB), 0.56 s for 1,000 thoughts of 3 KiB each (release build).
    /// It keeps only the text.
    pub(crate) fn prepare_find(&mut self, entries: &[Entry]) {
        self.find.open = true;
        for entry in 0..entries.len() {
            self.find.index_shown(entry, entries, self.release.as_ref());
        }
    }

    /// Clears the matches; what they opened stays open.
    pub(crate) fn close_find(&mut self, entries: &[Entry], cx: &mut App) {
        self.find.open = false;
        let was = self.find.hits.current();
        let searched = self.find.count() != Count::NoQuery;
        self.find.reset(None);
        if searched {
            self.relink(entries, cx);
        }
        self.find.reveal.set(None);
        self.paint_all(cx);
        if let Some(row) = was.and_then(|at| self.timeline.row_of(at.entry)) {
            // Its details part lets the current match grow it no more.
            self.remeasure(row..row + 1, cx);
        }
    }

    pub(crate) fn find_count(&self) -> Count {
        self.find.count()
    }

    pub(crate) fn found(&self) -> Found {
        Found {
            count: self.find.count(),
            skipped: !self.find.skipped.is_empty(),
        }
    }

    /// The current match's entry and field, for UI tests.
    #[cfg(test)]
    pub(crate) fn find_current(&self) -> Option<(usize, Field)> {
        let at = self.find.hits.current()?;
        Some((at.entry, self.find.hits.hit(at)?.field))
    }

    /// Entries `changed` are new or changed: the text they show is worked
    /// out again ([`Find::shown`]), and they are searched again.
    pub(super) fn find_changed(&mut self, changed: Range<usize>, all: &[Entry], cx: &mut App) {
        for entry in changed.clone() {
            if let Some(shown) = self.find.shown.get_mut(entry) {
                *shown = None;
            }
        }
        self.find_again(changed, all, cx);
    }

    /// Step `entry`'s details opened and made its view, which it is
    /// searched in from now on. In debug builds, checks that the view,
    /// a whole parse of its text, shows what find searched until now.
    pub(super) fn find_opened(&mut self, entry: usize, entries: &[Entry], cx: &mut App) {
        if cfg!(debug_assertions) {
            let body = self.bodies.iter().find(|body| body.entry == entry);
            let rendered = body.and_then(|body| body.rendered(cx));
            if let (Some(rendered), Some(Some(shown))) = (rendered, self.find.shown.get(entry)) {
                assert_eq!(
                    shown,
                    rendered.as_str(),
                    "shown_text differs from Kit's view"
                );
            }
        }
        self.find_again(entry..entry + 1, entries, cx);
    }

    /// Searches `entries` again, keeping the current match: as text they
    /// hold in a view parses, or a view is made, with the text they show
    /// unchanged.
    pub(super) fn find_again(&mut self, entries: Range<usize>, all: &[Entry], cx: &mut App) {
        if self.find.matcher.is_none() {
            return;
        }
        for entry in entries {
            self.search(entry, all, cx);
            self.paint(entry, cx);
        }
    }

    /// `added` entries were put before the first, as older history loads:
    /// what find knows of the others moves along, and the new ones are
    /// searched.
    pub(super) fn find_prepended(&mut self, added: usize, entries: &[Entry], cx: &mut App) {
        let find = &mut self.find;
        find.hits.prepend(added);
        let moved = |set: &BTreeSet<usize>| set.iter().map(|entry| entry + added).collect();
        find.painted = moved(&find.painted);
        find.pending = moved(&find.pending);
        find.skipped = moved(&find.skipped);
        find.shown.splice(0..0, std::iter::repeat_n(None, added));
        if let Some(from) = &mut find.from {
            *from += added;
        }
        self.find_changed(0..added, entries, cx);
    }

    /// Forgets the matches in entries from `from` on.
    pub(super) fn find_truncate(&mut self, from: usize) {
        self.find.hits.truncate(from);
        self.find.painted.retain(|&entry| entry < from);
        self.find.pending.retain(|&entry| entry < from);
        self.find.skipped.retain(|&entry| entry < from);
        self.find.shown.truncate(from);
    }

    /// Searches again the entries whose Markdown was still parsing, once
    /// it has. Call it whenever the transcript's scroller changes: a text
    /// view whose parse lands remeasures its item. Returns whether it searched
    /// any, which may have opened a step.
    pub(crate) fn find_reparsed(&mut self, entries: &[Entry], cx: &mut App) -> bool {
        let parsed: Vec<usize> = self
            .find
            .pending
            .iter()
            .copied()
            .filter(|&entry| !self.is_stale(entry, cx))
            .collect();
        let any = !parsed.is_empty();
        for entry in parsed {
            self.find.pending.remove(&entry);
            self.find_again(entry..entry + 1, entries, cx);
            let current = self.find.hits.current().is_some_and(|at| at.entry == entry);
            if current && self.find.reveal_due(cx) {
                // From its item again: before its text had a height, the
                // list may have reached its end, which it then follows.
                // Still by when the user moved to it, so a text that streams
                // in doesn't hold the view.
                let since = self.find.reveal.get();
                self.reveal(entries, None, cx);
                if self.find.reveal.get().is_some() {
                    self.find.reveal.set(since);
                }
            }
        }
        if let Some(from) = self.find.from.filter(|_| any) {
            let was = self.find.hits.current();
            self.find.hits.pick(|entry, _| entry >= from);
            if self.find.hits.current() != was {
                self.repaint_current(was, cx);
                self.reveal(entries, was, cx);
            }
            if self.find.pending.range(from..).next().is_none() {
                self.find.from = None;
            }
        }
        any
    }

    /// Whether a text view of entry `entry` hasn't parsed its latest text
    /// yet. Its rendered text, which find searches and marks, trails it
    /// until then.
    fn is_stale(&self, entry: usize, cx: &App) -> bool {
        let parts = self.markdown.get(entry).map_or(&[][..], Vec::as_slice);
        let stale_part = parts
            .iter()
            .any(|markdown| markdown.text.read(cx).rendered_text().source() != markdown.shown);
        let body = self.bodies.iter().find(|body| body.entry == entry);
        stale_part || body.is_some_and(|body| body.rendered(cx).is_none())
    }

    /// Searches entry `entry`. One whose Markdown hasn't parsed its latest
    /// text is pending: its matches are in the text it has, and it is
    /// searched again once it has parsed ([`Self::find_reparsed`]).
    fn search(&mut self, entry: usize, entries: &[Entry], cx: &App) {
        // One with a view is searched in it ([`Self::search_entry`]).
        let viewed = self.bodies.iter().any(|body| body.entry == entry);
        if self.find.matcher.is_some() && !viewed {
            self.find.index_shown(entry, entries, self.release.as_ref());
        }
        let (hits, skipped) = self.search_entry(entry, entries, cx);
        self.find.hits.set(entry, hits);
        if skipped {
            self.find.skipped.insert(entry);
        } else {
            self.find.skipped.remove(&entry);
        }
        if self.is_stale(entry, cx) {
            self.find.pending.insert(entry);
        }
    }

    /// Entry `entry`'s matches, and whether it has output they leave out
    /// ([`work::Searched::skipped`]).
    fn search_entry(&self, entry: usize, entries: &[Entry], cx: &App) -> (Vec<Hit>, bool) {
        let (Some(matcher), Some(shown)) = (&self.find.matcher, entries.get(entry)) else {
            return (Vec::new(), false);
        };
        let Some(row) = self.timeline.row_of(entry) else {
            return (Vec::new(), false);
        };
        let mut hits = Vec::new();
        let mut skipped = false;
        let mut found = |field, text: &str| {
            hits.extend(matcher.find(text).map(|range| Hit { field, range }));
        };
        // Its line may be on a row above, with its own hidden.
        if let Some(said) = shown
            .said()
            .filter(|_| self.story(entry, entries).is_some())
        {
            found(Field::Story, said);
        }
        if self.is_hidden(row, entries) {
            return (hits, false);
        }
        for (field, name) in self.told_names(row, entries, cx) {
            found(field, &name);
        }
        if let Some(ended) = chat::work_ended(shown) {
            found(Field::Card(0, CardPart::Text), ended);
        }
        let answers = match shown {
            Entry::Notice(notice) => answered::texts(notice),
            _ => Vec::new(),
        };
        for (n, (question, reply)) in answers.into_iter().enumerate() {
            if let Some(question) = question {
                found(Field::Card(n, CardPart::Chip), question);
            }
            if let Some(reply) = reply {
                found(Field::Card(n, CardPart::Text), reply);
            }
        }
        for (n, message) in chat::messages(shown).iter().enumerate() {
            // The owner's shows no name.
            if !message.owner {
                found(Field::Card(n, CardPart::Chip), &message.name);
            }
            // A task is searched as Markdown, below.
            if chat::task(shown).is_none() {
                found(Field::Card(n, CardPart::Text), &message.text);
            }
        }
        if let Some(post) = chat::post(shown).filter(|_| chat::posted_to(shown).is_none()) {
            found(Field::Card(0, CardPart::Chip), &self.mentions(post));
        }
        let parts = self.markdown.get(entry).map_or(&[][..], Vec::as_slice);
        for (n, markdown) in parts.iter().enumerate() {
            found(
                Field::Part(n),
                markdown.text.read(cx).rendered_text().as_str(),
            );
        }
        if let Some(step) = work::Step::shown(shown, entry, self.release.as_ref()) {
            let searched = work::searched(step);
            for (field, text) in searched.texts {
                found(field, &text);
            }
            skipped = searched.skipped;
        }
        // A view may show other text than a whole parse would, as while
        // it streams, so the text it holds is searched once it has one.
        match self.bodies.iter().find(|body| body.entry == entry) {
            Some(body) => {
                if let Some(rendered) = body.searched_text(cx) {
                    found(Field::Body, rendered.as_str());
                }
            }
            None => {
                if let Some(Some(shown)) = self.find.shown.get(entry) {
                    found(Field::Body, shown);
                }
            }
        }
        hits.sort_by_key(Hit::key);
        (hits, skipped)
    }

    /// Marks every entry's matches in its text views, and clears those
    /// with none any more.
    fn paint_all(&mut self, cx: &mut App) {
        let mut entries: BTreeSet<usize> = std::mem::take(&mut self.find.painted);
        let with_hits = self.find.hits.entries.iter().enumerate();
        entries.extend(
            with_hits
                .filter(|(_, hits)| !hits.is_empty())
                .map(|(entry, _)| entry),
        );
        for entry in entries {
            self.paint(entry, cx);
        }
    }

    /// The theme changed: Kit's text views keep the colors they were given,
    /// which its text may not be readable on.
    pub(crate) fn find_recolored(&mut self, cx: &mut App) {
        self.paint_all(cx);
    }

    /// Paints the old and the new current match, after a step.
    fn repaint_current(&mut self, was: Option<At>, cx: &mut App) {
        let now = self.find.hits.current();
        for at in [was, now].into_iter().flatten() {
            self.paint(at.entry, cx);
        }
    }

    /// Sets entry `entry`'s matches on its text views: its Markdown parts,
    /// and its step body if its details made one. Text rho-ui draws marks
    /// them as it draws ([`Find::marks`]).
    fn paint(&mut self, entry: usize, cx: &mut App) {
        let MatchColors { current, other } = MatchColors::of(cx.theme());
        let at = self.find.hits.current().filter(|at| at.entry == entry);
        let hits = self.find.hits.of(entry);
        let background = |ix: usize| {
            if at.is_some_and(|at| at.ix == ix) {
                current
            } else {
                other
            }
        };
        let mut painted = false;
        let parts = self.markdown.get(entry).map_or(&[][..], Vec::as_slice);
        for (n, markdown) in parts.iter().enumerate() {
            let marks: Vec<RangeHighlight> = hits
                .iter()
                .enumerate()
                .filter(|(_, hit)| hit.field == Field::Part(n))
                .map(|(ix, hit)| RangeHighlight::new(hit.range.clone(), background(ix)))
                .collect();
            painted |= !marks.is_empty();
            set_marks(&markdown.text, marks, cx);
        }
        // A body's matches go on once its view has parsed what it was last
        // given, a code body's mapped from its code ([`BodyView::marked_range`]).
        // Until then it keeps its marks: Kit moves them with its text. They
        // may still need clearing.
        let body = self.bodies.iter().find(|body| body.entry == entry);
        let rendered = body.map(|body| (body, body.rendered(cx)));
        painted |= matches!(rendered, Some((_, None)));
        if let Some((body, Some(rendered))) = rendered {
            let marks: Vec<RangeHighlight> = hits
                .iter()
                .enumerate()
                .filter_map(|(ix, hit)| {
                    let range = body.marked_range(&rendered, hit.field, &hit.range)?;
                    Some(RangeHighlight::new(range, background(ix)))
                })
                .collect();
            painted |= !marks.is_empty();
            set_marks(body.state(), marks, cx);
        }
        if painted {
            self.find.painted.insert(entry);
        } else {
            self.find.painted.remove(&entry);
        }
    }

    /// The row that shows the match `at`, or the line that opens it.
    fn row_of(&self, at: At, entries: &[Entry]) -> Option<usize> {
        match self.find.hits.hit(at)?.field {
            Field::Story => Some(self.story(at.entry, entries)?.0),
            _ => self.timeline.row_of(at.entry),
        }
    }

    /// What opens the story the current match is in, if it is in one and no
    /// text before it that is still parsing may have the match instead.
    pub(crate) fn found_story(&self, entries: &[Entry]) -> Option<Link> {
        let at = self.find.hits.current()?;
        let from = self.find.from.unwrap_or(at.entry);
        let settled = self
            .find
            .pending
            .range(from..at.entry.max(from))
            .next()
            .is_none();
        let is_story = self.find.hits.hit(at)?.field == Field::Story;
        (settled && is_story)
            .then(|| self.story(at.entry, entries))?
            .map(|(_, link)| link)
    }

    /// Opens what folds the current match away, and scrolls to it. The
    /// list scrolls to its item only when `was`, the match before, was in
    /// another: a match further down a tall item it is on shows by
    /// scrolling no more than it takes. A list that follows its end takes
    /// no other scroll, so there it scrolls to the item too.
    fn reveal(&mut self, entries: &[Entry], was: Option<At>, cx: &mut App) {
        let Some(at) = self.find.hits.current() else {
            return;
        };
        let Some(field) = self.find.hits.hit(at).map(|hit| hit.field) else {
            return;
        };
        let Some(row) = self.row_of(at, entries) else {
            return;
        };
        self.let_scroll();
        let mut opened = row..row + 1;
        let folds = self.folds(row, entries);
        let folded = |turn: &usize| self.clock.is_finished(*turn) && !self.worked[*turn].is_open();
        if let Some(turn) = folds.filter(folded) {
            self.open_working(turn);
            opened = self.timeline.turn_rows(turn);
        }
        let open = |shows: Option<&mut Disclosure>| {
            if let Some(shows) = shows {
                *shows = Disclosure::Open;
            }
        };
        match self.timeline.rows().get(row) {
            Some(Row::Work(_)) => {
                open(self.steps.get_mut(row));
                if field.in_details() {
                    open(self.details.get_mut(at.entry));
                    self.open_views(at.entry, entries, cx);
                }
            }
            // A handoff: its summary opens for a match there.
            Some(Row::Message(_))
                if matches!(field, Field::Part(_))
                    && matches!(entries.get(at.entry), Some(Entry::Handoff(_))) =>
            {
                open(self.details.get_mut(at.entry));
            }
            // Messages from Discord: the folded ones open for a match there.
            Some(Row::Message(_))
                if matches!(field, Field::Card(line, _)
                    if line < chat::folded(chat::messages(&entries[at.entry]))) =>
            {
                open(self.details.get_mut(at.entry));
            }
            Some(Row::Message(_)) | None => {}
        }
        // Its row grows to hold the current match, and the last one's
        // shrinks back.
        self.remeasure(opened, cx);
        if let Some(last) = was.and_then(|was| self.timeline.row_of(was.entry)) {
            self.remeasure(last..last + 1, cx);
        }
        let item = self.items.borrow().of(row..row + 1).start + field.item();
        let item_of = |at: At| {
            let row = self.row_of(at, entries)?;
            let field = self.find.hits.hit(at)?.field;
            Some(self.items.borrow().of(row..row + 1).start + field.item())
        };
        let follows = self.scroller.read(cx).is_following_tail();
        if follows || was.and_then(item_of) != Some(item) {
            self.scroll.to_item(item, cx);
        }
        self.find.start_only = !self.find.start_only;
        self.find.reveal.set(Some(cx.background_executor().now()));
        self.reveal_text(cx);
    }

    /// Asks the Kit text view holding the current match, if one does, to
    /// scroll it into view. Text rho-ui draws does so itself.
    fn reveal_text(&self, cx: &mut App) {
        if !self.find.reveal_due(cx) {
            return;
        }
        let Some(at) = self.find.hits.current() else {
            return;
        };
        let Some(hit) = self.find.hits.hit(at) else {
            return;
        };
        let (state, range) = match hit.field {
            Field::Part(n) => {
                let Some(markdown) = self.markdown.get(at.entry).and_then(|parts| parts.get(n))
                else {
                    return;
                };
                (markdown.text.clone(), hit.range.clone())
            }
            Field::Body | Field::Code => {
                let Some(body) = self.bodies.iter().find(|body| body.entry == at.entry) else {
                    return;
                };
                let Some(rendered) = body.rendered(cx) else {
                    return;
                };
                let Some(range) = body.marked_range(&rendered, hit.field, &hit.range) else {
                    return;
                };
                (body.state().clone(), range)
            }
            Field::Card(..)
            | Field::Story
            | Field::Line
            | Field::Command
            | Field::Note(_)
            | Field::Output(_) => return,
        };
        let revealed = state.update(cx, |state, cx| state.reveal_range(range, cx));
        if revealed.is_ok() {
            self.find.reveal.set(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(field: Field, range: Range<usize>) -> Hit {
        Hit { field, range }
    }

    /// Matches by entry: entry 0 has two, entry 1 none, entry 2 one.
    fn hits() -> Hits {
        let mut hits = Hits::default();
        hits.set(
            0,
            vec![hit(Field::Part(0), 0..2), hit(Field::Part(0), 5..7)],
        );
        hits.set(1, Vec::new());
        hits.set(2, vec![hit(Field::Body, 3..5)]);
        hits
    }

    #[test]
    fn matcher_ignores_case_and_gives_byte_ranges() {
        // A query, a text, and the byte ranges found, as (start, end).
        type Case = (&'static str, &'static str, &'static [(usize, usize)]);
        let cases: [Case; 5] = [
            ("walk", "Walk the WALKER", &[(0, 4), (9, 13)]),
            // Non-ASCII before and inside the match: byte offsets.
            ("über", "Grüße, ÜBER alles", &[(9, 14)]),
            // Regex syntax is literal text.
            ("a.b(", "axb( a.b(", &[(5, 9)]),
            ("[x]*", "[x]* x", &[(0, 4)]),
            ("", "anything", &[]),
        ];
        for (query, text, expected) in cases {
            let found: Vec<_> = Matcher::new(query).map_or_default(|matcher| {
                let found = matcher.find(text);
                found.map(|range| (range.start, range.end)).collect()
            });
            assert_eq!(found, expected, "{query:?} in {text:?}");
        }
    }

    /// A search result's own marks give way where find marks: both have a
    /// background, and either could show.
    #[test]
    fn a_match_uncovers_the_marks_under_it() {
        let style = HighlightStyle::default();
        let base = vec![(0..4, style), (6..12, style), (14..16, style)];
        let marks = [(2..5, false), (7..8, true), (9..10, false), (13..17, false)];
        let left: Vec<_> = uncovered(base, &marks)
            .into_iter()
            .map(|(range, _)| (range.start, range.end))
            .collect();
        assert_eq!(left, [(0, 2), (6, 7), (8, 9), (10, 12)]);
    }

    #[test]
    fn steps_wrap_around_and_pick_starts_from_a_position() {
        let mut hits = hits();
        assert_eq!(hits.count(), Some((1, 3)));
        let mut seen = Vec::new();
        for _ in 0..4 {
            hits.step(Direction::Next);
            seen.push(hits.count().map(|(current, _)| current));
        }
        // Entry 1, with none, is skipped.
        assert_eq!(seen, [Some(2), Some(3), Some(1), Some(2)]);
        hits.step(Direction::Previous);
        hits.step(Direction::Previous);
        assert_eq!(hits.current(), Some(At { entry: 2, ix: 0 }));

        hits.pick(|_, hit| hit.range.start >= 5);
        assert_eq!(hits.current(), Some(At { entry: 0, ix: 1 }));
        // Nothing from there on: the last match above.
        hits.pick(|entry, _| entry >= 3);
        assert_eq!(hits.current(), Some(At { entry: 2, ix: 0 }));
    }

    #[test]
    fn current_match_stays_put_as_entries_change() {
        let mut hits = Hits::default();
        hits.set(0, Vec::new());
        assert_eq!(hits.count(), None);
        // Matches arrive: the first is current.
        hits.set(
            0,
            vec![hit(Field::Part(0), 0..2), hit(Field::Part(0), 5..7)],
        );
        hits.set(2, vec![hit(Field::Body, 3..5)]);
        hits.step(Direction::Next);
        // A match comes before it in its entry, and more in a new entry.
        let grown = vec![
            hit(Field::Part(0), 0..2),
            hit(Field::Part(0), 3..4),
            hit(Field::Part(0), 5..7),
        ];
        hits.set(0, grown);
        hits.set(3, vec![hit(Field::Line, 0..1)]);
        assert_eq!(hits.current(), Some(At { entry: 0, ix: 2 }));
        assert_eq!(hits.count(), Some((3, 5)));
        // It went: the next match after it is current.
        hits.set(0, vec![hit(Field::Part(0), 0..2)]);
        assert_eq!(hits.current(), Some(At { entry: 2, ix: 0 }));
        // Its entry went: the last match left is.
        hits.truncate(1);
        assert_eq!(hits.count(), Some((1, 1)));
        hits.truncate(0);
        assert_eq!(hits.count(), None);
    }
}
