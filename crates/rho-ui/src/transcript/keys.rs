//! The transcript from the keyboard: what folds in it is one list, whose
//! rows are the lines a click opens or folds, each known by the [`Action`]
//! the click asks for. A finished turn's line, a run of work and its steps are
//! such lines; what else takes the keyboard, such as a reply's Copy or a line
//! that opens a conversation, stays a Tab stop of its own.

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

use gpui_kit::component::ElementExt as _;
use gpui_kit::{App, Context, ParentElement, StatefulInteractiveElement, Styled, Window};
use rho_ui_core::{Entry, Row};

use super::{scroll::Scroll, Action, Transcript};
use crate::{
    row_keys::{RowCursor, RowKey},
    work::{self, Fold, Step},
};

/// Which line the keyboard is at.
pub(crate) struct Keys {
    cursor: RowCursor<Action>,
    /// Whether the highlighted line is to be scrolled into view as it is
    /// drawn.
    reveal: Rc<Cell<bool>>,
    /// The lines on screen as last drawn, and whether each is all in view, so
    /// that showing it scrolls nothing.
    seen: Rc<RefCell<Vec<(Action, bool)>>>,
    scroll: Scroll,
}

impl Keys {
    pub(super) fn new(scroll: Scroll, cx: &App) -> Self {
        Self {
            cursor: RowCursor::new(cx),
            reveal: Rc::default(),
            seen: Rc::default(),
            scroll,
        }
    }

    /// Makes `line`, which has an ID and an accessible name and does
    /// `action` on a click, a row of the list ([`RowCursor::mark`]).
    pub(crate) fn mark<E>(&self, line: E, action: Action, cx: &App) -> E
    where
        E: StatefulInteractiveElement + ParentElement + Styled,
    {
        let line = self.cursor.mark(line, &action, cx);
        let is_at = self.cursor.at() == Some(&action);
        let (reveal, seen) = (Rc::clone(&self.reveal), Rc::clone(&self.seen));
        let scroll = self.scroll.clone();
        line.on_prepaint(move |bounds, window, cx| {
            if bounds.intersects(&window.content_mask().bounds) {
                seen.borrow_mut()
                    .push((action, scroll.is_clear(bounds, window)));
            }
            if is_at && reveal.take() {
                window.defer(cx, move |window, cx| scroll.show(bounds, window, cx));
            }
        })
    }

    /// The transcript is about to be drawn anew.
    pub(super) fn redraws(&self) {
        self.seen.borrow_mut().clear();
    }

    /// Whether `line` is on screen, or about to be.
    fn is_seen(&self, line: Action) -> bool {
        let coming = self.reveal.get() && self.cursor.at() == Some(&line);
        coming || self.seen.borrow().iter().any(|&(seen, _)| seen == line)
    }

    /// Whether `line` is on screen, all in view.
    fn is_whole(&self, line: Action) -> bool {
        self.seen.borrow().contains(&(line, true))
    }
}

impl Transcript {
    /// The lines that open or fold, in the order they show. A plain chat has
    /// none, which isn't looked for anew in all of it at each frame.
    fn lines<'a>(&'a self, entries: &'a [Entry]) -> impl Iterator<Item = Action> + 'a {
        let rows = if self.is_plain_chat() {
            0..0
        } else {
            0..self.timeline.rows().len()
        };
        rows.flat_map(|row| self.lines_at(row, entries))
    }

    /// Whether there are any of those lines. Each frame asks, and where there
    /// are none that takes a look at all of a long session, so this looks only
    /// where one can be.
    fn has_lines(&self, entries: &[Entry]) -> bool {
        let mut turns = 0..self.timeline.turns().len();
        let mut rows = self.timeline.rows().iter().enumerate();
        !self.is_plain_chat()
            && (turns.any(|turn| self.has_line(turn, entries))
                || rows.any(|(row, shown)| {
                    matches!(shown, Row::Work(_)) && !self.lines_at(row, entries).is_empty()
                }))
    }

    /// Those lines of row `row`, and of the turn's line under it.
    fn lines_at(&self, row: usize, entries: &[Entry]) -> Vec<Action> {
        let mut lines = match self.timeline.rows().get(row) {
            Some(Row::Work(run)) if !self.is_folded_away(row, entries) => {
                self.lines_of(row, run.clone(), entries)
            }
            _ => Vec::new(),
        };
        let turn = self.timeline.turn_of(row);
        lines.extend(
            turn.filter(|&turn| {
                self.timeline.turns().get(turn) == Some(&row) && self.has_line(turn, entries)
            })
            .map(|turn| Action::Worked { turn }),
        );
        lines
    }

    /// The lines row `row` of the steps `run` draws that open or fold.
    fn lines_of(&self, row: usize, run: Range<usize>, entries: &[Entry]) -> Vec<Action> {
        let line = |fold| Action::Fold { row, fold };
        let details = run.clone().filter(|&ix| {
            Step::shown(&entries[ix], ix, self.release.as_ref()).is_some_and(|step| {
                work::opens(step, self.attachments.get(ix).map_or(&[], Vec::as_slice))
            })
        });
        let details = details.map(|ix| line(Fold::Details(ix)));
        if run.len() == 1 || self.is_said_above(row) {
            return details.collect();
        }
        let listed = self.steps.get(row).is_some_and(|steps| steps.is_open());
        std::iter::once(line(Fold::Steps))
            .chain(details.filter(|_| listed))
            .collect()
    }

