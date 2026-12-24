//! What becomes of a session's view that the app drops, as one of many
//! open: whether it can go at all, and where it was, for the view made in
//! its place ([`crate::app`]).

use std::collections::HashMap;

use gpui_kit::{App, Context, Window};

use super::{Pace, SessionView};
use crate::{machines::SessionKey, surface_view, transcript::Viewport};

/// Where the user left a session whose view went.
pub(crate) struct LeftAt {
    /// What they opened and answered in its surfaces.
    surfaces: surface_view::Left,
    /// Where its transcript was scrolled.
    viewport: Viewport,
    /// How large the pictures in it were, so they come back in the room
    /// they had.
    pictures: HashMap<String, (u32, u32)>,
    /// The session it was opened from, for Back.
    opened_from: Option<SessionKey>,
}

impl LeftAt {
    pub(crate) fn opened_from(&self) -> Option<&SessionKey> {
        self.opened_from.as_ref()
    }
}

impl SessionView {
    /// Whether the view can go with nothing lost that the user made or
    /// waits for: the app let the session go, or nothing is left to follow
    /// in it, and here is no message, sent or not, no question open, no
    /// form filled in, no key or directory typed, no change or move on its
    /// way, no error to read and no Undo to take. A side chat goes with its
    /// tab alone.
    pub(crate) fn can_drop(&self, cx: &App) -> bool {
        let followed = self.follows_again();
        !self.is_side()
            && (!followed || self.pace == Pace::LetGo && self.can_let_go())
            && self.composer.read(cx).is_empty(cx)
            && self.outgoing.is_none()
            && self.in_flight.is_empty()
            && self.opening.is_none()
            && self.session.held().is_none()
            && self.session.inputs().is_empty()
            && !self.surfaces.is_filled_in(cx)
            && !(self.sign_in.as_ref()).is_some_and(|slot| slot.has_key(cx))
            && self.added_dirs.read(cx).is_untouched(cx)
            && !self.settings.read(cx).changing()
            && self.history.is_settled()
            // On its way to where it was left, which it can't say yet.
            && !self.is_seeking()
            && self.error.is_none()
    }

    /// Where the user leaves the view, for the next one: where the one
    /// before it was left, if its rows never came.
    pub(crate) fn left_at(&mut self, cx: &App) -> LeftAt {
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        let viewport = (self.history.left.take())
            .unwrap_or_else(|| self.transcript.lasting_viewport(entries, cx));
        LeftAt {
            surfaces: self.surfaces.leave(cx),
            viewport,
            pictures: self.transcript.pictures().read(cx).sizes(),
            opened_from: self.opened_from.clone(),
        }
    }

    /// Goes back to where the view before this one was left, once the
    /// session's rows are there.
    pub(crate) fn take_up(&mut self, left: LeftAt, cx: &mut Context<'_, Self>) {
        let LeftAt {
            surfaces,
            viewport,
            pictures,
            opened_from,
        } = left;
        self.surfaces.take_up(surfaces);
        self.transcript
            .pictures()
            .update(cx, |shown, _| shown.expect(pictures));
        self.set_opened_from(opened_from, cx);
        self.history.left = Some(viewport);
    }

    /// Scrolls to where the user left the session, now that its rows are
    /// there, unless a search opened it at a match.
    pub(super) fn take_place(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(viewport) = self.history.left.take() else {
            return;
        };
        if self.pending_find.is_none() {
            self.land_at(viewport, window, cx);
        }
    }
}
