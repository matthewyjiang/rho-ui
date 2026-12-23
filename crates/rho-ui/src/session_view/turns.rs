//! Going to a turn of the session, from the transcript's rail
//! ([`crate::transcript::turn_rail`]) or the commands for the turn before and
//! after.

use std::rc::Rc;

use gpui_kit::{AnyElement, Context, SharedString, Window};

use super::SessionView;
use crate::transcript::{Beside, RailSource};

impl SessionView {
    /// The rail of the session's turns, over the transcript.
    pub(super) fn render_turn_rail(
        &self,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let view = cx.entity().downgrade();
        let left = view.clone();
        let source = RailSource {
            tree: self.rail_tree(),
            entries: self.loading.drawn(&self.session).unwrap_or_default(),
            older: self.session.earlier().is_some(),
            view: cx.entity_id(),
            go: Rc::new(move |id, window, cx| {
                let _ = view.update(cx, |this, cx| this.go_to_turn(id, window, cx));
            }),
            leave: Rc::new(move |window, cx| {
                let _ = left.update(cx, |this, cx| {
                    if this.transcript.sought_turn().is_some() {
                        this.transcript.call_off_jump();
                    }
                    window.focus(&this.focus_target(window, cx), cx);
                });
            }),
        };
        self.transcript.render_turn_rail(source, window, cx)
    }

    /// Goes to the turn of prompt `id`, once its page of older history is in.
    pub(super) fn go_to_turn(
        &mut self,
        id: SharedString,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.dismiss_quote(cx);
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        self.transcript.go_to_turn(id, entries, cx);
        self.seek_turn(window, cx);
        cx.notify();
    }

    /// Goes to the turn `beside` the one on screen. Before the first one
    /// known, that is the top of what is loaded, which loads more.
    pub(crate) fn step_turn(
        &mut self,
        beside: Beside,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        let turn = self
            .transcript
            .turn_beside(beside, self.rail_tree(), entries, window);
        if let Some(turn) = turn {
            self.go_to_turn(turn, window, cx);
        } else if beside == Beside::Previous
            && self.session.earlier().is_some()
            && self.transcript.sought_turn().is_none()
        {
            self.transcript.scroll_to_top(cx);
            cx.notify();
        }
    }
}
