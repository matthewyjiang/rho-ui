//! The list or the board from the keyboard: which rows it walks, in the
//! order they show, and what each key does at one.

use gpui_kit::{Context, SharedString, Window};

use rho_ui_core::Kind;

use super::{AgentsSurface, Item, Rows};
use crate::machines::SessionKey;
use crate::row_keys::RowKey;

/// What the keyboard can be at.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum RowId {
    /// A session's request that waits on the person, by its place among
    /// the session's.
    Ask(SessionKey, usize),
    /// A session, as a row or a card.
    Session(SessionKey),
    /// The header that folds the finished part.
    Finished,
}

impl RowId {
    pub(super) fn element_id(&self) -> SharedString {
        match self {
            Self::Ask(id, ask) => format!("agents-row-{id}-ask-{ask}").into(),
            Self::Session(id) => format!("agents-row-{id}").into(),
            Self::Finished => "agents-row-finished".into(),
        }
    }
}

impl AgentsSurface {
    /// Shows the highlight while the list has the keyboard, on its first row
    /// if on none yet, and as the list gets it, scrolls to it. Before the
    /// rows are made, as the highlighted one's pull request is a Tab stop.
    pub(super) fn follow_keyboard(&mut self, window: &Window) {
        if self.cursor.follow_keyboard(None, window) {
            if self.cursor.at().is_none() {
                self.cursor.go_to(0, &self.walked);
            }
            self.reveal_highlight();
        }
    }

    /// The keyboard walks `rows` now. A filter and the board show the
    /// finished ones without the header that folds them.
    pub(super) fn follow_rows(&mut self, rows: &Rows) {
        let folds = self.kind != Kind::Lead || !(self.filters.active() || self.board);
        let open = [
            &rows.needs_you,
            &rows.workstreams,
            &rows.in_progress,
            &rows.leads,
        ];
        let header = (folds && rows.finished_count > 0).then_some(RowId::Finished);
        let finished = (!folds || self.finished.is_open()).then_some(&rows.finished);
        let ids = |items: &Vec<Item>| -> Vec<RowId> {
            let rows = items.iter().filter_map(|item| item.row.as_ref());
            rows.map(|(id, _)| id.clone()).collect()
        };
        self.walked = open
            .into_iter()
            .flat_map(ids)
            .chain(header)
            .chain(finished.into_iter().flat_map(ids))
            .collect();
        self.cursor.follow(&self.walked);
    }

    /// Scrolls the highlighted row into view.
    fn reveal_highlight(&self) {
        if let Some(at) = self.cursor.at() {
            self.scroll.reveal(at);
        }
    }

    /// Does what `key`, pressed in the list, asks. The highlight stays on a
    /// row that opens, for when the user comes back.
    pub(super) fn row_key(&mut self, key: RowKey, _: &mut Window, cx: &mut Context<'_, Self>) {
        match key {
            RowKey::Previous => {
                self.cursor.previous(&self.walked);
                self.reveal_highlight();
            }
            RowKey::Next => {
                self.cursor.next(&self.walked);
                self.reveal_highlight();
            }
            RowKey::Open => match self.cursor.at().cloned() {
                Some(RowId::Ask(id, _) | RowId::Session(id)) => self.open_session(&id, cx),
                Some(RowId::Finished) => self.finished.toggle(),
                None => {}
            },
            // The rows have none.
            RowKey::Menu => {}
            // The panel knows where to.
            RowKey::Leave => cx.propagate(),
        }
        cx.notify();
    }
}
