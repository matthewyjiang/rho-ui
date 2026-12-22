//! The transcript from the keyboard: what folds in it is one list, whose
//! rows are the lines a click opens or folds, each known by the [`Action`]
//! the click asks for. A turn's header, a run of work, its steps, a card on
//! the rail and the row that folds cards are such lines; what else takes the
//! keyboard, such as a reply's Copy, stays a Tab stop of its own.

use std::{cell::Cell, ops::Range, rc::Rc, time::Duration};

use gpui_kit::component::{message_scroller::MessageScrollerState, ElementExt as _};
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, ParentElement, StatefulInteractiveElement, Styled,
    Window,
};
use rho_ui_core::{Entry, Row};
use web_time::Instant;

use super::{scroll::Scroll, Action, Transcript};
use crate::{
    rail,
    row_keys::{RowCursor, RowKey},
    scroll_keys::ScrollKey,
    work::{self, Fold, Step},
};

/// How long a line the keyboard opened is kept in view: past the spring a
/// turn's working opens with ([`crate::fold`]), which pushes the line up
/// while the transcript follows its end.
const KEEP_FOR: Duration = Duration::from_secs(1);

/// Whether the highlighted line is to be scrolled into view as it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reveal {
    No,
    Once,
    Until(Instant),
}

/// Which line the keyboard is at.
pub(crate) struct Keys {
    cursor: RowCursor<Action>,
    reveal: Rc<Cell<Reveal>>,
    pub(super) scroll: Scroll,
}

impl Keys {
    pub(super) fn new(scroller: Entity<MessageScrollerState>, cx: &App) -> Self {
        Self {
            cursor: RowCursor::new(cx),
            reveal: Rc::new(Cell::new(Reveal::No)),
            scroll: Scroll::new(scroller),
        }
    }

    /// Makes `line`, which has an ID and an accessible name and does
    /// `action` on a click, a row of the list ([`RowCursor::mark`]).
    pub(crate) fn mark<E>(&self, line: E, action: Action, cx: &App) -> E
    where
        E: StatefulInteractiveElement + ParentElement + Styled,
    {
        let line = self.cursor.mark(line, &action, cx);
        if self.reveal.get() == Reveal::No || self.cursor.at() != Some(&action) {
            return line;
        }
        let (reveal, scroll) = (Rc::clone(&self.reveal), self.scroll.clone());
        line.on_prepaint(move |bounds, window, cx| {
            let now = cx.background_executor().now();
            if !matches!(reveal.get(), Reveal::Until(end) if now < end) {
                reveal.set(Reveal::No);
            }
            window.defer(cx, move |window, cx| scroll.show(bounds, window, cx));
        })
    }
}

impl Transcript {
    /// The lines that open or fold, in the order they show.
    fn lines<'a>(&'a self, entries: &'a [Entry]) -> impl Iterator<Item = Action> + 'a {
        (0..self.timeline.rows().len()).flat_map(|row| {
            let mut lines = if self.is_folded_away(row, entries) {
                Vec::new()
            } else {
                self.lines_of(row, entries)
            };
            let turn = self.timeline.turn_of(row);
            lines.extend(
                turn.filter(|&turn| {
                    self.timeline.turns().get(turn) == Some(&row)
                        && self.clock.is_finished(turn)
                        && self.timeline.working(turn).is_some()
                })
                .map(|turn| Action::Worked { turn }),
            );
            lines
        })
    }

    /// The lines row `row` draws that open or fold.
    fn lines_of(&self, row: usize, entries: &[Entry]) -> Vec<Action> {
        let run = match self.timeline.rows().get(row) {
            Some(Row::Work(run)) => run.clone(),
            Some(Row::Message(_)) => {
                return self.card_line(row, entries).into_iter().collect();
            }
            None => return Vec::new(),
        };
        let line = |fold| Action::Fold { row, fold };
        let details = run.clone().filter(|&ix| {
            Step::shown(&entries[ix], ix, self.release.as_ref()).is_some_and(|step| {
                work::opens(step, self.attachments.get(ix).map_or(&[], Vec::as_slice))
            })
        });
        let details = details.map(|ix| line(Fold::Details(ix)));
        if run.len() == 1 {
            return details.collect();
        }
        let listed = self.steps.get(row).is_some_and(|steps| steps.is_open());
        std::iter::once(line(Fold::Steps))
            .chain(details.filter(|_| listed))
            .collect()
    }

