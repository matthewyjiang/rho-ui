//! The list or the board from the keyboard: which rows it walks, in the
//! order they show, and what each key does at one.

use gpui_kit::{App, Context, Focusable as _, SharedString, Window};

use rho_ui_core::InputId;

use super::{part_id, AgentsPart, AgentsSurface, Item, Stage};
use crate::machines::SessionKey;
use crate::row_keys::RowKey;

/// What the keyboard can be at.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum RowId {
    /// A session's request that waits on the person.
    Ask(SessionKey, InputId),
    /// A session, as a row, or the title of a card it is in.
    Session(SessionKey),
    /// The title of a workstream's card in a column its own session isn't
    /// in: it can have one in each.
    Title(SessionKey, Stage),
    /// The header that folds the finished part.
    Finished,
}

impl RowId {
    /// The session it opens, if it opens one.
    pub(super) fn session(&self) -> Option<&SessionKey> {
        match self {
            Self::Ask(id, _) | Self::Session(id) | Self::Title(id, _) => Some(id),
            Self::Finished => None,
        }
    }

    pub(super) fn element_id(&self) -> SharedString {
        match self {
            Self::Ask(id, ask) => format!("agents-row-{id}-ask-{ask}").into(),
            Self::Session(id) => format!("agents-row-{id}").into(),
            Self::Title(id, stage) => {
                format!("agents-row-{id}-{}", part_id((*stage).into())).into()
            }
            Self::Finished => "agents-row-finished".into(),
        }
    }
}

impl AgentsSurface {
    /// Shows the highlight while the list has the keyboard, on its first row
    /// if on none yet, and as the list gets it, scrolls to it. Before the
    /// rows are made, as the highlighted one's pull request is a Tab stop.
    pub(super) fn follow_keyboard(&mut self, window: &Window, cx: &App) {
        let search = self
            .search
            .as_ref()
            .map(|search| search.input.read(cx).focus_handle(cx));
        if self.cursor.follow_keyboard(search.as_ref(), window) {
            if self.cursor.at().is_none() && self.cursor.focus_handle().is_focused(window) {
                self.cursor.go_to(0, &self.walked);
            }
            self.reveal_highlight();
        }
    }

    /// The keyboard walks `parts` now, the finished one under `fold`, its
    /// header, if it folds.
    pub(super) fn follow_rows(&mut self, parts: &[(AgentsPart, Vec<Item>)], fold: Option<&Item>) {
        self.walked.clear();
        for (part, items) in parts {
            let header = fold.filter(|_| *part == AgentsPart::Finished);
            let folded = header.is_some() && !self.finished.is_open();
            let items = items.iter().filter(|_| !folded);
            let rows = header.into_iter().chain(items);
            let rows = rows.filter_map(|item| item.row.as_ref());
            self.walked.extend(rows.map(|(id, _)| id.clone()));
        }
        self.follow_matches();
    }

    pub(super) fn follow_matches(&mut self) {
        if self.cursor.at().is_none() && !self.query().is_empty() {
            self.cursor.go_to(0, &self.walked);
        } else {
            self.cursor.follow(&self.walked);
        }
    }

    /// Scrolls the highlighted row into view.
    fn reveal_highlight(&self) {
        if let Some(at) = self.cursor.at() {
            self.scroll.reveal(at);
        }
    }

    /// Does what `key`, pressed in the list, asks. The highlight stays on a
    /// row that opens, for when the user comes back.
    pub(super) fn row_key(&mut self, key: RowKey, window: &mut Window, cx: &mut Context<'_, Self>) {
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
                Some(RowId::Ask(id, _) | RowId::Session(id) | RowId::Title(id, _)) => {
                    self.open_session(&id, cx);
                }
                Some(RowId::Finished) => self.finished.toggle(),
                None => {}
            },
            // The rows have none.
            RowKey::Menu => {}
            // The panel knows where to.
            RowKey::Leave => {
                if !self.clear_search(window, cx) {
                    cx.propagate();
                }
            }
        }
        cx.notify();
    }
}
