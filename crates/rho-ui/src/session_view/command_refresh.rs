//! Keeping the session's commands as current as their files, as rho's
//! terminal UI does: a prompt template, skill, workflow or agent
//! definition written while the session is loaded is offered, and a
//! command it names runs, with no reopening.
//!
//! The view reads the list again ([`Daemon::refresh_commands`]) when the
//! composer begins a command, and when a send names a command the list
//! lacks ([`named_command`]). A changed list reaches the menu as the
//! session's options, which the daemon sends every attached client. The
//! send waits for the answer with the composer as typed, then goes if the
//! answer lists its command, and is refused if not. A read for a send that
//! fails says why, unless the connection ended, as any message waits for
//! the next one then; a read for the menu alone keeps the list.
//!
//! Only a session the daemon has loaded for the view, on rho's own loop,
//! has a list to read: until then, and on another runtime, where rho lists
//! none of its agent's commands, a send goes as typed. So it does to a daemon
//! from before the read, which says itself what the prompt runs; the view
//! doesn't ask it again until it follows the session again.
//!
//! [`Daemon::refresh_commands`]: rho_ui_core::Daemon::refresh_commands

use gpui_kit::component::input::TextareaState;
use gpui_kit::{Context, Entity, Subscription, Task, Window};
use rho_ui_core::{named_command, Commands, DaemonError, Prompt, TurnId};

use super::{Link, Loading, SessionView};

/// The read of the session's commands in flight, and whether the
/// composer's command asked for one.
#[derive(Default)]
pub(super) struct CommandRefresh {
    /// Like a command read, joining a restored session leaves the message
    /// in the composer until its destination and contents are checked.
    joining: Option<PendingCommand>,
    reading: Option<Reading>,
    /// Whether the composer's command asked for a read already; cleared
    /// once the composer holds none.
    asked: bool,
    /// Whether the daemon is from before the read (`MethodNotFound`).
    unserved: bool,
}

impl CommandRefresh {
    pub(super) fn waiting(&self) -> Option<&PendingCommand> {
        self.joining
            .as_ref()
            .or_else(|| self.reading.as_ref()?.waiting.as_ref())
    }

    pub(super) fn cancel_send(&mut self) {
        self.joining = None;
        if let Some(reading) = &mut self.reading {
            reading.waiting = None;
        }
    }

    /// Asks a daemon the view follows again whether it serves the read:
    /// it may have been updated since.
    pub(super) fn reattached(&mut self) {
        self.unserved = false;
        self.reading = None;
    }
}

/// A read in flight. Replacing it drops its task, which cancels it.
struct Reading {
    /// The message whose send waits on it.
    waiting: Option<PendingCommand>,
    _answer: Task<()>,
}

/// Whether [`SessionView::send_message`] checks a command the message
/// names against the session's list.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CommandCheck {
    /// Check, reading the list again when it lacks the command.
    Check,
    /// A read just answered for this message: send it as it is.
    Read,
}

#[derive(PartialEq, Eq)]
pub(super) struct PendingCommand {
    message: Prompt,
    target: SendTo,
    selection: u64,
}

#[derive(PartialEq, Eq)]
enum SendTo {
    Prompt,
    Steer(Option<TurnId>),
    Hold(Option<TurnId>),
}

impl SessionView {
    fn send_to(&self, prompt: &Prompt) -> SendTo {
        if !self.session.state().is_busy() {
            SendTo::Prompt
        } else if self.can_steer(prompt) {
            SendTo::Steer(self.session.running_turn().cloned())
        } else {
            SendTo::Hold(self.session.running_turn().cloned())
        }
    }

    /// Whether the view can read the session's commands: a connection
    /// follows it, the view holds it, its history is in, rho's own loop
    /// runs it, and the daemon serves the read.
    fn reads_commands(&self) -> bool {
        self.link == Link::Following
            && !self.command_refresh.unserved
            && self.session.engine().external().is_none()
            && self.holds()
            && !self.follows_up()
            && matches!(self.loading, Loading::Ready)
    }

