//! A reading position that survives a replay of the transcript.

use std::mem::{self, Discriminant};

use gpui_kit::{App, ListOffset, Pixels};
use rho_ui_core::{Entry, NotificationId, Row};

use super::Transcript;

/// Where the transcript is scrolled, saved across a replay that rebuilds
/// every row.
pub(crate) enum Viewport {
    /// Following the live end.
    Tail,
    /// Scrolled up, with this row at the top.
    Reading(Anchor),
}

/// The top row, by the entry it draws rather than its index, which a
/// replay can shift.
pub(crate) struct Anchor {
    entry: EntryAnchor,
    /// How many earlier entries match `entry`, for entries without an ID.
    occurrence: usize,
    /// Which of the row's list items: a long reply draws several.
    part: usize,
    offset: Pixels,
}

/// An entry by its ID, or by its whole value when it has none.
enum EntryAnchor {
    Identified {
        kind: Discriminant<Entry>,
        id: String,
    },
    Other(Box<Entry>),
}

impl EntryAnchor {
    fn new(entry: &Entry) -> Self {
        match entry_id(entry) {
            Some(id) => Self::Identified {
                kind: mem::discriminant(entry),
                id: id.to_owned(),
            },
            None => Self::Other(Box::new(entry.clone())),
        }
    }

    fn matches(&self, entry: &Entry) -> bool {
        match self {
            Self::Identified { kind, id } => {
                *kind == mem::discriminant(entry) && entry_id(entry) == Some(id.as_str())
            }
            Self::Other(saved) => saved.as_ref() == entry,
        }
    }
}

fn entry_id(entry: &Entry) -> Option<&str> {
    match entry {
        Entry::User(message) => Some(message.id()),
        Entry::Agent(message) | Entry::Thought(message) => Some(message.id()),
        Entry::Tool(tool) => Some(tool.id()),
        Entry::Notice(notice) => notice.id().map(NotificationId::as_str),
        Entry::Compaction(_)
        | Entry::Handoff(_)
        | Entry::Surface(_)
        | Entry::Child(_)
        | Entry::Wake(_) => None,
    }
}

impl Transcript {
    /// Where the transcript is scrolled now, over `entries` as drawn.
    pub(crate) fn viewport(&self, entries: &[Entry], cx: &App) -> Viewport {
        let Some((entry, part)) = self.top_entry(cx) else {
            return Viewport::Tail;
        };
        let anchor = EntryAnchor::new(&entries[entry]);
        Viewport::Reading(Anchor {
            occurrence: entries[..entry]
                .iter()
                .filter(|entry| anchor.matches(entry))
                .count(),
            entry: anchor,
            part,
            offset: self.scroll.top(cx).offset_in_item,
        })
    }

    /// The entry whose row is at the view's top, or the first of a run of
    /// work, and which of the row's list items is, unless the transcript is
    /// at its end.
    fn top_entry(&self, cx: &App) -> Option<(usize, usize)> {
        if !self.scroll.is_leaving_end(cx) {
            return None;
        }
        let place = self.items.borrow().locate(self.scroll.top(cx).item_ix)?;
        let entry = match &self.timeline.rows()[place.row] {
            Row::Message(entry) => *entry,
            Row::Work(range) => range.start,
        };
        Some((entry, place.part))
    }

    fn lists_steps_at_top(&self, cx: &App) -> bool {
        let top = self.items.borrow().locate(self.scroll.top(cx).item_ix);
        top.and_then(|place| self.steps.get(place.row))
            .is_some_and(|steps| steps.is_open())
    }

    /// Where the user reads over `shown`, the entries as drawn, which
    /// `replayed` replaces from entry `from` on: `None` above that, where
    /// the rows stay, and if `replayed` is of another conversation there.
    pub(crate) fn place_over_replay(
        &self,
        shown: &[Entry],
        replayed: &[Entry],
        from: usize,
        cx: &App,
    ) -> Option<Viewport> {
        let (top, _) = self.top_entry(cx).filter(|(top, _)| *top >= from)?;
        let viewport = self.lasting_viewport(shown, cx);
        let Viewport::Reading(anchor) = &viewport else {
            return None;
        };
        let replays = || replayed.iter().any(|entry| anchor.entry.matches(entry));
        // It starts later than the user reads, with the same history before.
        let starts_later = || {
            let first = replayed.first().map(EntryAnchor::new);
            first.is_some_and(|first| shown[top..].iter().any(|entry| first.matches(entry)))
        };
        (replays() || starts_later()).then_some(viewport)
    }

    /// [`Self::viewport`], for a transcript built anew: a wake, a handoff,
    /// a child and a notice without an ID may replay other than they came
    /// live, or not at all, so for one at the top stands the next entry
    /// with an ID that has a row. Steps listed at the top are folded then, so
    /// their row is read from its start.
    pub(crate) fn lasting_viewport(&self, entries: &[Entry], cx: &App) -> Viewport {
        let mut viewport = self.viewport(entries, cx);
        let Viewport::Reading(anchor) = &mut viewport else {
            return viewport;
        };
        if self.lists_steps_at_top(cx) {
            anchor.offset = Pixels::ZERO;
        }
        let EntryAnchor::Other(top) = &anchor.entry else {
            return viewport;
        };
        if !matches!(
            **top,
            Entry::Wake(_) | Entry::Handoff(_) | Entry::Child(_) | Entry::Notice(_)
        ) {
            return viewport;
        }
        let next = entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| anchor.entry.matches(entry))
            .nth(anchor.occurrence)
            .and_then(|(top, _)| {
                entries.iter().enumerate().skip(top).find(|&(ix, entry)| {
                    entry_id(entry).is_some() && self.timeline.row_of(ix).is_some()
                })
            });
        next.map_or(Viewport::Tail, |(_, entry)| {
            Viewport::Reading(Anchor {
                entry: EntryAnchor::new(entry),
                occurrence: 0,
                part: 0,
                offset: Pixels::ZERO,
            })
        })
    }

    /// Scrolls back to `viewport` over `entries`, or to the end when its
    /// entry is gone.
    pub(crate) fn restore_viewport(&self, viewport: Viewport, entries: &[Entry], cx: &mut App) {
        self.let_scroll();
        let offset = match viewport {
            Viewport::Tail => None,
            Viewport::Reading(anchor) => self.locate_anchor(&anchor, entries),
        };
        if !offset.is_some_and(|offset| self.scroll.to(offset, cx)) {
            self.scroll.to_end(cx);
        }
    }

    /// Whether `viewport`'s row is among `entries`' rows.
    pub(crate) fn holds(&self, viewport: &Viewport, entries: &[Entry]) -> bool {
        match viewport {
            Viewport::Tail => true,
            Viewport::Reading(anchor) => self.locate_anchor(anchor, entries).is_some(),
        }
    }

    fn locate_anchor(&self, anchor: &Anchor, entries: &[Entry]) -> Option<ListOffset> {
        let (entry, _) = entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| anchor.entry.matches(entry))
            .nth(anchor.occurrence)?;
        let row = self.timeline.row_of(entry)?;
        let items = self.items.borrow().of(row..row + 1);
        // A row left out now has none: what follows it stands there.
        if items.is_empty() {
            return Some(ListOffset {
                item_ix: items.start,
                offset_in_item: Pixels::ZERO,
            });
        }
        Some(ListOffset {
            item_ix: (items.start + anchor.part).min(items.end - 1),
            offset_in_item: anchor.offset,
        })
    }
}
