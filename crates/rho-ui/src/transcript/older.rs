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
    div, AnyElement, App, InteractiveElement as _, IntoElement, ListOffset, ParentElement as _,
    Pixels, SharedString, Styled, Window,
};
use rho_ui_core::{Entry, Row, Timeline};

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

/// What the older-history row's Retry calls.
pub(crate) type RetryHandler = Rc<dyn Fn(&mut Window, &mut App)>;

impl Transcript {
    /// How many of the scroller's items come before the first row's: the
    /// older-history row, while some is left.
    pub(crate) fn lead(&self) -> usize {
        self.items.borrow().lead()
    }

    /// Shows `older` above the first row.
    pub(crate) fn set_older(&mut self, older: Older, cx: &mut App) {
        if self.older == older {
            return;
        }
        let lead = usize::from(older != Older::None);
        let edit = self.items.borrow_mut().set_lead(lead);
        self.splice(edit, cx);
        self.scroll.items_moved();
        self.older = older;
        if lead > 0 {
            self.scroller
                .update(cx, |scroller, cx| scroller.remeasure_items(0..lead, cx));
        }
    }

    /// `added` entries of older history went before the first: what the
    /// transcript built moves along with its entries, rows and turns, and
    /// the new entries get rows above the one being read. A work row the
    /// first entries joined is built again.
    pub(crate) fn prepend(&mut self, added: usize, entries: &[Entry], cx: &mut App) {
        if let Some(hold) = &mut self.release {
            hold.entry += added;
        }
        let mut timeline = Timeline::default();
        let _ = timeline.sync(entries);
        let (replaced, front) = self.front_rows(&timeline, added);
        let turns_before = self.timeline.turns().len();
        self.timeline = timeline;
        let new_turns = self.timeline.turns().len() - turns_before;

        // A work row the page joined stays open or folded as it was.
        let joined = self.steps.first().copied().filter(|_| replaced == 1);
        let fresh = front - usize::from(joined.is_some());
        self.steps.splice(
            0..replaced,
            std::iter::repeat_n(Disclosure::Folded, fresh).chain(joined),
        );
        self.details
            .splice(0..0, std::iter::repeat_n(Disclosure::Folded, added));
        self.worked
            .splice(0..0, std::iter::repeat_n(Disclosure::Folded, new_turns));
        self.clock.prepend(new_turns);
        self.line_moved(added, front - replaced, new_turns);
        self.scroll.items_moved();
        self.unfolded = self.unfolded.iter().map(|first| first + added).collect();
        self.placed.get_mut().clear();
        self.excerpts.get_mut().clear();
        for diff in &mut self.diffs {
            diff.entry += added;
        }
        // The latest handoff stays the latest; with none before, the page
        // may hold one.
        self.latest_handoff = match self.latest_handoff {
            Some(ix) => Some(ix + added),
            None => super::handoff::latest(entries).map(|(ix, _)| ix),
        };
        if let Some((ix, _)) = &mut self.retry {
            *ix += added;
        }
        for body in &mut self.bodies {
            let entry = body.entry + added;
            body.moved(entry, self.timeline.row_of(entry));
        }
        self.attachments
            .splice(0..0, entries[..added].iter().map(previews));
        self.links.update(cx, |links, _| links.prepend(added));
        self.pictures
            .update(cx, |pictures, _| pictures.prepend(added));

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
        // The scroller keeps the item at the top where it was, but one it
        // replaces goes back to the start of the splice: the page's first
        // row. A user on the older-history row reads the row below it, and
        // one on the work row the page joined reads that row: it stays at
        // the top, as far into it as it was, and the page goes above.
        let top = self.scroller.read(cx).logical_scroll_top();
        let into = if top.item_ix < self.lead() {
            Pixels::ZERO
        } else {
            top.offset_in_item
        };
        let counts: Vec<usize> = (0..front).map(|row| self.item_count(row)).collect();
        let edit = self.items.borrow_mut().prepend(replaced, &counts);
        let moved = top.item_ix < edit.old.end;
        self.splice(edit, cx);
        // Rows that came before any prompt are the newest new turn's now,
        // and fold with its working if it finished.
        if let Some(joined) = new_turns.checked_sub(1) {
            self.remeasure(self.timeline.turn_rows(joined), cx);
        }
        if let Some(row) = self.timeline.row_of(added).filter(|_| moved) {
            let read = ListOffset {
                item_ix: self.items.borrow().of(row..row + 1).start,
                offset_in_item: into,
            };
            self.scroller
                .update(cx, |scroller, cx| scroller.scroll_to_offset(read, cx));
        }
        // Laid out anew, the older-history row asks for the next page once
        // it is in reach: the scroller lays out an item above the window
        // only while it is unmeasured.
        let lead = self.lead();
        self.scroller
            .update(cx, |scroller, cx| scroller.remeasure_items(0..lead, cx));
        self.find_prepended(added, entries, cx);
    }

    /// How the rows of the entries before entry `added` meet the rows built
    /// before they came, in `timeline`, built with them: how many of the
    /// old rows went, the first if the new entries' work joined it, and how
    /// many new rows come before the first old one that stayed.
    fn front_rows(&self, timeline: &Timeline, added: usize) -> (usize, usize) {
        let Some(first) = self.timeline.rows().first() else {
            return (0, timeline.rows().len());
        };
        let start = match first {
            Row::Message(ix) => *ix,
            Row::Work(run) => run.start,
        } + added;
        let row = timeline
            .row_of(start)
            .expect("an entry that had a row has one with older history before it");
        let joined = matches!(&timeline.rows()[row], Row::Work(run) if run.start < start);
        if joined {
            (1, row + 1)
        } else {
            (0, row)
        }
    }

    /// The row above the first while older history is left.
    pub(crate) fn render_older(&self, retry: &RetryHandler, cx: &App) -> AnyElement {
        let row = h_flex()
            .id("older-history")
            .test_support()
            .w_full()
            .max_w(CONTENT_WIDTH)
            .mx_auto()
            .py_3()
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
