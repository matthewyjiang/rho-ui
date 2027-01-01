//! The messages that wait in the daemon's queue, for the turn under way to
//! read ([`rho_ui_core::QueuedMessage::steer`]) or for a turn of their own: every client
//! that shows the session has them ([`super::unread`]). Each can be edited,
//! which takes it out of the queue into the composer, or removed.
//!
//! After the user stops a turn the queue is held. The person's messages the
//! turn was to read, and didn't, then all go into the composer. With none of
//! those, the first message does, if the composer is empty and the person
//! wrote it. The rest follow whatever is sent next.

use std::rc::Rc;

use gpui_kit::{App, Context, Window};
use rho_ui_core::{DaemonError, Prompt, RunState, TurnId, Unqueued};

use super::{side_chat::Discarding, SessionView};

/// Whether the connection went before rho said what it did.
fn is_lost(answer: &Result<Unqueued, DaemonError>) -> bool {
    matches!(answer, Err(DaemonError::Closed | DaemonError::Stopping(_)))
}

impl SessionView {
    /// Whether a message sent now would wait in the daemon's queue behind
    /// the settings picked before it: not behind a change that is still
    /// here, unsent.
    pub(super) fn queues(&self, cx: &App) -> bool {
        self.daemon.info().keeps_queue() && !self.settings.read(cx).keeps_change()
    }

    /// Whether a prompt waits here for a settings change: while a turn
    /// runs the daemon takes both, and applies the change first.
    pub(super) fn waits_on_settings(&self, cx: &App) -> bool {
        self.settings.read(cx).changing() && !(self.turn_runs() && self.queues(cx))
    }

    pub(super) fn instant_chat(&self) -> bool {
        self.daemon.info().supports_send_now()
            && self
                .bot_session()
                .is_some_and(|bot| bot.seat == super::Seat::Private)
    }

    /// Whether the composer offers to send its message after this turn.
    pub(super) fn offers_queue(&self) -> bool {
        self.turn_runs() && self.holds() && self.daemon.info().keeps_queue() && !self.instant_chat()
    }

    /// For a daemon that keeps no steers: those a completed turn never read go
    /// as a message, as the person may have walked away. After any other end,
    /// or a stop that came as it completed, they go back in the composer.
    pub(super) fn send_unread_steers(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let goes = self.daemon.info().keeps_queue()
            && self.stopped.is_none()
            && *self.session.state() == RunState::Idle
            && !self.session.is_replaying()
            && self.discarding == Discarding::No;
        if !goes {
            self.give_back_dropped_steers(window, cx);
        } else if let Some(unread) = self.session.take_dropped_steers() {
            self.hold(unread, self.sent_now(), window, cx);
        }
    }

    /// Once the turn the user stopped here has ended, takes what it didn't
    /// read into the composer, or else the first message that waits.
    pub(super) fn take_back_stopped(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(stopped) = &self.stopped else {
            return;
        };
        let running = self.session.running_turn();
        if running.is_some_and(|running| running != stopped) {
            // The next runs already, so the stop held nothing.
            self.stopped = None;
            return;
        }
        if self.session.ended_turn() != Some(stopped) {
            return;
        }
        let queue = self.session.queue();
        let first = queue.messages.first();
        if first.is_some() && !queue.held {
            return;
        }
        self.stopped = None;
        let free = self.composer.read(cx).is_empty(cx)
            && self.outgoing.is_none()
            && self.in_flight.is_empty();
        let turns: Vec<_> = queue
            .take_back_stopped()
            .filter(|m| m.steer || free)
            .map(|m| m.turn.clone())
            .collect();
        self.edit_queued(&turns, window, cx);
    }

    /// Moves the messages that wait as `turns` into the composer, together.
    /// Each is kept here before it leaves the queue, so a crash can't lose
    /// it.
    pub(super) fn edit_queued(
        &mut self,
        turns: &[TurnId],
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let waiting: Vec<_> = self
            .session
            .queue()
            .messages
            .iter()
            .filter(|m| m.editable() && turns.contains(&m.turn))
            .cloned()
            .collect();
        if waiting.is_empty() {
            return;
        }
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut taken = Vec::new();
            for listed in waiting {
                let turn = listed.turn.clone();
                let here = this.read_with(cx, |this, _| this.whole_queued(&turn));
                let read = match here {
                    Ok(Some(message)) => Ok(message),
                    Ok(None) => daemon.read_waiting(&id, &listed).await,
                    Err(_) => return,
                };
                let message = match read {
                    Ok(message) => Rc::new(message),
                    Err(error) => {
                        let _ = this.update(cx, |this, cx| this.not_unqueued(&turn, &error, cx));
                        continue;
                    }
                };
                let kept = Rc::clone(&message);
                if (this.update(cx, |this, _| this.in_flight.push(kept))).is_err() {
                    return;
                }
                let removed = daemon.remove_queued(&id, &turn).await;
                // The rest still wait, for a later connection to show.
                let lost = is_lost(&removed);
                taken.push((turn, message, removed));
                if lost {
                    break;
                }
            }
            let _ = this.update_in(cx, |this, window, cx| this.took(taken, window, cx));
        })
        .detach();
    }

    /// Puts the messages that left the queue in the composer, of those in
    /// `asked`, each with its turn and what rho answered.
    fn took(
        &mut self,
        asked: Vec<(TurnId, Rc<Prompt>, Result<Unqueued, DaemonError>)>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let mut unanswered = false;
        let mut all: Option<Prompt> = None;
        for (turn, message, removed) in asked {
            // One no longer kept went back already.
            if !self.finish_message(&message) {
                continue;
            }
            match removed {
                // A turn shows it, or whoever took it has it.
                Ok(Unqueued::Gone) => continue,
                Ok(Unqueued::Removed) => {}
                Err(_) if is_lost(&removed) => unanswered = true,
                Err(error) => {
                    self.not_unqueued(&turn, &error, cx);
                    continue;
                }
            }
            let message = Rc::unwrap_or_clone(message);
            match &mut all {
                Some(all) => all.append(message),
                None => all = Some(message),
            }
        }
        if let Some(all) = all {
            self.give_back(all, window, cx);
            if unanswered {
                self.warn_maybe_sent(cx);
            }
        }
        cx.notify();
    }

    pub(super) fn send_now(&self, turn: TurnId, cx: &mut Context<'_, Self>) {
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        cx.spawn(async move |this, cx| {
            if let Err(error) = daemon.send_now(&id, &turn).await {
                let _ = this.update(cx, |this, cx| {
                    if this
                        .session
                        .queue()
                        .messages
                        .iter()
                        .any(|m| m.turn == turn && m.can_send_now)
                    {
                        this.error = Some(error.to_string());
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn remove_queued(&self, turn: TurnId, cx: &mut Context<'_, Self>) {
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        cx.spawn(async move |this, cx| {
            if let Err(error) = daemon.remove_queued(&id, &turn).await {
                let _ = this.update(cx, |this, cx| this.not_unqueued(&turn, &error, cx));
            }
        })
        .detach();
    }

    /// Says why the message that waits as `turn` couldn't be taken out of
    /// the queue, unless it left it meanwhile.
    fn not_unqueued(&mut self, turn: &TurnId, error: &DaemonError, cx: &mut Context<'_, Self>) {
        let queue = self.session.queue();
        if queue.messages.iter().any(|message| message.turn == *turn) {
            self.error = Some(format!(
                "Couldn't take the message out of the queue: {error}"
            ));
            cx.notify();
        }
    }
}
