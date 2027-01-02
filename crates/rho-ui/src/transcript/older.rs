//! Older history, which a session that opened at its newest turns loads as
//! the user scrolls up: the row that stands for it above the first, and
//! the entries it puts before the others.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button, h_flex, spinner::Spinner, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled, Window,
};
use rho_ui_core::{Entry, Row, Timeline};

use super::finished::Working;
use super::{previews, Transcript};
use crate::design::CONTENT_WIDTH;
use crate::work::Disclosure;

/// Where the session's older history stands, as the row above the first
/// shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Older {
    /// The transcript reaches the session's beginning: no row.
    #[default]
    None,
    /// Some is left to load: a spinner, whether a page is on its way or
    /// not yet asked for, as reaching the row asks for one.
    Left,
    /// The last page failed: what to do about it.
    Failed,
}

/// Whether the user reads what is on screen as a page of older history
/// arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reader {
    Here,
    /// The transcript waits at the top, to jump to what the pages bring.
    Waiting,
}

/// What the older-history row's Retry calls.
pub(crate) type RetryHandler = Rc<dyn Fn(&mut Window, &mut App)>;

impl Transcript {
    /// How many of the scroller's items come before the first row's: the
    /// older-history row, while some is left.
    pub(crate) fn lead(&self) -> usize {
        self.items.borrow().lead()
    }

    /// Shows `older` above the first row.
    pub(crate) fn set_older(&mut self, older: Older, entries: &[Entry], cx: &mut App) {
        if self.older == older {
            return;
        }
        let lead = usize::from(older != Older::None);
        let edit = self.items.borrow_mut().set_lead(lead);
        self.splice(edit, cx);
        self.older = older;
        if lead > 0 {
            self.scroll.remeasure(0..lead, cx);
        }
        self.ending_changed(0, entries, cx);
    }

    /// `added` entries of older history went before the first: what the
    /// transcript built moves along with its entries, rows and turns, and
    /// the new entries get rows above the one being read. A work row the
    /// page joined or split is built again.
    pub(crate) fn prepend(
        &mut self,
        added: usize,
        entries: &[Entry],
        reader: Reader,
        cx: &mut App,
    ) {
        self.scroll.page_lands(cx);
        let mut timeline = Timeline::default();
        let _ = timeline.sync(entries);
        let (replaced, front) = self.front_rows(&timeline, added);
        let joined = (replaced > 0).then(|| self.first_run_shows());
        let new_turns = self.replace_timeline(timeline);
        self.names.prepend(added, new_turns);
        self.entries_moved(added, cx);

        let fresh = front - usize::from(joined.is_some());
        self.steps.splice(
            0..replaced,
            std::iter::repeat_n(Disclosure::Folded, fresh).chain(joined),
        );
        self.details
            .splice(0..0, std::iter::repeat_n(Disclosure::Folded, added));
        self.worked
            .splice(0..0, std::iter::repeat_n(Working::Folded, new_turns));
        self.clock.prepend(new_turns);
        self.line_moved(added, front - replaced, new_turns);
        self.scopes.get_mut().clear();
        self.excerpts.get_mut().clear();
        // The latest handoff stays the latest; with none before, the page
        // may hold one.
        self.latest_handoff =
            (self.latest_handoff).or_else(|| super::handoff::latest(entries).map(|(ix, _)| ix));
        self.attachments
            .splice(0..0, entries[..added].iter().map(previews));

        let markdown: Vec<_> = entries[..added]
            .iter()
            .enumerate()
            .map(|(ix, entry)| self.markdown(ix, entry, cx))
            .collect();
        self.markdown.splice(0..0, markdown);
        self.message_bytes
            .splice(0..0, entries[..added].iter().map(super::streaming::bytes));
        for (ix, parts) in self.markdown.iter().enumerate().skip(added) {
            if let Some(row) = self.timeline.row_of(ix) {
                for part in parts {
                    part.row.set(row);
                }
            }
        }
        for ix in 0..added {
            self.scan(ix, entries, cx);
        }
        // The first row in view that the page leaves as it is keeps its
        // place, rather than the one at the top: that may be the
        // older-history row, or the work row the page joined.
        let joined_turn = new_turns.checked_sub(1);
        let read = self.scroll.is_read(cx).then(|| {
            let items = self.items.borrow();
            let folds = |item: usize| {
                items.locate(item).is_some_and(|place| {
                    let row = place.row + front - replaced;
                    joined_turn.is_some_and(|turn| {
                        self.clock.is_finished(turn) && self.folds(row, entries) == Some(turn)
                    })
                })
            };
            let top = self.scroll.top(cx).item_ix;
            let height = self.scroll.view().size.height;
            let folds = reader == Reader::Here
                && (top..items.len())
                    .take_while(|&item| self.scroll.down(item, cx) < height)
                    .any(folds);
            let stays = self.scroll.anchor(cx).item.max(items.of(0..replaced).end);
            (stays, self.scroll.down(stays, cx), folds)
        });
        // The page's last turn finished, and folds now that its prompt is
        // here: not under the user, who reads its working.
        if let (Some(turn), Some((_, _, true))) = (joined_turn, read) {
            self.worked[turn] = if self.lone_summary(turn)
                && !self.steps[self.timeline.turns()[turn] + 1].is_open()
            {
                Working::Past
            } else {
                Working::Kept
            };
        }
        let counts: Vec<usize> = (0..front)
            .map(|row| self.item_count(row, entries))
            .collect();
        let edit = self.items.borrow_mut().prepend(replaced, &counts);
        let read = read.and_then(|(item, down, _)| Some((edit.moved(item)?, down)));
        self.splice(edit, cx);
        // Rows that came before any prompt are the newest new turn's now,
        // and fold with its working if it finished. A message among them may
        // have an earlier one's line.
        let first = self.timeline.turns().first();
        let first = 0..first.map_or(self.timeline.rows().len(), |first| *first);
        let joined = joined_turn.map_or(first, |joined| self.timeline.turn_rows(joined));
        self.remeasure(joined, cx);
        if let Some((item, down)) = read {
            let down = joined_turn
                .filter(|&turn| self.worked[turn] == Working::Kept)
                .and_then(|turn| self.after_summary(turn, item, down, Working::Kept, cx))
                .unwrap_or(down);
            self.scroll.keep(item, down, cx);
        }
        // Laid out anew, the older-history row asks for the next page once
        // it is in reach: the scroller lays out an item above the window
        // only while it is unmeasured.
        let lead = self.lead();
        self.scroll.remeasure(0..lead, cx);
        self.find_prepended(added, entries, cx);
        self.ending_changed(new_turns, entries, cx);
        let seam = front - replaced;
        self.retell(seam..seam + 1, entries, cx);
    }

