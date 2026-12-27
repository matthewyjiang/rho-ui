//! The messages that wait in the daemon's queue for a turn of their own:
//! every client that shows the session has them ([`super::unread`]). Each can
//! be edited, which takes it out of the queue into the composer, or removed.
//!
//! After the user stops a turn the queue is held. Its first message then
//! goes into the composer, if that is empty and the person wrote it; the
//! rest follow whatever is sent next, as in rho's terminal UI.

use std::rc::Rc;

use gpui_kit::{App, Context, Window};
use rho_ui_core::{DaemonError, RunState, TurnId, Unqueued};

use super::{side_chat::Discarding, SessionView};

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

    /// Whether the composer offers to send its message after this turn.
    pub(super) fn offers_queue(&self) -> bool {
        self.turn_runs() && self.holds() && self.daemon.info().keeps_queue()
    }

    /// Steers a turn that completed never read go as a message, as the
    /// person may have walked away. After any other end, or a stop that came
    /// as it completed, they go back in the composer.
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

    /// Once the turn the user stopped here has ended, takes the first
    /// message that waits into the composer.
    pub(super) fn take_back_first(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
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
        let own = first.filter(|message| free && message.from.is_none());
        if let Some(turn) = own.map(|message| message.turn.clone()) {
            self.edit_queued(turn, window, cx);
        }
    }

    /// Moves the message that waits as `turn` into the composer. It is
    /// kept here before it leaves the queue, so a crash can't lose it.
    pub(super) fn edit_queued(
        &mut self,
        turn: TurnId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        cx.spawn_in(window, async move |this, cx| {
            let message = match daemon.read_queued(&id, &turn).await {
                Ok(message) => Rc::new(message),
                Err(error) => {
                    let _ = this.update(cx, |this, cx| this.not_unqueued(&turn, &error, cx));
                    return;
                }
            };
            let kept = Rc::clone(&message);
            if (this.update(cx, |this, _| this.in_flight.push(kept))).is_err() {
                return;
            }
            let removed = daemon.remove_queued(&id, &turn).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.finish_message(&message) {
                    return;
                }
                let message = Rc::unwrap_or_clone(message);
                match removed {
                    Ok(Unqueued::Removed) => this.give_back(message, window, cx),
                    // Its turn shows it, or whoever took it has it.
                    Ok(Unqueued::Gone) => {}
                    Err(DaemonError::Closed | DaemonError::Stopping(_)) => {
                        this.give_back(message, window, cx);
                        this.warn_maybe_sent(cx);
                    }
                    Err(error) => this.not_unqueued(&turn, &error, cx),
                }
                cx.notify();
            });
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
