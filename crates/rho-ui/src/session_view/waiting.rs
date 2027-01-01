//! The sent message that waits to go, and what for. Only one can wait, so a
//! send after it stays in the composer, which says so.

use gpui_kit::{App, Context, SharedString, Window};
use rho_ui_core::Prompt;

use super::{Link, Outgoing, SessionView};
use crate::composer::ComposerState;

/// What a message waits for that may have gone before its connection was
/// lost: it goes again under its key, and the daemon says whether it had it.
const CONFIRMS: &str = "Confirms once reconnected";

/// Why a send left its message in the composer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SendRefusal {
    /// Another message waits to go.
    OneWaits,
    /// It can't wait for the connection, and there is none now.
    NeedsConnection,
    /// It can't wait for the daemon to answer the prompt before it.
    Unanswered,
    /// It runs this command, which a running turn can't take: steered, it
    /// would reach the agent as text.
    MidTurn(String),
}

impl SendRefusal {
    fn text(&self) -> SharedString {
        match self {
            Self::OneWaits => "Only one message can wait. Send this one after it goes.".into(),
            Self::NeedsConnection => {
                "This can't be sent while reconnecting. Send it once reconnected.".into()
            }
            Self::Unanswered => {
                "This can't wait for the last message. Send it after that goes.".into()
            }
            // Rho binds only a session with no turns to an agent.
            Self::MidTurn(command) if command.starts_with("agent:") => {
                format!("/{command} only works as a new session's first message.").into()
            }
            Self::MidTurn(command) => {
                format!("Wait for the agent to finish, then send /{command}.").into()
            }
        }
    }
}

/// A message that left the composer and hasn't gone.
pub(super) struct Waiting<'a> {
    pub(super) prompt: &'a Prompt,
    /// What it waits for.
    pub(super) why: SharedString,
    /// Whether it can still be taken back.
    pub(super) withdrawable: bool,
}

impl SessionView {
    /// The message that waits to go, if one does. One that was just sent
    /// waits only for the daemon's answer, unless the connection it went on
    /// is down: then it may go again.
    pub(super) fn waiting(&self, cx: &App) -> Option<Waiting<'_>> {
        let connecting = matches!(self.link, Link::Reconnecting | Link::Waiting(_));
        let (prompt, why, withdrawable) = match self.outgoing.as_ref()? {
            Outgoing::Waiting(message) => {
                let why = if connecting && message.unanswered {
                    CONFIRMS
                } else if connecting {
                    "Sends once reconnected"
                } else if self.settings.read(cx).changing() {
                    "Sends after the settings change"
                } else {
                    "Sends once the session loads"
                };
                // A follow-up whose attach is on its way goes with it.
                let withdrawable = self.holds() || self.joins_unasked();
                (&message.prompt, why.into(), withdrawable)
            }
            Outgoing::Sent(prompt, _) if connecting => (&**prompt, CONFIRMS.into(), false),
            Outgoing::Sent(..) => return None,
            Outgoing::Fork(prompt) => (&**prompt, "Sends once the side chat opens".into(), false),
            Outgoing::Upload(upload) => {
                let (prompt, why) = self.uploading(upload, cx)?;
                (prompt, why, self.preparing())
            }
        };
        Some(Waiting {
            prompt,
            why,
            withdrawable,
        })
    }

    /// Takes back the message that waits to go, into the composer.
    pub(super) fn take_back_waiting(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.preparing() {
            self.cancel_upload(window, cx);
            return;
        }
        if matches!(self.outgoing, Some(Outgoing::Waiting(_))) {
            self.stop(super::StopBy::Click, window, cx);
        }
    }

    /// Keeps the composer's message there, for `why`, which the menu of a
    /// command's name would cover.
    pub(super) fn refuse_send(&mut self, why: SendRefusal, cx: &mut Context<'_, Self>) {
        self.refused = Some((why, self.composer.read(cx).prompt(cx)));
        self.composer.update(cx, ComposerState::close_menu);
        cx.notify();
    }

    /// The composer's text moved: once it holds another message than the
    /// last send refused, nothing says why that one stayed.
    pub(super) fn message_changed(&mut self, cx: &mut Context<'_, Self>) {
        self.disarm(cx);
        (self.refused).take_if(|(_, message)| *message != self.composer.read(cx).prompt(cx));
        cx.notify();
    }

    /// Whether the daemon has yet to answer the prompt just sent, so the
    /// next message waits behind it. With the connection down, the next is
    /// refused instead.
    pub(crate) fn awaits_answer(&self) -> bool {
        self.link == Link::Following && matches!(self.outgoing, Some(Outgoing::Sent(..)))
    }

    /// Why the composer's message can't go, if that still holds.
    pub(super) fn send_refusal(&self, cx: &App) -> Option<SharedString> {
        let (why, _) = self.refused.as_ref()?;
        let holds = match why {
            SendRefusal::OneWaits => self.waiting(cx).is_some(),
            SendRefusal::NeedsConnection => {
                matches!(self.link, Link::Reconnecting | Link::Waiting(_))
            }
            SendRefusal::Unanswered => matches!(self.outgoing, Some(Outgoing::Sent(..))),
            SendRefusal::MidTurn(_) => self.is_busy(),
        };
        (holds && self.composer.read(cx).can_send(cx)).then(|| why.text())
    }
}