    /// What a click on the card row `row` shows does, if it shows one that
    /// opens.
    fn card_line(&self, row: usize, entries: &[Entry]) -> Option<Action> {
        let (entry, _) = self.card_at(row, entries)?;
        let placed = self.placed(row, entries);
        match placed.places.get(row - placed.start)? {
            rail::Place::Card(_) => self.text(entry, 0).map(|_| Action::Card { entry }),
            rail::Place::Fold { .. } => self
                .card_at(placed.start, entries)
                .map(|(entry, _)| Action::Unfold { entry }),
            rail::Place::Hidden => None,
        }
    }

    /// The row `line` is in.
    fn line_row(&self, line: Action) -> Option<usize> {
        match line {
            Action::Fold { row, .. } => Some(row),
            Action::Worked { turn } => self.timeline.turns().get(turn).copied(),
            Action::Card { entry } | Action::Unfold { entry } => self.timeline.row_of(entry),
        }
    }

    /// The scroller's item `line` is in.
    fn line_item(&self, line: Action, entries: &[Entry]) -> Option<usize> {
        let mut row = self.line_row(line)?;
        if matches!(line, Action::Unfold { .. }) {
            // Named by its run's first card, it shows where that folds.
            row = self
                .run_of(row, entries)
                .find(|&row| self.card_line(row, entries) == Some(line))?;
        }
        let Range { start, end } = self.items.borrow().of(row..row + 1);
        // A turn's header is under the last part of its prompt.
        Some(match line {
            Action::Worked { .. } => end.checked_sub(1)?,
            _ => start,
        })
    }

    /// Makes `element`, around the scroller, the list of those lines, which
    /// hands `act` the keys ([`RowCursor::list`]), if there are any.
    pub(crate) fn list<E: StatefulInteractiveElement, V: 'static>(
        &self,
        element: E,
        act: fn(&mut V, RowKey, &mut Window, &mut Context<'_, V>),
        entries: &[Entry],
        window: &Window,
        cx: &Context<'_, V>,
    ) -> E {
        if self.lines(entries).next().is_none() {
            return element;
        }
        self.keys.cursor.list(element, act, window, cx)
    }

    /// Shows the highlight while the list has the keyboard. As the list gets
    /// it, the highlight stays on its line if that is on screen, or else
    /// goes to the last one that is, nearest the prompt, so Tab past the
    /// transcript doesn't scroll it.
    pub(crate) fn follow_keyboard(&mut self, entries: &[Entry], window: &Window, cx: &mut App) {
        if !self.keys.cursor.follow_keyboard(None, window) {
            return;
        }
        let lines: Vec<_> = self.lines(entries).collect();
        let items: Vec<_> = lines
            .iter()
            .map(|&line| self.line_item(line, entries))
            .collect();
        let scroll = &self.keys.scroll;
        let shown = |item: &Option<usize>| item.is_some_and(|item| scroll.on_screen(item));
        let at = self.keys.cursor.at();
        let kept = lines.iter().position(|line| Some(line) == at);
        let ix = kept
            .filter(|&ix| shown(&items[ix]))
            .or_else(|| items.iter().rposition(shown))
            .or_else(|| items.iter().rposition(|item| *item <= scroll.last()))
            .unwrap_or(0);
        self.keys.cursor.go_to(ix, &lines);
        self.reveal_line(Reveal::Once, entries, cx);
    }

