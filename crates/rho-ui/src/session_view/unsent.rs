//! What the user typed or entered in the session and hasn't sent, which the
//! app keeps across runs ([`crate::unsent`]), and what a restart of rho-ui would cut
//! short in it.

use super::{unread::Receipt, Outgoing, SessionView};
use crate::{
    unsent::{KeptSession, Message},
    updates::Hold,
};
use gpui_kit::{App, Context, Window};
use rho_ui_core::{surface::Entered, Prompt};

impl SessionView {
    /// The message to keep: one that left the composer and waits here to
    /// go, or for the daemon to say it has it, by its answer or its queue,
    /// then one held behind it or for the turn to end, then the composer's.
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
            // It would come back beside the one in the queue.
            Some(Outgoing::Sent(_, Receipt::Verified)) => None,
            Some(Outgoing::Sent(prompt, Receipt::Pending)) => Some(answerless(prompt)),
            Some(Outgoing::Fork(question)) => {
                let mut asked = Message::from(&**question);
                asked.text.insert_str(0, "/side ");
                Some(asked)
            }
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

    /// What the user entered on the session's surfaces and hasn't sent.
    pub(crate) fn unsent_inputs(&self) -> Vec<Entered> {
        self.surfaces.unsent()
    }

    /// Whether files are attached to the message it opens with, which waits
    /// for the session to load.
    pub(crate) fn opens_with_files(&self) -> bool {
        (self.opening.as_ref()).is_some_and(|prompt| !prompt.attachments().is_empty())
    }

    /// Whether the daemon took a message in the session: before, it saves
    /// nothing of it.
    pub(crate) fn prompted(&self) -> bool {
        self.prompted
    }

    /// Puts back what an earlier run kept, in the composer and on the
    /// surfaces, once those are there.
    pub(crate) fn put_back(
        &mut self,
        kept: KeptSession,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let KeptSession { message, inputs } = kept;
        self.surfaces.put_back(inputs);
        if message != Message::default() {
            self.composer
                .update(cx, |composer, cx| composer.put_back(message, window, cx));
        }
    }

    /// What rho-ui's restart into its update waits for here: an upload, a
    /// message that would come back unsent, or a side chat in use, which
    /// wouldn't come back.
    pub(crate) fn holds_restart(&self, cx: &App) -> Option<Hold> {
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
