//! The list from the keyboard: which rows it walks, and what each key does
//! at one.

use gpui_kit::{App, Context, EntityId, ScrollStrategy, Window};

use super::{SidebarEvent, SidebarView};
use crate::machines::SessionKey;
use crate::row_keys::RowKey;
use crate::session_list::{shelf::Shelf, Fold, Item, Section};

/// What the keyboard can be at in the list: every row that does something.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RowId {
    /// A draft, by the app's own ID for it.
    Draft(u64),
    Session(SessionKey),
    /// The header that folds a section.
    Section(Section),
    /// A shelf's header.
    Shelf(Shelf),
    /// Show more, under a shelf.
    More(Shelf),
}

impl SidebarView {
    /// What the keyboard can be at of `item`: not a header with nothing to
    /// fold, as every one is while a search holds them open, nor a session
    /// only another machine's daemon lists, which can't open.
    fn row_id(&self, item: Item) -> Option<RowId> {
        let folds = |fold| fold != Fold::Showing;
        match item {
            Item::Draft(ix) => Some(RowId::Draft(self.list.draft_at(ix).id)),
            Item::Session(ix) | Item::Shelved(ix) | Item::Lead(ix) => {
                let row = self.list.row_at(ix);
                (!row.only_heard()).then(|| RowId::Session(row.id.clone()))
            }
            Item::Section(line) => folds(line.fold).then_some(RowId::Section(line.section)),
            Item::Header(which) => {
                folds(self.list.shelf_fold(which)).then_some(RowId::Shelf(which))
            }
            Item::More(which) => Some(RowId::More(which)),
            Item::Gap => None,
        }
    }

    pub(super) fn row_ids(&self) -> Vec<RowId> {
        let items = self.list.items().iter();
        items.filter_map(|&item| self.row_id(item)).collect()
    }

    /// The row drawn as open.
    fn active_row(&self) -> Option<RowId> {
        let items = self.list.items().iter();
        let active = items.copied().find(|&item| match item {
            Item::Draft(ix) => self.is_draft_active(EntityId::from(self.list.draft_at(ix).id)),
            Item::Session(ix) | Item::Shelved(ix) | Item::Lead(ix) => {
                self.list.represents_on_screen(self.list.row_at(ix))
            }
            _ => false,
        });
        self.row_id(active?)
    }

    /// Keeps the highlight on its row as the list changes. A search
    /// highlights its first match.
    pub(super) fn follow_rows(&mut self) {
        let searching = !self.list.query().is_empty();
        if self.cursor.at().is_none() && !searching {
            return;
        }
        let rows = self.row_ids();
        if self.cursor.at().is_some() {
            self.cursor.follow(&rows);
        } else if let Some(first) = rows
            .iter()
            .position(|row| matches!(row, RowId::Draft(_) | RowId::Session(_)))
        {
            self.cursor.go_to(first, &rows);
        }
    }

    /// Forgets the highlighted row, so the next walk starts over, as when
    /// the user opened one or left.
    pub(crate) fn restart_cursor(&mut self, cx: &mut Context<'_, Self>) {
        self.cursor.clear();
        self.follow_rows();
        cx.notify();
    }

    /// Shows the highlight while the search or the list has the keyboard.
    /// As either gets it, scrolls to the highlighted row. With none, the
    /// list highlights the open one, else the first.
    pub(super) fn follow_keyboard(&mut self, window: &Window, cx: &App) {
        let search = self.search_focus_handle(cx);
        if !self.cursor.follow_keyboard(Some(&search), window) {
            return;
        }
        if self.cursor.at().is_none() && self.cursor.focus_handle().is_focused(window) {
            let rows = self.row_ids();
            let active = self.active_row();
            let ix = active.and_then(|active| rows.iter().position(|row| *row == active));
            self.cursor.go_to(ix.unwrap_or(0), &rows);
        }
        self.reveal_highlight();
    }

    /// Scrolls the highlighted row into view.
    fn reveal_highlight(&self) {
        let ix = self.cursor.at().and_then(|at| {
            let mut items = self.list.items().iter();
            items.position(|&item| self.row_id(item).as_ref() == Some(at))
        });
        if let Some(ix) = ix {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
    }

    /// Does what `key`, pressed in the search or the list, asks.
    pub(super) fn row_key(&mut self, key: RowKey, window: &mut Window, cx: &mut Context<'_, Self>) {
        match key {
            RowKey::Previous => {
                self.cursor.previous(&self.row_ids());
                self.reveal_highlight();
            }
            RowKey::Next => {
                self.cursor.next(&self.row_ids());
                self.reveal_highlight();
            }
            RowKey::Open => self.open_highlighted(cx),
            RowKey::Menu => {
                // Scrolled away with the mouse, the row isn't drawn to open
                // its menu: this press brings it back, the next opens it.
                self.reveal_highlight();
                self.cursor.open_menu(window, cx);
            }
            RowKey::Leave => {
                self.restart_cursor(cx);
                cx.emit(SidebarEvent::Leave);
            }
        }
        cx.notify();
    }

    /// Does what a click on the highlighted row does. The highlight stays
    /// on a row that can't open; the app restarts it once one shows.
    fn open_highlighted(&mut self, cx: &mut Context<'_, Self>) {
        let Some(row) = self.cursor.at().cloned() else {
            return;
        };
        let ix = self.cursor.index().unwrap_or_default();
        self.act_on(&row, cx);
        if matches!(row, RowId::More(_)) {
            // On to the first row it shows, not down with the button.
            self.cursor.go_to(ix, &self.row_ids());
            self.reveal_highlight();
        }
    }

    /// Does what a click on `row` does.
    pub(super) fn act_on(&mut self, row: &RowId, cx: &mut Context<'_, Self>) {
        match row {
            RowId::Draft(id) => cx.emit(SidebarEvent::OpenDraft(EntityId::from(*id))),
            RowId::Session(id) => {
                self.open(id, cx);
            }
            RowId::Section(section) => self.toggle_section(*section, cx),
            RowId::Shelf(which) => self.toggle(*which, cx),
            RowId::More(which) => self.show_more(*which, cx),
        }
    }
}