    /// Takes `timeline`, built with older history; how many turns that added.
    fn replace_timeline(&mut self, timeline: Timeline) -> usize {
        let before = self.timeline.turns().len();
        self.timeline = timeline;
        self.rail.turns_changed();
        self.timeline.turns().len() - before
    }

    /// Whether the first row, a run of work that a page is about to join,
    /// lists its steps then, as before. A single step has no line to open it
    /// by: with its details open, it still shows.
    fn first_run_shows(&self) -> Disclosure {
        match self.timeline.rows().first() {
            Some(Row::Work(run)) if run.len() == 1 && self.details[run.start].is_open() => {
                Disclosure::Open
            }
            _ => self.steps[0],
        }
    }

    /// `added` entries went before the first, in the timeline too: moves
    /// along what is kept by its entry.
    fn entries_moved(&mut self, added: usize, cx: &mut App) {
        if let Some(hold) = &mut self.release {
            hold.entry += added;
        }
        for diff in &mut self.diffs {
            diff.entry += added;
        }
        if let Some(ix) = &mut self.latest_handoff {
            *ix += added;
        }
        if let Some((ix, _)) = &mut self.retry {
            *ix += added;
        }
        for body in &mut self.bodies {
            let entry = body.entry + added;
            body.moved(entry, self.timeline.row_of(entry));
        }
        self.links.update(cx, |links, _| links.prepend(added));
        self.pictures
            .update(cx, |pictures, _| pictures.prepend(added));
        self.prepend_videos(added, cx);
    }

    /// How the rows of the entries before entry `added` meet the rows built
    /// before they came, in `timeline`, built with them: how many of the
    /// old rows went, and how many new rows come before the first old one
    /// that stayed. The first goes if the new entries' work joined it, and a
    /// run of work does if the page named one of its calls a bot's post,
    /// which is a message and splits it.
    fn front_rows(&self, timeline: &Timeline, added: usize) -> (usize, usize) {
        let (old, new) = (self.timeline.rows(), timeline.rows());
        let stayed = old.iter().rev().zip(new.iter().rev());
        let stayed = stayed.take_while(|(old, new)| match (old, new) {
            (Row::Message(old), Row::Message(new)) => old + added == *new,
            (Row::Work(old), Row::Work(new)) => {
                old.start + added == new.start && old.end + added == new.end
            }
            (Row::Message(_) | Row::Work(_), _) => false,
        });
        let stayed = stayed.count();
        (old.len() - stayed, new.len() - stayed)
    }

    /// The row above the first while older history is left.
    pub(crate) fn render_older(&self, retry: &RetryHandler, cx: &App) -> AnyElement {
        let row = h_flex()
            .id("older-history")
            .test_support()
            .w_full()
            .max_w(CONTENT_WIDTH)
            .mx_auto()
            // As tall with Retry as with the spinner.
            .h_12()
            .justify_center()
            .gap_2()
            .text_sm()
            .text_color(cx.theme().muted_foreground);
        match self.older {
            Older::Failed => {
                let retry = Rc::clone(retry);
                row.child(
                    Icon::new(Lucide::TriangleAlert)
                        .small()
                        .text_color(cx.theme().warning),
                )
                .child(SharedString::from("Couldn't load older messages"))
                .child(
                    Button::new("older-history-retry")
                        .label("Retry")
                        .small()
                        .outline()
                        .on_click(move |_, window, cx| retry(window, cx)),
                )
                .into_any_element()
            }
            Older::Left | Older::None => row
                .child(div().child(Spinner::new().xsmall()))
                .into_any_element(),
        }
    }
}
