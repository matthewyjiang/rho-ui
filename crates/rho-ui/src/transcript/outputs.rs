//! The deferred tool output of the transcript's open steps: which items
//! to fetch, and where each fetch stands ([`work::deferred`]).

use gpui_kit::App;
use rho_ui_core::{presentation, Entry, OutputRef};

use super::Transcript;
use crate::work::deferred::OutputFetch;

impl Transcript {
    /// Marks the deferred items the open steps show that nobody asked for
    /// yet as on their way, and returns them, to fetch.
    pub(crate) fn start_fetches(&mut self, entries: &[Entry]) -> Vec<OutputRef> {
        let mut wanted = Vec::new();
        for (ix, entry) in entries.iter().enumerate() {
            let Entry::Tool(tool) = entry else {
                continue;
            };
            if !self.details.get(ix).is_some_and(|open| open.is_open()) {
                continue;
            }
            for shown in presentation::shown_deferred(tool) {
                let item = shown.item();
                if self.outputs.contains_key(item) {
                    continue;
                }
                if shown.fits_an_answer() {
                    self.outputs.insert(item.clone(), OutputFetch::Loading);
                    wanted.push(item.clone());
                } else {
                    self.outputs.insert(item.clone(), OutputFetch::TooLarge);
                }
            }
        }
        wanted
    }

    /// Whether an open step still waits for its output.
    pub(super) fn fetches_outputs(&self) -> bool {
        self.outputs
            .values()
            .any(|fetch| *fetch == OutputFetch::Loading)
    }

    /// `item` came, and is in its steps now: it stands nowhere.
    pub(crate) fn output_fetched(&mut self, item: &OutputRef) {
        self.outputs.remove(item);
    }

    /// `item`, which entries `showing` show, couldn't be fetched, as
    /// `fetch` says: their steps say so.
    pub(crate) fn output_failed(
        &mut self,
        item: &OutputRef,
        fetch: OutputFetch,
        showing: &[usize],
        cx: &mut App,
    ) {
        self.outputs.insert(item.clone(), fetch);
        let rows: Vec<usize> = showing
            .iter()
            .filter_map(|&ix| self.timeline.row_of(ix))
            .collect();
        for row in rows {
            self.remeasure(row..row + 1, cx);
        }
    }

    /// Forgets the items that failed, to fetch them again.
    pub(crate) fn retry_outputs(&mut self) {
        self.outputs
            .retain(|_, fetch| *fetch != OutputFetch::Failed);
    }

    /// The session attached anew: what failed over the old connection, or
    /// was still on its way there, is asked for again over the new one.
    pub(crate) fn reattached(&mut self) {
        self.outputs
            .retain(|_, fetch| matches!(fetch, OutputFetch::Gone | OutputFetch::TooLarge));
    }
}
