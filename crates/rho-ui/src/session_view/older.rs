//! Older history in a session view. A session opens at its newest turns
//! ([`rho_ui_core::Daemon::attach`] asks for a window), and loads a page
//! of the turns before them as the user nears the top of what is loaded.
//! What needs a message that isn't loaded yet pages back until it is: find
//! searches the whole session, a search across sessions jumps to its
//! match, a cancelled edit lands where the user was, and the turn rail and
//! its commands go to a turn.

use gpui_kit::component::{notification::Notification, WindowExt as _};
use gpui_kit::{Context, ListOffset, SharedString, Window};
use rho_ui_core::{Earlier, Entry, HistoryError, HistoryPage};

use super::{Loading, PendingFind, SessionView};
use crate::transcript::{Older, Reader, Viewport};

/// What a session view knows of its pages of older history.
#[derive(Default)]
pub(super) struct Paging {
    fetch: Fetch,
    /// What waits for older history: pages come one after another until
    /// it is in.
    seek: Option<Seek>,
}

/// Where the next page of older history stands.
#[derive(Default)]
enum Fetch {
    /// One may be asked for.
    #[default]
    Idle,
    /// One is on its way.
    Fetching,
    /// The last failed: none is asked for until Retry, or the session
    /// replays anew.
    Failed,
    /// The conversation no longer holds the entry the last ended at, as
    /// after a rewind: none is asked for through it, and the session
    /// replays anew.
    Moved(Earlier),
}

/// Find's line while it pages in older history.
pub(super) enum Progress {
    /// How far back it reached.
    Searching(SharedString),
    /// Where a page failed, with Retry.
    Failed(SharedString),
}

/// What waits for older history.
enum Seek {
    /// Find's query, which may match anywhere: every page.
    Find,
    /// A search's match ([`SessionView::find_at`]), until its message is
    /// loaded. The transcript waits at the top of what is loaded: once the
    /// user scrolls from there, the jump is off.
    Hit(PendingFind),
    /// Where a cancelled edit lands ([`SessionView::land_history`]), until
    /// its row is loaded, waiting at the top as a hit does.
    Land(Viewport),
    /// The turn the transcript goes to ([`Transcript::seeks`]), until
    /// its prompt is loaded or the transcript calls it off. What the user
    /// reads stays meanwhile. Each page that came was twice as large as the
    /// one before.
    ///
    /// [`Transcript::seeks`]: crate::transcript::Transcript::seeks
    Turn { pages: u32 },
}

/// How much more than a usual page the first one on the way to a turn holds,
/// in doublings.
const FIRST_DOUBLINGS: u32 = 2;

impl Seek {
    /// Whether it holds the transcript at the top until it jumps.
    fn jumps(&self) -> bool {
        matches!(self, Self::Hit(_) | Self::Land(_))
    }
}

impl SessionView {
    /// Shows above the first row whether older history is left, once the
    /// rows are built.
    pub(super) fn sync_older(&mut self, cx: &mut Context<'_, Self>) {
        if !matches!(self.loading, Loading::Ready) {
            return;
        }
        let older = match (self.session.earlier(), &self.paging.fetch) {
            (None, _) => Older::None,
            (Some(_), Fetch::Failed) => Older::Failed,
            (Some(_), _) => Older::Left,
        };
        self.transcript.set_older(older, self.session.entries(), cx);
    }

