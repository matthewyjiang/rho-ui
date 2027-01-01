//! What [`Live`] draws of the session, over its transcript.

use gpui_kit::component::{
    input::{Copy, MovePageDown, MovePageUp, Search},
    notification::Notification,
    WindowExt as _,
};
use gpui_kit::{
    div, App, Context, Div, Entity, InteractiveElement as _, ParentElement as _, StyleRefinement,
    Styled as _, Window,
};
use rho_ui_core::session_list::Activity;

use super::{needs_you::By, SessionView};
use crate::live::{BotActivity, Doing, Now, State};
use crate::right_panel::PanelLayout;
use crate::scroll_keys::ScrollKey;
use crate::settings::Settings;
use crate::transcript::Beside;
use crate::{CycleStreaming, FindInTranscript, GoBack, NextNeedsYou, NextTurn, PreviousTurn};

/// `session`, under its live line and pill, with the session's keys around
/// both. They lie beside its view, not in it: GPUI draws all of a view anew
/// when something in it changes, so a tick in it would draw the transcript.
/// Cached, it isn't drawn for one beside it either.
pub(crate) fn under_live(session: &Entity<SessionView>, window: &Window, cx: &App) -> Div {
    div()
        .relative()
        .key_context("SessionView")
        .on_action(
            window.listener_for(session, |_, _: &CycleStreaming, window, cx| {
                let mode = cx.global_mut::<Settings>().cycle_streaming();
                window.push_notification(
                    Notification::info(format!("Output streaming: {}", mode.label())),
                    cx,
                );
            }),
        )
        // Escape closes what was said with another session first, then calls
        // off a jump, then closes the find bar, then leaves the card, then
        // cancels an untouched edit or stops the turn.
        // An action loses the repeat bit. Let bindings (including the
        // secret card's StopTurn) go first, then take the actual press.
        .on_key_down(window.listener_for(
            session,
            |this, key: &gpui_kit::KeyDownEvent, window, cx| {
                if key.keystroke.key != "escape" || key.keystroke.modifiers.modified() {
                    return;
                }
                cx.stop_propagation();
                if key.is_held {
                    return;
                }
                if this.close_messages(window, cx) {
                    // Over all the others.
                } else if this.transcript.call_off_jump() {
                    cx.notify();
                } else if this.find.is_some() {
                    this.close_find(window, cx);
                } else if this.leave_card(window, cx) {
                    // The card keeps what the user filled in.
                } else if !this.cancel_edit(window, cx) {
                    // An idle side chat leaves the key to the panel it is
                    // in, where that shuts on it.
                    if this.is_side() && !this.is_busy() && PanelLayout::is_over(cx) {
                        cx.propagate();
                        return;
                    }
                    this.stop(super::StopBy::Escape, window, cx);
                }
            },
        ))
        .on_action(
            window.listener_for(session, |this, _: &GoBack, window, cx| {
                if !this.close_messages(window, cx) {
                    cx.propagate();
                }
            }),
        )
        .on_action(
            window.listener_for(session, |this, _: &FindInTranscript, window, cx| {
                this.open_find(window, cx);
            }),
        )
        .on_action(
            window.listener_for(session, |this, _: &PreviousTurn, window, cx| {
                this.step_turn(Beside::Previous, window, cx);
            }),
        )
        .on_action(
            window.listener_for(session, |this, _: &NextTurn, window, cx| {
                this.step_turn(Beside::Next, window, cx);
            }),
        )
        .on_action(
            window.listener_for(session, |this, _: &NextNeedsYou, window, cx| {
                this.go_to_waiting(By::Pointer, window, cx);
            }),
        )
        .on_action(
            window.listener_for(session, |this, key: &ScrollKey, window, cx| {
                this.scroll_key(*key, window, cx);
            }),
        )
        .capture_action(
            window.listener_for(session, |this, _: &MovePageUp, window, cx| {
                this.page_from_composer(ScrollKey::PageUp, window, cx);
            }),
        )
        .capture_action(
            window.listener_for(session, |this, _: &MovePageDown, window, cx| {
                this.page_from_composer(ScrollKey::PageDown, window, cx);
            }),
        )
        // Kit's text fields, such as the composer, take the same keys
        // for their own search, which they pass up when they have none.
        .on_action(
            window.listener_for(session, |this, _: &Search, window, cx| {
                this.open_find(window, cx);
            }),
        )
        // From a text field that had nothing of its own to copy.
        .on_action(window.listener_for(session, |this, _: &Copy, window, cx| {
            if !this.copy_past_view(window, cx) {
                cx.propagate();
            }
        }))
        .child(
            session
                .clone()
                .cached(StyleRefinement::default().size_full()),
        )
        .child(session.read(cx).live.clone())
        .children(session.read(cx).stop.ring().map(|ring| {
            ring.clone()
                .cached(StyleRefinement::default().absolute().size_full())
        }))
}

impl SessionView {
    pub(crate) fn live_state(&self, cx: &App) -> State {
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        // What was said with another session covers the transcript.
        let covered = self.messages.is_some();
        let now = match self.activity() {
            _ if covered || entries.is_empty() || !self.follows_turn() => None,
            Activity::Working(_) | Activity::Queued(_) => Some(match self.bot_session() {
                Some(bot) => Now::Bot(BotActivity {
                    sent: self.composer.read(cx).sent,
                    face: bot.face,
                    typing: self.is_typing(),
                }),
                None => self.session.delay().map_or_else(
                    || Now::Working(Doing::of(self.transcript.running(entries))),
                    Now::Held,
                ),
            }),
            // A subagent's asks where its starter or the person answers.
            Activity::Waiting(_) | Activity::Asking if self.card.is_none() => Some(Now::Asking),
            // Its card stands over the composer, where what runs in the
            // background is listed too, except a bot's.
            _ => None,
        };
        State {
            now,
            since: self.transcript.running_since(),
            ended_above: self.ended_above,
            scrolled_up: !covered && self.transcript.scroller().read(cx).is_scrolled_up(),
            foot: self.transcript.foot(),
        }
    }

    /// Whether it is a bot's that writes its person a reply.
    pub(crate) fn is_typing(&self) -> bool {
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        self.bot_session().is_some() && self.transcript.typing(entries)
    }

    pub(crate) fn jump_to_latest(&mut self, cx: &mut Context<'_, Self>) {
        self.transcript.jump_to_end(cx);
        cx.notify();
    }
}
