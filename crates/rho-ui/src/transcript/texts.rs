//! The Markdown texts the scroller's items show, for a selection that runs
//! past the items it draws ([`crate::session_view::held_rows`]).

use std::ops::Range;

use gpui_kit::component::text::TextViewState;
use gpui_kit::{Entity, Pixels};
use rho_ui_core::{Entry, Row, ToolStatus};

use super::{BodyView, Place, Step, Transcript};
use crate::rail;

impl Transcript {
    /// The texts item `item` shows, in order: none for one folded away. A
    /// tool call's plain lines aren't among them: Kit selects those apart
    /// from the Markdown around them.
    pub(crate) fn texts_at<'a>(
        &'a self,
        item: usize,
        entries: &[Entry],
    ) -> Vec<&'a Entity<TextViewState>> {
        let Some(Place { row, part, .. }) = self.items.borrow().locate(item) else {
            return Vec::new();
        };
        if self.is_folded_away(row, entries) {
            return Vec::new();
        }
        let is_open = |ix: usize| self.details.get(ix).is_some_and(|shows| shows.is_open());
        match self.timeline.rows().get(row) {
            Some(&Row::Message(ix)) => {
                let shows = if self.card_at(row, entries).is_some() {
                    let run = self.placed(row, entries);
                    is_open(ix) && matches!(run.places[row - run.start], rail::Place::Card(_))
                } else {
                    match entries.get(ix) {
                        Some(Entry::User(_) | Entry::Agent(_) | Entry::Tool(_)) => true,
                        Some(Entry::Handoff(_)) => is_open(ix),
                        _ => false,
                    }
                };
                shows
                    .then(|| self.text(ix, part))
                    .flatten()
                    .into_iter()
                    .collect()
            }
            Some(Row::Work(run)) if run.len() == 1 || self.steps[row].is_open() => run
                .clone()
                .filter(|&ix| is_open(ix))
                .filter(|&ix| {
                    entries
                        .get(ix)
                        .and_then(|entry| Step::shown(entry, ix, self.release.as_ref()))
                        .is_some()
                })
                .filter_map(|ix| self.bodies.iter().find(|body| body.entry == ix))
                .map(BodyView::state)
                .collect(),
            Some(Row::Work(_)) | None => Vec::new(),
        }
    }

    /// Whether text that item `item` shows, and [`Self::texts_at`] doesn't
    /// list, may still change: the output of a call that runs, or a surface.
    pub(crate) fn may_grow_at(&self, item: usize, entries: &[Entry]) -> bool {
        let Some(Place { row, .. }) = self.items.borrow().locate(item) else {
            return false;
        };
        if self.is_folded_away(row, entries) {
            return false;
        }
        let run = match self.timeline.rows().get(row) {
            Some(Row::Work(run)) if run.len() == 1 || self.steps[row].is_open() => run.clone(),
            _ => return self.surface_row(row, entries).is_some(),
        };
        run.filter(|&ix| self.details.get(ix).is_some_and(|shows| shows.is_open()))
            .filter_map(|ix| entries.get(ix)?.as_step())
            .any(|step| {
                matches!(step, rho_ui_core::Step::Tool(tool)
                    if matches!(tool.status(), ToolStatus::Pending | ToolStatus::Running))
            })
    }

    /// Whether `text` is a step's, which shows no more of it than fits, and
    /// scrolls the rest.
    pub(crate) fn may_clip(&self, text: &Entity<TextViewState>) -> bool {
        self.bodies.iter().any(|body| body.state() == text)
    }

    /// How tall `items` are together, by the height of the others for those
    /// that were never laid out.
    pub(crate) fn height_of(&self, items: Range<usize>) -> Pixels {
        self.scroll.heights.borrow().of_all(items)
    }

    /// The item that shows `text`, while the transcript has it.
    pub(crate) fn item_of(&self, text: &Entity<TextViewState>) -> Option<usize> {
        let messages = self.markdown.iter().flat_map(|parts| {
            let parts = parts.iter().enumerate();
            parts.map(|(part, markdown)| (&markdown.text, markdown.row.get(), part))
        });
        let steps = self.bodies.iter().map(|body| (body.state(), body.row(), 0));
        let (_, row, part) = messages.chain(steps).find(|(shown, ..)| *shown == text)?;
        Some(self.items.borrow().of(row..row + 1).start + part)
    }
}
