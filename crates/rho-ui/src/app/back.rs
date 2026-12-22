//! Going back up from a session to the one above it
//! ([`crate::session_view::SessionView::back`]).

use gpui_kit::{App, Context, Entity, SharedString, Window};
use rho_ui_core::SessionId;

use super::{Pane, RhoApp};
use crate::{machines::SessionKey, session_list::Row, session_view::SessionView};

impl RhoApp {
    /// Opens session `id`, as the user asked with `open`, and notes the
    /// session on screen until then as the one it was opened from.
    pub(super) fn open_from_screen(
        &mut self,
        id: &SessionKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
        open: impl FnOnce(&mut Self, &mut Window, &mut Context<'_, Self>),
    ) {
        let from = match &self.pane {
            Pane::Session(view) if self.limits.is_none() => Some(view.read(cx).key()),
            Pane::Session(_) | Pane::Draft(_) | Pane::Empty => None,
        };
        open(self, window, cx);
        // Opened again while on screen, it was still opened from where it was.
        if from.as_ref() == Some(id) {
            return;
        }
        if let Some(view) = self.opened(id).map(|open| open.view.clone()) {
            view.update(cx, |view, cx| view.set_opened_from(from, cx));
        }
    }

    /// Opens subagent `session` of `parent`, as its card there asks.
    pub(super) fn open_own_subagent(
        &mut self,
        parent: &Entity<SessionView>,
        session: &SessionId,
        title: SharedString,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let id = SessionKey::new(parent.read(cx).key().machine, session.clone());
        self.open_from_screen(&id, window, cx, |this, window, cx| {
            this.open_subagent(parent, session.clone(), title, window, cx);
        });
    }

    /// Whether the session on screen has one above it to go back to.
    pub(super) fn has_back(&self, cx: &App) -> bool {
        self.limits.is_none()
            && matches!(&self.pane, Pane::Session(view) if view.read(cx).back(cx).is_some())
    }

    /// Shows the session above the one on screen, as its row would. That
    /// isn't opening it, so where it was opened from stands, and going back
    /// again goes on up.
    pub(super) fn go_back(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Pane::Session(view) = &self.pane else {
            return;
        };
        let Some(back) = view.read(cx).back(cx) else {
            return;
        };
        let row = self.sidebar.read(cx).row(&back.to);
        if row.is_some_and(Row::listed) {
            self.open_listed(&back.to, window, cx);
        } else if let Some(view) = self.opened(&back.to).map(|open| open.view.clone()) {
            // A subagent's parent the list doesn't hold.
            self.show(Pane::Session(view), window, cx);
        }
    }
}
