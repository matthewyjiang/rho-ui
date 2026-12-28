//! The list from the keyboard: which rows it walks, and what each key does
//! at one.

use std::time::Duration;

use gpui_kit::{App, Context, EntityId, ScrollStrategy, Task, Window};

use super::{SidebarEvent, SidebarView};
use crate::machines::SessionKey;
use crate::row_keys::RowKey;
use crate::session_list::{Fold, Item, Part, Section};

/// How long the pointer or the keyboard is at a row before its card shows,
/// so that going through the list shows none: Kit's own wait for a card
/// under the pointer.
pub(super) const CARD_DELAY: Duration = Duration::from_millis(600);

/// The card of the row an arrow brought the highlight to.
#[derive(Default)]
pub(super) enum KeyCard {
    #[default]
    None,
    /// It shows once the task ends.
    Soon(#[expect(dead_code, reason = "dropped to call the wait off")] Task<()>),
    /// It shows while the highlight is on this row.
    Shown(RowId),
}

/// What the keyboard can be at in the list: every row that does something.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RowId {
    /// A draft, by the app's own ID for it.
    Draft(u64),
    Session(SessionKey),
    /// The header that folds a section.
    Section(Section),
    /// A part's header.
    Part(Part),
    /// Show more, under a part.
    More(Part),
}

impl SidebarView {
    /// `item`'s row, but for a header with nothing to fold, as every one is
    /// while a search holds them open.
    pub(super) fn row_id(&self, item: Item) -> Option<RowId> {
        let folds = |fold| fold != Fold::Showing;
        match item {
            Item::Draft(ix) => Some(RowId::Draft(self.list.draft_at(ix).id)),
            Item::Session(ix) | Item::Shelved(ix) | Item::Lead(ix) => {
                Some(RowId::Session(self.list.row_at(ix).id.clone()))
            }
            Item::Section(line) => folds(line.fold).then_some(RowId::Section(line.section)),
            Item::Header(which) => folds(self.list.shelf_fold(which)).then_some(RowId::Part(which)),
            Item::More(which) => Some(RowId::More(which)),
            Item::Gap => None,
        }
    }

    /// The rows the keyboard walks: not a session only another machine's
    /// daemon lists, which can't open.
    pub(super) fn row_ids(&self) -> Vec<RowId> {
        let opens = |item: &&Item| match **item {
            Item::Session(ix) | Item::Shelved(ix) | Item::Lead(ix) => {
                !self.list.row_at(ix).only_heard()
            }
            _ => true,
        };
        let items = self.list.items().iter().filter(opens);
        items.filter_map(|&item| self.row_id(item)).collect()
    }

    /// Whether the list has `row`, on screen or scrolled out.
    pub(super) fn has_row(&self, row: &RowId) -> bool {
        let mut items = self.list.items().iter();
        items.any(|&item| self.row_id(item).as_ref() == Some(row))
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
        self.key_card = KeyCard::None;
        self.cursor.clear();
        self.follow_rows();
        cx.notify();
    }

    /// Gives the search the keyboard, for a shortcut, and scrolls to the
    /// highlighted row, which Enter opens. [`Self::follow_keyboard`] doesn't:
    /// GPUI doesn't count a key held with Ctrl or Cmd as keyboard input.
    pub(crate) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        window.focus(&self.search_focus_handle(cx), cx);
        self.reveal_highlight();
        cx.notify();
    }

    /// Shows the highlight while the search or the list has the keyboard.
    /// As either gets it, scrolls to the highlighted row. With none, the
    /// list highlights the open one, else the first.
    pub(super) fn follow_keyboard(&mut self, window: &Window, cx: &App) {
        let search = self.search_focus_handle(cx);
        let took = self.cursor.follow_keyboard(Some(&search), window);
        if !self.cursor.has_keyboard() {
            self.key_card = KeyCard::None;
        }
        if !took {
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
        if let Some(at) = self.cursor.at() {
            self.reveal(at);
        }
    }

    /// Scrolls `row` into view, and returns which item it is, if listed.
    pub(super) fn reveal(&self, row: &RowId) -> Option<usize> {
        let mut items = self.list.items().iter();
        let ix = items.position(|&item| self.row_id(item).as_ref() == Some(row))?;
        self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        Some(ix)
    }

    /// Does what `key`, pressed in the search or the list, asks.
    pub(super) fn row_key(&mut self, key: RowKey, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.key_card = KeyCard::None;
        match key {
            RowKey::Previous => {
                self.cursor.previous(&self.row_ids());
                self.stopped(cx);
            }
            RowKey::Next => {
                self.cursor.next(&self.row_ids());
                self.stopped(cx);
            }
            RowKey::Open => self.open_highlighted(cx),
            RowKey::Menu => {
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

    /// An arrow brought the highlight to a row, whose card, if it has one,
    /// shows after a while.
    fn stopped(&mut self, cx: &Context<'_, Self>) {
        self.reveal_highlight();
        let Some(row @ (RowId::Draft(_) | RowId::Session(_))) = self.cursor.at().cloned() else {
            return;
        };
        self.key_card = KeyCard::Soon(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CARD_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                this.key_card = KeyCard::Shown(row);
                cx.notify();
            });
        }));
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
        self.clicked = Some(row.clone());
        match row {
            RowId::Draft(id) => cx.emit(SidebarEvent::OpenDraft(EntityId::from(*id))),
            RowId::Session(id) => {
                self.open(id, cx);
            }
            RowId::Section(section) => self.toggle_section(*section, cx),
            RowId::Part(which) => self.toggle(*which, cx),
            RowId::More(which) => self.show_more(*which, cx),
        }
    }
}
