//! What [`Live`] draws of the session, over its transcript.

use gpui_kit::{div, App, Context, Entity, IntoElement, ParentElement as _, Styled as _};
use rho_ui_core::session_list::Activity;

use super::{Link, SessionView};
use crate::live::{Doing, Now, State};

/// `session`, drawn as `view`, under its live line and pill. They lie beside
/// it, not in it: GPUI draws all of a view anew when something in it changes,
/// so a tick in it would draw the transcript.
pub(crate) fn under_live(
    view: impl IntoElement,
    session: &Entity<SessionView>,
    cx: &App,
) -> gpui_kit::Div {
    div()
        .relative()
        .child(view)
        .child(session.read(cx).live.clone())
}

impl SessionView {
    pub(crate) fn live_state(&self, cx: &App) -> State {
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        let now = match self.activity() {
            _ if entries.is_empty() || self.link != Link::Following => None,
            Activity::Working(_) | Activity::Queued(_) => Some(
                (self.session.delay()).map_or_else(|| Now::Working(Doing::of(entries)), Now::Held),
            ),
            // A subagent's asks where its starter or the person answers.
            Activity::Waiting(_) | Activity::Asking if self.card.is_none() => Some(Now::Asking),
            // Its card stands over the composer, where what runs in the
            // background is listed too.
            _ => None,
        };
        State {
            now,
            since: self.busy_since,
            ended_above: self.ended_above,
            scrolled_up: self.transcript.scroller().read(cx).is_scrolled_up(),
            foot: self.transcript.foot(),
        }
    }

    pub(crate) fn jump_to_latest(&mut self, cx: &mut Context<'_, Self>) {
        self.transcript.jump_to_end(cx);
        cx.notify();
    }
}