    /// Goes to the line before or after, or gives what a click on this one
    /// asks for. If the line is gone, as when its turn finished and folded,
    /// it only goes to the one that folds it, or the one above.
    pub(crate) fn walk(&mut self, key: RowKey, entries: &[Entry], cx: &mut App) -> Option<Action> {
        let lines: Vec<_> = self.lines(entries).collect();
        let at = *self.keys.cursor.at()?;
        let Some(ix) = lines.iter().position(|line| *line == at) else {
            let row = self.line_row(at);
            let above = lines.partition_point(|&line| self.line_row(line) <= row);
            self.keys.cursor.go_to(above.saturating_sub(1), &lines);
            self.reveal_line(Reveal::Once, entries, cx);
            return None;
        };
        self.keys.cursor.go_to(ix, &lines);
        match key {
            RowKey::Previous => self.keys.cursor.previous(&lines),
            RowKey::Next => self.keys.cursor.next(&lines),
            RowKey::Open => return Some(at),
            // The lines have no menu, and the session view leaves the list.
            RowKey::Menu | RowKey::Leave => return None,
        }
        self.reveal_line(Reveal::Once, entries, cx);
        None
    }

    /// Where `line` is in the list.
    pub(super) fn line_ix(&self, line: Action, entries: &[Entry]) -> Option<usize> {
        self.lines(entries).position(|at| at == line)
    }

    /// The keyboard goes on from `line`, which was at `was` and did what it
    /// does: if it is gone, as the row that folded cards, from what is in
    /// its place.
    pub(super) fn go_on_from(&mut self, line: Action, was: Option<usize>, entries: &[Entry]) {
        let lines: Vec<_> = self.lines(entries).collect();
        if let Some(ix) = lines.iter().position(|at| *at == line).or(was) {
            self.keys.cursor.go_to(ix, &lines);
        }
    }

    /// Keeps the line the keyboard opened in view while it opens.
    pub(crate) fn keep_line_in_view(&self, entries: &[Entry], cx: &mut App) {
        let end = cx.background_executor().now() + KEEP_FOR;
        self.reveal_line(Reveal::Until(end), entries, cx);
    }

    /// The user scrolls: nothing scrolls back.
    pub(crate) fn let_scroll(&self) {
        self.keys.reveal.set(Reveal::No);
    }

    /// Scrolls the highlighted line into view: to its item first, if that
    /// isn't drawn.
    fn reveal_line(&self, reveal: Reveal, entries: &[Entry], cx: &mut App) {
        let Some(&line) = self.keys.cursor.at() else {
            return;
        };
        self.keys.reveal.set(reveal);
        let item = self.line_item(line, entries);
        if let Some(item) = item.filter(|&item| !self.keys.scroll.on_screen(item)) {
            self.keys.scroll.to_item(item, cx);
        }
    }

    /// `added` entries, in `rows` more rows and `turns` more turns, went
    /// before the others.
    pub(super) fn line_moved(&mut self, added: usize, rows: usize, turns: usize) {
        let Some(line) = self.keys.cursor.at().copied() else {
            return;
        };
        let line = match line {
            Action::Fold { row, fold } => Action::Fold {
                row: row + rows,
                fold: match fold {
                    Fold::Steps => Fold::Steps,
                    Fold::Details(ix) => Fold::Details(ix + added),
                },
            },
            Action::Worked { turn } => Action::Worked { turn: turn + turns },
            Action::Card { entry } => Action::Card {
                entry: entry + added,
            },
            Action::Unfold { entry } => Action::Unfold {
                entry: entry + added,
            },
        };
        // Its place is found again as a key is pressed.
        self.keys.cursor.set(Some((0, line)));
    }

    /// Scrolls as `key` says.
    pub(crate) fn scroll(&self, key: ScrollKey, window: &Window, cx: &mut App) {
        self.let_scroll();
        self.keys.scroll.key(key, window, cx);
    }

    /// The scroller's item `item`, drawn as `row`, noting where.
    pub(crate) fn note_item(&self, row: AnyElement, item: usize) -> Div {
        self.keys.scroll.note(row, item)
    }

    /// The transcript is drawn anew.
    pub(crate) fn redraws(&self) {
        self.keys.scroll.redraws();
    }
}
