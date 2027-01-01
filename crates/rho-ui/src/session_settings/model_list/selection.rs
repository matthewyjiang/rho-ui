//! Keyboard selection and install-button focus when the picker gets a new catalog.

use gpui_kit::component::{list::ListState, IndexPath};
use gpui_kit::{App, Entity, ScrollStrategy, Window};

use super::{Catalog, ModelList, Row};

impl ModelList {
    fn find_row(&self, matches: impl Fn(&Row) -> bool) -> Option<IndexPath> {
        self.shown.iter().enumerate().find_map(|(section, rows)| {
            let row = rows.iter().position(&matches)?;
            Some(IndexPath::default().section(section).row(row))
        })
    }

    fn install_row(&self) -> Option<IndexPath> {
        self.find_row(|row| matches!(row, Row::Install(_)))
    }

    fn checked_row(&self) -> Option<IndexPath> {
        self.find_row(|row| self.catalog.is_checked(row))
    }

    /// Keep a known choice across a late runtime list, not across a change
    /// of target or active model. Never transfer Enter to a replacement row.
    fn highlight(&self, ix: IndexPath, next: &Catalog) -> Option<Row> {
        if self.catalog.current != next.current
            || self.catalog.queued != next.queued
            || self.catalog.own_runtime != next.own_runtime
            || self.catalog.target != next.target
            || self.catalog.runtimes == next.runtimes
        {
            return None;
        }
        let row = self.row(ix)?;
        match row {
            Row::Model { pick: Some(_), .. }
            | Row::Default { .. }
            | Row::Heading(..)
            | Row::Provider(..) => Some(row.clone()),
            Row::OtherAgents
            | Row::Model { pick: None, .. }
            | Row::Install(_)
            | Row::Reason(..)
            | Row::SignIn(..) => None,
        }
    }
}

/// Lists `catalog` in place of the picker's, if it differs, searched again
/// for what was typed. Keep the highlighted row across runtime updates;
/// otherwise return the keyboard to the choice in effect. A search
/// that leaves that choice out keeps its own first match. A row that
/// installs keeps the keyboard while it shows, and never leaves it on the
/// model that takes its place; from its buttons, the search takes it.
pub(in crate::session_settings) fn set_catalog(
    list: &Entity<ListState<ModelList>>,
    catalog: Catalog,
    window: &mut Window,
    cx: &mut App,
) {
    let shown = list.read(cx);
    let old = shown.delegate();
    if old.catalog == catalog {
        return;
    }
    let before = old.install_row();
    let selected = before.is_some() && shown.selected_index() == before;
    let on_button = old.install_focused(window, cx);
    let highlighted = shown
        .selected_index()
        .and_then(|ix| old.highlight(ix, &catalog));
    list.update(cx, |list, cx| {
        let delegate = list.delegate_mut();
        delegate.sections = catalog.sections();
        delegate.catalog = catalog;
        delegate.show(window, cx);
    });
    if selected || on_button {
        let Some(row) = list.read(cx).delegate().install_row() else {
            select_checked(list, window, cx);
            if on_button {
                list.update(cx, |list, cx| list.focus(window, cx));
            }
            return;
        };
        list.update(cx, |list, cx| {
            if on_button {
                list.delegate().keep_install_focus(window, cx);
            }
            // Why it failed goes in over the row, and may push it out.
            if before != Some(row) {
                list.scroll_to_item(row, ScrollStrategy::Nearest, window, cx);
            }
            if selected {
                list.set_selected_index(Some(row), window, cx);
                cx.notify();
            }
        });
        if selected {
            return;
        }
    }
    let delegate = list.read(cx).delegate();
    if let Some(row) = highlighted
        .as_ref()
        .and_then(|old| delegate.find_row(|row| row == old))
    {
        list.update(cx, |list, cx| {
            list.set_selected_index(Some(row), window, cx);
            cx.notify();
        });
    } else if delegate.query.is_empty() || delegate.checked_row().is_some() {
        select_checked(list, window, cx);
    }
}

/// Moves the keyboard selection to the choice in effect, so arrows start
/// from there.
pub(in crate::session_settings) fn select_checked(
    list: &Entity<ListState<ModelList>>,
    window: &mut Window,
    cx: &mut App,
) {
    list.update(cx, |list, cx| {
        let row = list.delegate().checked_row();
        list.set_selected_index(row, window, cx);
        cx.notify();
    });
}
