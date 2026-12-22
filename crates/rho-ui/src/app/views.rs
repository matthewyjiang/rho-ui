//! Which open sessions keep their view. Each view holds its whole
//! transcript, laid out, so the app keeps those of the sessions shown last,
//! [`KEPT`] of them, and of any other that holds what can't be had again
//! ([`SessionView::can_drop`]), such as a message not sent. The rest go,
//! and are made again from the daemon when shown, scrolled as they were
//! left.

use std::collections::HashMap;

use gpui_kit::{App, Context, Entity};

use super::{OpenSession, RhoApp};
use crate::{
    machines::SessionKey,
    session_view::{LeftAt, SessionView},
};

/// How many sessions off screen keep their view though it could go. In the
/// web page, whose memory ends at 4 GB, a view took 6 MB, of one line of
/// text or of 30 turns of tool calls alike, and one of 500 turns 12 MB; so
/// these take about 60 MB. Making a view again took 1 to 2.4 s over a
/// 3 Mbit/s, 150 ms link, and these spare it.
pub(crate) const KEPT: usize = 10;

/// What the app remembers of the views it keeps and of those it dropped.
#[derive(Default)]
pub(super) struct Views {
    /// [`OpenSession::last_shown`] of the one shown last.
    last_shown: u64,
    /// Where those whose view went were left.
    left: HashMap<SessionKey, LeftAt>,
}

impl Views {
    /// Session `id` was deleted.
    pub(super) fn forget(&mut self, id: &SessionKey) {
        self.left.remove(id);
    }

    /// Where session `id` was opened from, if its view went since.
    pub(super) fn opened_from(&self, id: &SessionKey) -> Option<&SessionKey> {
        self.left.get(id)?.opened_from()
    }
}

impl RhoApp {
    /// Drops the views shown longest ago of those that can go, past
    /// [`KEPT`]; `on_screen` is the one that shows.
    pub(super) fn drop_views(
        &mut self,
        on_screen: Option<&Entity<SessionView>>,
        cx: &mut Context<'_, Self>,
    ) {
        let shown = self
            .sessions
            .iter_mut()
            .find(|open| Some(&open.view) == on_screen);
        if let Some(open) = shown {
            self.views.last_shown += 1;
            open.last_shown = self.views.last_shown;
        }
        let mut spare: Vec<&OpenSession> = self
            .sessions
            .iter()
            .filter(|open| Some(&open.view) != on_screen && self.can_drop(open, cx))
            .collect();
        if spare.len() <= KEPT {
            return;
        }
        spare.sort_by_key(|open| open.last_shown);
        spare.truncate(spare.len() - KEPT);
        let gone: Vec<Entity<SessionView>> = spare.iter().map(|open| open.view.clone()).collect();
        // With the last of them open: one that just went empty is still kept
        // on disk, and would come back with the next view.
        self.save_unsent(cx);
        for view in &gone {
            let id = view.read(cx).key();
            if view.read(cx).is_listed() {
                self.sidebar
                    .update(cx, |sidebar, cx| sidebar.forget_live(&id, cx));
            }
            self.keep_place(id, view, cx);
        }
        self.drop_sessions(|open, _| gone.contains(&open.view), cx);
    }

    /// Whether the view of `open` can go: it holds nothing that would be
    /// lost, its daemon is there to make it again and has heard that nobody
    /// follows it, and no open session is nested in it.
    fn can_drop(&self, open: &OpenSession, cx: &App) -> bool {
        // A session followed again waits for its detach, which goes with
        // it.
        open.let_go.as_ref().is_none_or(gpui_kit::Task::is_ready)
            // Kept to the daemon it was restored from.
            && open.restored_from.is_none()
            && self.ready(&open.id.machine).is_some()
            && open.view.read(cx).can_drop(cx)
            && !self
                .sessions
                .iter()
                .any(|other| other.view.read(cx).parent().as_ref() == Some(&open.view))
    }

    /// Keeps where `view` of session `id`, which goes, is, for the next one.
    pub(super) fn keep_place(
        &mut self,
        id: SessionKey,
        view: &Entity<SessionView>,
        cx: &mut Context<'_, Self>,
    ) {
        let left = view.update(cx, |view, cx| view.left_at(cx));
        self.views.left.insert(id, left);
    }

    /// Takes `view`, made for session `id`, back to where the one before it
    /// was left.
    pub(super) fn take_up(
        &mut self,
        id: &SessionKey,
        view: &Entity<SessionView>,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(left) = self.views.left.remove(id) {
            view.update(cx, |view, cx| view.take_up(left, cx));
        }
    }
}

#[cfg(test)]
impl RhoApp {
    /// The sessions that have a view, for UI tests.
    pub(crate) fn viewed(&self) -> Vec<&SessionKey> {
        self.sessions.iter().map(|open| &open.id).collect()
    }
}