    /// The session replayed anew, as after a reconnect or a rewind: a
    /// page that failed or moved is asked for again through what it shows
    /// now, and a cancelled edit lands.
    pub(super) fn older_replayed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !matches!(self.paging.fetch, Fetch::Fetching) {
            self.paging.fetch = Fetch::Idle;
        }
        self.sync_older(cx);
        self.land_history(window, cx);
    }

    /// Asks for the next page of older history while something waits for
    /// it.
    fn page_older(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.paging.seek.is_some() {
            self.fetch_older(window, cx);
        }
    }

    /// Asks for the next page of older history, unless one is on its way,
    /// the last failed or moved, or the session can't take one now.
    pub(super) fn fetch_older(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let live = matches!(self.loading, Loading::Ready) && !self.session.is_replaying();
        let Some(through) = self.session.earlier().filter(|_| live).cloned() else {
            return;
        };
        match &self.paging.fetch {
            Fetch::Fetching | Fetch::Failed => return,
            Fetch::Moved(moved) if *moved == through => return,
            Fetch::Idle | Fetch::Moved(_) => {}
        }
        self.paging.fetch = Fetch::Fetching;
        let asked = match self.paging.seek {
            Some(Seek::Turn { pages }) => through.enlarged(FIRST_DOUBLINGS + pages),
            _ => through.clone(),
        };
        let (daemon, id) = (self.daemon.clone(), self.session.id().clone());
        cx.spawn_in(window, async move |this, cx| {
            let page = daemon.history(&id, &asked).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.older_arrived(through, page, window, cx);
            });
        })
        .detach();
    }

    /// Puts the page through `through` before the rows, keeping the one
    /// being read in place, then does what waited for it, and pages on.
    fn older_arrived(
        &mut self,
        through: Earlier,
        page: Result<HistoryPage, HistoryError>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // The scroller doesn't tell of every scroll, so ask where it is
        // before the page moves it.
        self.older_scrolled(cx);
        self.paging.fetch = match page {
            // A page the session can't take, as after a reset, is asked
            // for again through what it shows now.
            Ok(page) => {
                if let Some(added) = self.session.prepend_history(page) {
                    let reader = if self.is_seeking() {
                        Reader::Waiting
                    } else {
                        Reader::Here
                    };
                    self.transcript
                        .prepend(added, self.session.entries(), reader, cx);
                    for ix in self.session.take_joined() {
                        self.transcript.changed(self.session.entries(), ix, cx);
                    }
                    if let Some(messages) = &mut self.messages {
                        messages.entries_moved(added);
                    }
                    self.sync_marks(super::Feed::Replay, cx);
                    self.sync_messages(cx);
                    self.surfaces.sync(&mut self.session, None, window, cx);
                    // Who wrote the page's messages, for what they offer.
                    self.show_marks(cx);
                }
                Fetch::Idle
            }
            // A page the session no longer needs, as one asked for over a
            // connection that dropped since, failed nothing.
            Err(_) if self.session.earlier() != Some(&through) => Fetch::Idle,
            // The replay that follows a rewind brings what is older now.
            Err(HistoryError::Moved) => Fetch::Moved(through),
            Err(HistoryError::Daemon(_)) => Fetch::Failed,
        };
        if matches!(self.paging.fetch, Fetch::Failed) {
            if self.transcript.seeks() {
                // What says so is at the top of the chat, out of sight.
                let failed = Notification::error("Couldn't load older messages");
                window.push_notification(failed, cx);
            }
            self.give_up_turn();
        }
        self.sync_older(cx);
        self.seek_older(window, cx);
        cx.notify();
    }

    /// The older-history row's Retry: pages again.
    pub(super) fn retry_older(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.paging.fetch = Fetch::Idle;
        self.sync_older(cx);
        self.fetch_older(window, cx);
        cx.notify();
    }

    /// Does what waited for older history, if it is in now, and pages on
    /// while it waits.
    fn seek_older(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let whole = self.session.earlier().is_none();
        self.paging.seek = match self.paging.seek.take() {
            Some(Seek::Find) => (!whole).then_some(Seek::Find),
            Some(Seek::Hit(pending)) => {
                let loaded = pending
                    .at
                    .as_ref()
                    .is_some_and(|at| self.session.entry_at(at).is_some());
                if loaded || whole {
                    self.pending_find = Some(pending);
                    self.find_pending(window, cx);
                    self.find_wants_history(cx).then_some(Seek::Find)
                } else {
                    self.hold_at_top(cx);
                    Some(Seek::Hit(pending))
                }
            }
            Some(Seek::Land(viewport)) => {
                let entries = self.session.entries();
                if whole || self.transcript.holds(&viewport, entries) {
                    self.transcript.restore_viewport(viewport, entries, cx);
                    self.find_wants_history(cx).then_some(Seek::Find)
                } else {
                    self.hold_at_top(cx);
                    Some(Seek::Land(viewport))
                }
            }
            Some(Seek::Turn { pages }) => {
                self.transcript
                    .land_sought(self.session.entries(), &self.surfaces, cx);
                if whole {
                    self.give_up_turn();
                }
                if self.transcript.seeks() {
                    Some(Seek::Turn { pages: pages + 1 })
                } else {
                    self.find_wants_history(cx).then_some(Seek::Find)
                }
            }
            None => None,
        };
        self.page_older(window, cx);
    }

    /// Pages back until the prompt of the turn the transcript goes to is
    /// loaded, if it isn't.
    pub(super) fn seek_turn(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.transcript.seeks() {
            return;
        }
        if self.session.earlier().is_none() {
            self.give_up_turn();
            return;
        }
        self.paging.seek = Some(Seek::Turn { pages: 0 });
        if matches!(self.paging.fetch, Fetch::Failed) {
            self.paging.fetch = Fetch::Idle;
            self.sync_older(cx);
        }
        self.page_older(window, cx);
    }

    /// The turn sought can't be loaded.
    fn give_up_turn(&self) {
        if self.transcript.seeks() {
            self.transcript.call_off_jump();
        }
    }

    /// Whether find has a query, which wants every page, and pages are
    /// left.
    fn find_wants_history(&self, cx: &Context<'_, Self>) -> bool {
        let query = self
            .find
            .as_ref()
            .is_some_and(|bar| !bar.query(cx).is_empty());
        query && self.session.earlier().is_some()
    }

    /// The session caught up: find with a query typed while it loaded
    /// pages in the rest now, and what waits pages on.
    pub(super) fn page_on(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.paging.seek.is_none() && self.find_wants_history(cx) {
            self.paging.seek = Some(Seek::Find);
        }
        self.page_older(window, cx);
    }

    /// Pages back until `pending`'s message is loaded, then finds it,
    /// waiting at the top of what is loaded. Returns it while its message
    /// is loaded, or nothing older is left.
    pub(super) fn seek_hit(
        &mut self,
        pending: PendingFind,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<PendingFind> {
        let unloaded = pending
            .at
            .as_ref()
            .is_some_and(|at| self.session.entry_at(at).is_none());
        if !unloaded || self.session.earlier().is_none() {
            return Some(pending);
        }
        self.paging.seek = Some(Seek::Hit(pending));
        self.hold_at_top(cx);
        self.page_older(window, cx);
        None
    }

    /// Whether older pages are on their way to a place the transcript goes
    /// to, so it isn't where the user left it.
    pub(super) fn is_seeking(&self) -> bool {
        self.paging.seek.as_ref().is_some_and(Seek::jumps)
    }

    /// Pages back until `viewport`'s row is loaded, then lands there,
    /// waiting at the top of what is loaded. Returns it while its row is
    /// loaded, or nothing older is left.
    pub(super) fn seek_landing(
        &mut self,
        viewport: Viewport,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<Viewport> {
        let entries = self.session.entries();
        if self.session.earlier().is_none() || self.transcript.holds(&viewport, entries) {
            return Some(viewport);
        }
        self.paging.seek = Some(Seek::Land(viewport));
        self.hold_at_top(cx);
        self.page_older(window, cx);
        None
    }

    /// The find bar's query changed: with one, find pages in the whole
    /// session; without, it stops. It replaces a search's jump, as the
    /// user's own query replaces the search's, but not an edit's landing
    /// or the way to a turn, after which it goes on.
    pub(super) fn seek_find(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !matches!(self.paging.seek, Some(Seek::Land(_) | Seek::Turn { .. })) {
            self.paging.seek = self.find_wants_history(cx).then_some(Seek::Find);
        }
        self.page_older(window, cx);
    }

    /// Scrolls to the top of what is loaded, where pages arrive, to wait
    /// for a jump.
    fn hold_at_top(&mut self, cx: &mut Context<'_, Self>) {
        self.transcript.scroll_to_top(cx);
    }

    /// The transcript scrolled: away from the top, where a jump waits, the
    /// user took over, and the jump is off.
    pub(super) fn older_scrolled(&mut self, cx: &mut Context<'_, Self>) {
        let top = self.transcript.scroller().read(cx).logical_scroll_top();
        let jumps = self.paging.seek.as_ref().is_some_and(Seek::jumps);
        if jumps && top != ListOffset::default() {
            self.paging.seek = self.find_wants_history(cx).then_some(Seek::Find);
        }
    }

    /// What the find bar says while it pages in older history: how far
    /// back it reached, or that a page failed there.
    pub(super) fn find_progress(&self, cx: &Context<'_, Self>) -> Option<Progress> {
        let paging = match self.paging.seek {
            Some(Seek::Find | Seek::Hit(_)) => true,
            // Find goes on once the turn is there.
            Some(Seek::Turn { .. }) => self.find_wants_history(cx),
            Some(Seek::Land(_)) | None => false,
        };
        if !paging || self.session.earlier().is_none() {
            return None;
        }
        let oldest = self.session.entries().iter().find_map(Entry::arrived);
        let back = oldest.map(|at| crate::time::day(at, chrono::Local::now()));
        Some(match (&self.paging.fetch, back) {
            (Fetch::Failed, Some(day)) => {
                Progress::Failed(format!("Couldn't search messages before {day}").into())
            }
            (Fetch::Failed, None) => Progress::Failed("Couldn't search older messages".into()),
            (_, Some(day)) => {
                Progress::Searching(format!("Searching older messages · back to {day}").into())
            }
            (_, None) => Progress::Searching("Searching older messages".into()),
        })
    }
}

#[cfg(test)]
impl SessionView {
    /// Whether something waits for older history, for UI tests.
    pub(crate) fn seeks_older(&self) -> bool {
        self.paging.seek.is_some()
    }

    /// Lands the next `pages` pages of older history with no frame between
    /// them, for UI tests, and then asks for none itself, as after a failure.
    pub(crate) fn land_pages(
        &mut self,
        pages: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        for _ in 0..pages {
            let through = self.session.earlier().cloned().expect("a page is left");
            let page = self.daemon.history(self.session.id(), &through);
            let page = futures::executor::block_on(page);
            self.older_arrived(through, page, window, cx);
        }
        self.paging.fetch = Fetch::Failed;
        self.sync_older(cx);
    }
}
