//! The messages that wait in the daemon's queue for a turn of their own:
//! above the composer, in every client that shows the session. Each can be
//! edited, which takes it out of the queue into the composer, or removed.
//!
//! After the user stops a turn the queue is held. Its first message then
//! goes into the composer, if that is empty and the person wrote it; the
//! rest follow whatever is sent next, as in rho's terminal UI.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, v_flex, ActiveTheme as _, Icon, IconName, Sizable as _,
};
use gpui_kit::{
    div, prelude::FluentBuilder as _, rems, AnyElement, App, Context, InteractiveElement as _,
    IntoElement, ParentElement as _, Rems, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
};
use rho_ui_core::{DaemonError, MessageQueue, Origin, QueuedMessage, RunState, TurnId, Unqueued};
use std::rc::Rc;

use super::{side_chat::Discarding, SessionView};
use crate::design::{space, touch_size, Touch as _, TOOL};

/// A message's row, as tall as its buttons.
const ROW: Rems = Rems(1.5);

/// The rows shown at once: a part of one more says that more follow.
const MOST_ROWS: f32 = 3.5;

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
    fn edit_queued(&mut self, turn: TurnId, window: &mut Window, cx: &mut Context<'_, Self>) {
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

    fn remove_queued(&self, turn: TurnId, cx: &mut Context<'_, Self>) {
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

    /// The messages that wait, under what they wait for.
    pub(super) fn render_queue(
        &self,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let queue = self.session.queue();
        if queue.messages.is_empty() {
            return None;
        }
        let rows: Vec<_> = (queue.messages.iter().enumerate())
            .map(|(ix, message)| self.render_queued(ix, message, window, cx))
            .collect();
        let theme = cx.theme();
        let list = v_flex()
            .id("queue")
            .test_support()
            .text_sm()
            .text_color(theme.muted_foreground)
            .child(
                div()
                    .id("queue-waits-for")
                    .test_support()
                    .px_3()
                    .text_xs()
                    .when(queue.problem.is_some(), |line| {
                        line.text_color(theme.danger)
                    })
                    .child(waits_for(queue)),
            )
            .child(
                v_flex()
                    .id("queue-messages")
                    .max_h(touch_size(ROW, window) * MOST_ROWS)
                    .overflow_y_scroll()
                    .children(rows),
            );
        Some(list.into_any_element())
    }

    fn render_queued(
        &self,
        ix: usize,
        message: &QueuedMessage,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let text = summary(message);
        let button = |name: &str, icon: Icon, label: &'static str| {
            Button::new(SharedString::from(format!("{name}-{ix}")))
                .ghost()
                .with_size(TOOL)
                .icon(icon)
                .accessibility_label(label)
                .tooltip(label)
                .touch_area(window)
        };
        let (edits, removes) = (message.turn.clone(), message.turn.clone());
        h_flex()
            .id(SharedString::from(format!("queued-{ix}")))
            .test_support()
            .aria_label(text.clone())
            .flex_shrink_0()
            .gap(space::SIBLING)
            .px_3()
            .child(Icon::new(Lucide::Clock).xsmall().flex_shrink_0())
            .child(div().flex_1().min_w(rems(0.)).truncate().child(text))
            .when(self.holds() && !self.in_channel(), |row| {
                row.child(
                    button("edit-queued", Icon::new(Lucide::Pencil), "Edit").on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.focus_composer(window, cx);
                            this.edit_queued(edits.clone(), window, cx);
                        },
                    )),
                )
                .child(
                    button("remove-queued", Icon::new(IconName::Close), "Remove").on_click(
                        cx.listener(move |this, _, _, cx| this.remove_queued(removes.clone(), cx)),
                    ),
                )
            })
            .into_any_element()
    }
}

fn waits_for(queue: &MessageQueue) -> SharedString {
    match &queue.problem {
        Some(problem) => problem.clone().into(),
        None if queue.held => "Waiting for your next message".into(),
        None => "After this turn".into(),
    }
}

/// A message on one line: who sent it, unless the person did, the start of
/// its text, and how many attachments it has.
fn summary(message: &QueuedMessage) -> SharedString {
    let from = message.from.as_ref().map(|origin| match origin {
        Origin::Session { title, .. } => {
            format!("From {}", title.as_deref().unwrap_or("another session"))
        }
        Origin::Discord(asked) => format!("From {} in #{}", asked.name, asked.channel),
        Origin::Rho(_) => "From Rho".to_owned(),
        Origin::Other => "Not from you".to_owned(),
    });
    let text = (!message.text.is_empty()).then(|| message.text.clone());
    let attached = match message.attachments {
        0 => None,
        1 => Some("1 attachment".to_owned()),
        count => Some(format!("{count} attachments")),
    };
    let parts: Vec<String> = [from, text, attached].into_iter().flatten().collect();
    parts.join(" · ").into()
}
