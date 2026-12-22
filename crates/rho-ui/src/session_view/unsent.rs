//! What the user typed in the session and hasn't sent, which the app keeps
//! across runs ([`crate::unsent`]), and what a restart of rho-ui would cut
//! short in it.

use super::{Outgoing, SessionView};
use crate::{unsent::Message, updates::Hold};
use gpui_kit::{App, Context, Window};
use rho_ui_core::Prompt;

impl SessionView {
    /// The message to keep: one that left the composer and waits here to
    /// go, or for the daemon to say it has it, then one held for the turn
    /// to end, then the composer's.
    pub(crate) fn unsent(&self, cx: &App) -> Option<Message> {
        let answerless = |prompt: &Prompt| Message {
            maybe_sent: true,
            ..Message::from(prompt)
        };
        let outgoing = match &self.outgoing {
            None => None,
            Some(Outgoing::Waiting(waiting)) => Some(Message {
                maybe_sent: waiting.unanswered,
                ..Message::from(&waiting.prompt)
            }),
            Some(Outgoing::Sent(prompt)) => Some(answerless(prompt)),
            #[cfg(not(target_family = "wasm"))]
            Some(Outgoing::Fork(question)) => {
                let mut asked = Message::from(&**question);
                asked.text.insert_str(0, "/side ");
                Some(asked)
            }
            #[cfg(not(target_family = "wasm"))]
            Some(Outgoing::Upload(upload)) => upload.unsent(),
        };
        let in_flight = self.in_flight.iter().map(|prompt| answerless(prompt));
        let held = self.session.held().map(Message::from);
        (outgoing.into_iter())
            .chain(in_flight)
            .chain(held)
            .chain(self.composer.read(cx).unsent(cx))
            .reduce(Message::then)
    }

    /// Whether the daemon took a message in the session: before, it saves
    /// nothing of it.
    pub(crate) fn prompted(&self) -> bool {
        self.prompted
    }

    /// Puts back what an earlier run kept in the composer.
    pub(crate) fn put_back(
        &mut self,
        message: Message,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.composer
            .update(cx, |composer, cx| composer.put_back(message, window, cx));
    }

    /// What rho-ui's restart into its update waits for here: an upload, a
    /// message that would come back unsent, or a side chat in use, which
    /// wouldn't come back.
    pub(crate) fn holds_restart(&self, cx: &App) -> Option<Hold> {
        #[cfg(not(target_family = "wasm"))]
        if let Some(Outgoing::Upload(upload)) = &self.outgoing {
            // One already back in the composer is kept there.
            let uploads = upload.unsent().is_some();
            if uploads || !self.is_side() {
                return uploads.then_some(Hold::Upload);
            }
        }
        if self.is_side() {
            return self.unfinished(cx).map(|_| Hold::SideChat);
        }
        let waits =
            self.outgoing.is_some() || !self.in_flight.is_empty() || self.session.held().is_some();
        waits.then_some(Hold::Message)
    }
}
