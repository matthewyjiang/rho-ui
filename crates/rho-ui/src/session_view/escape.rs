//! Only an Escape that would cancel a turn needs confirmation.

use std::{rc::Rc, time::Duration};

use gpui_kit::{App, AppContext as _, Context, Entity, Subscription, Task};
use rho_ui_core::{HandoffId, TurnId};
use web_time::Instant;

use super::{Outgoing, SessionView};
use crate::composer::stop::{Anchor, Ring, Shortcut};

#[derive(Clone, Copy)]
pub(super) enum StopBy {
    Escape,
    Click,
}

pub(super) enum Stop {
    Idle,
    Armed {
        // A prompt already sent may not have a turn ID yet.
        turn: Option<TurnId>,
        until: Instant,
        anchor: Anchor,
        ring: Entity<Ring>,
        _expiry: Task<()>,
        _keys: Subscription,
    },
    /// The one a sent prompt starts, before the daemon said its ID.
    Unnamed,
    Named(TurnId),
    /// It runs in no turn. `refuses` while this view's own model change
    /// waits on it, whose refusal then says only that it was stopped.
    Handoff {
        id: HandoffId,
        refuses: bool,
    },
}

impl Stop {
    pub(super) fn ring(&self) -> Option<&Entity<Ring>> {
        match self {
            Self::Idle | Self::Unnamed | Self::Named(_) | Self::Handoff { .. } => None,
            Self::Armed { ring, .. } => Some(ring),
        }
    }
}

impl SessionView {
    pub(super) fn stop_key(&self) -> Shortcut {
        // The cached session must not read the animated entity itself.
        if let Stop::Armed { anchor, .. } = &self.stop {
            Shortcut::Armed(Rc::clone(anchor))
        } else if self.handing_off().is_some()
            || matches!(self.outgoing, Some(Outgoing::Waiting(_)))
        {
            Shortcut::Once
        } else {
            Shortcut::Twice
        }
    }

    pub(crate) fn disarm(&mut self, cx: &mut Context<'_, Self>) {
        if matches!(self.stop, Stop::Armed { .. }) {
            self.stop = Stop::Idle;
            cx.notify();
        }
    }

    pub(super) fn check_confirmation(&mut self, cx: &mut Context<'_, Self>) {
        if let Stop::Armed { turn, .. } = &self.stop {
            if !self.is_busy() || turn.as_ref() != self.session.running_turn() {
                self.disarm(cx);
            }
        }
    }

    pub(super) fn confirmed(&mut self, cx: &mut Context<'_, Self>) -> bool {
        const INTERVAL: Duration = Duration::from_secs(2);
        let now = cx.background_executor().now();
        if let Stop::Armed { turn, until, .. } = &self.stop {
            if now < *until && turn.as_ref() == self.session.running_turn() {
                self.disarm(cx);
                return true;
            }
        }
        let until = now + INTERVAL;
        let timer = cx.background_executor().timer(INTERVAL);
        let expiry = cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, Self::disarm);
        });
        let view = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |key, _, cx: &mut App| {
            if key.keystroke.key != "escape" {
                let _ = view.update(cx, Self::disarm);
            }
        });
        let anchor = Anchor::default();
        self.stop = Stop::Armed {
            turn: self.session.running_turn().cloned(),
            until,
            ring: cx.new(|_| Ring::new(Rc::clone(&anchor), until, INTERVAL)),
            anchor,
            _expiry: expiry,
            _keys: keys,
        };
        cx.notify();
        false
    }
}