    /// Follows the composer's text box `input` as its text moves, typed or
    /// set, for [`Self::composer_changed`].
    pub(super) fn watch_for_commands(
        input: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Subscription {
        cx.observe_in(input, window, |this, _, window, cx| {
            this.composer_changed(window, cx);
        })
    }

    /// Reads the session's commands again when the composer's text
    /// begins one, once until it holds none.
    fn composer_changed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let input = self.composer.read(cx).input().clone();
        if !input.read(cx).value().starts_with('/') {
            self.command_refresh.asked = false;
            return;
        }
        if self.command_refresh.asked || !self.reads_commands() {
            return;
        }
        self.command_refresh.asked = true;
        if self.command_refresh.reading.is_none() {
            self.read_commands(None, window, cx);
        }
    }

    /// Whether the send of `message` waits for the session's commands to
    /// be read again: it names a command the session's list lacks. A read
    /// in flight may predate the file, so another takes its place.
    pub(super) fn waits_for_commands(
        &mut self,
        message: &Prompt,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Some(name) = named_command(message.text()) else {
            return false;
        };
        if self.is_listed() && self.follows_up() && self.join_restored() {
            self.command_refresh.joining = Some(self.pending_send(message, cx));
            cx.emit(super::SessionEvent::FollowAgain);
            cx.notify();
            return true;
        }
        if self.session.lists_command(name) || !self.reads_commands() {
            return false;
        }
        let pending = self.pending_send(message, cx);
        if self.command_refresh.waiting() != Some(&pending) {
            self.read_commands(Some(pending), window, cx);
        }
        true
    }

    fn pending_send(&self, message: &Prompt, cx: &gpui_kit::App) -> PendingCommand {
        PendingCommand {
            message: message.clone(),
            target: self.send_to(message),
            selection: self.composer.read(cx).selection(),
        }
    }

    pub(super) fn resume_joined_send(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !matches!(self.loading, Loading::Ready) {
            return;
        }
        if let Some(pending) = self.command_refresh.joining.take() {
            if self.still_current(&pending, cx) {
                self.send_message(CommandCheck::Check, window, cx);
            }
        }
    }

    fn still_current(&self, pending: &PendingCommand, cx: &mut Context<'_, Self>) -> bool {
        if self.composer.read(cx).selection() != pending.selection
            || self.composer.read(cx).prompt(cx) != pending.message
        {
            return false;
        }
        if self.send_to(&pending.message) != pending.target {
            self.composer.update(cx, |composer, cx| {
                composer.refuse(
                    "The turn changed. Check the conversation and send again.".into(),
                    cx,
                );
            });
            return false;
        }
        true
    }

    fn read_commands(
        &mut self,
        waiting: Option<PendingCommand>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        let answer = cx.spawn_in(window, async move |this, cx| {
            let answer = daemon.refresh_commands(&id).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.commands_read(answer, window, cx);
            });
        });
        self.command_refresh.reading = Some(Reading {
            waiting,
            _answer: answer,
        });
    }

    /// Sends the message that waited on the read, if the user left it as
    /// it was, or says why it doesn't go.
    fn commands_read(
        &mut self,
        answer: Result<Option<Commands>, DaemonError>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let waiting = (self.command_refresh.reading.take()).and_then(|reading| reading.waiting);
        if matches!(answer, Ok(None)) {
            self.command_refresh.unserved = true;
        }
        let Some(pending) = waiting.filter(|pending| self.still_current(pending, cx)) else {
            return;
        };
        let Some(name) = named_command(pending.message.text()) else {
            unreachable!("a send waits only for a command it names");
        };
        let why = match answer {
            Ok(Some(commands)) if !commands.lists(name) => {
                format!("/{name} isn't one of this session's commands.")
            }
            Ok(_) | Err(DaemonError::Stopping(_) | DaemonError::Closed) => {
                return self.send_message(CommandCheck::Read, window, cx);
            }
            Err(error) => format!("Couldn't refresh the session's commands: {error}."),
        };
        self.composer
            .update(cx, |composer, cx| composer.refuse(why, cx));
    }
}