    /// The row `line` is in.
    fn line_row(&self, line: Action) -> Option<usize> {
        match line {
            Action::Fold { row, .. } => Some(row),
            Action::Worked { turn } => self.timeline.turns().get(turn).copied(),
            Action::Card { entry } => self.timeline.row_of(entry),
        }
    }

    /// The row that shows `line`, if it is still one of the lines.
    fn shown_row(&self, line: Action, entries: &[Entry]) -> Option<usize> {
        (self.line_row(line)).filter(|&row| self.lines_at(row, entries).contains(&line))
    }

    /// The scroller's item `line` is in.
    fn line_item(&self, line: Action, entries: &[Entry]) -> Option<usize> {
        let row = self.shown_row(line, entries)?;
        let Range { start, end } = self.items.borrow().of(row..row + 1);
        // A turn's line is under the last part of its prompt.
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
        if !self.has_lines(entries) {
            return element;
        }
        self.keys.cursor.list(element, act, window, cx)
    }

    /// Shows the highlight while the list has the keyboard: as the list gets
    /// it, on a line on screen, so Tab past the transcript doesn't scroll it.
    /// If its line goes, as when a turn finished and folded, the highlight
    /// goes to the one that folds it, or the one above.
    pub(crate) fn follow_keyboard(&mut self, entries: &[Entry], window: &Window, cx: &mut App) {
        let arrived = self.keys.cursor.follow_keyboard(None, window);
        if !self.keys.cursor.has_keyboard() {
            self.keys.reveal.set(false);
            return;
        }
        if let Some(&at) = self.keys.cursor.at() {
            if self.shown_row(at, entries).is_none() {
                let lines: Vec<_> = self.lines(entries).collect();
                let row = self.line_row(at);
                let above = lines.partition_point(|&line| self.line_row(line) <= row);
                self.keys.cursor.go_to(above.saturating_sub(1), &lines);
            }
        }
        if arrived {
            self.stay_on_screen(entries, cx);
        }
    }

    /// Goes to the last line on screen, nearest the prompt, unless the
    /// highlighted one is; to one all in view, if there is one, so that
    /// nothing scrolls. Says whether it went.
    fn stay_on_screen(&mut self, entries: &[Entry], cx: &mut App) -> bool {
        if self
            .keys
            .cursor
            .at()
            .is_some_and(|&at| self.keys.is_seen(at))
        {
            return false;
        }
        let lines: Vec<_> = self.lines(entries).collect();
        let last = self.scroll.last();
        let ix = lines
            .iter()
            .rposition(|&line| self.keys.is_whole(line))
            .or_else(|| lines.iter().rposition(|&line| self.keys.is_seen(line)))
            .or_else(|| {
                lines
                    .iter()
                    .rposition(|&line| self.line_item(line, entries) <= last)
            })
            .unwrap_or(0);
        self.keys.cursor.go_to(ix, &lines);
        self.reveal_line(entries, cx);
        true
    }

    /// Goes to the line before or after, or gives what a click on this one
    /// asks for. With this one scrolled away, it only goes to one on screen.
    pub(crate) fn walk(&mut self, key: RowKey, entries: &[Entry], cx: &mut App) -> Option<Action> {
        if self.stay_on_screen(entries, cx) {
            return None;
        }
        let at = *self.keys.cursor.at()?;
        let lines: Vec<_> = self.lines(entries).collect();
        // Older rows may have moved it.
        self.keys.cursor.follow(&lines);
        match key {
            RowKey::Previous => self.keys.cursor.previous(&lines),
            RowKey::Next => self.keys.cursor.next(&lines),
            RowKey::Open => return Some(at),
            // The lines have no menu, and the session view leaves the list.
            RowKey::Menu | RowKey::Leave => return None,
        }
        self.reveal_line(entries, cx);
        None
    }

    /// Where `line` is in the list.
    pub(super) fn line_ix(&self, line: Action, entries: &[Entry]) -> Option<usize> {
        self.lines(entries).position(|at| at == line)
    }

    /// The keyboard goes on from `line`, which was at `was` and did what it
    /// does: if it is gone, from what is in its place.
    pub(super) fn go_on_from(&mut self, line: Action, was: Option<usize>, entries: &[Entry]) {
        let lines: Vec<_> = self.lines(entries).collect();
        if let Some(ix) = lines.iter().position(|at| *at == line).or(was) {
            self.keys.cursor.go_to(ix, &lines);
        }
    }

    /// The user scrolls: nothing scrolls back, or on to a turn.
    pub(crate) fn let_scroll(&self) {
        self.keys.reveal.set(false);
        self.videos.stay();
        self.forget_jump();
    }

    /// Scrolls the highlighted line into view: to its item first, if that
    /// isn't drawn.
    fn reveal_line(&self, entries: &[Entry], cx: &mut App) {
        let Some(&line) = self.keys.cursor.at() else {
            return;
        };
        self.let_scroll();
        self.keys.reveal.set(true);
        let item = self.line_item(line, entries);
        if let Some(item) = item.filter(|&item| !self.scroll.on_screen(item)) {
            self.scroll.to_item(item, cx);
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
        };
        // Its place is found again as a key is pressed.
        self.keys.cursor.set(Some((0, line)));
    }
}
