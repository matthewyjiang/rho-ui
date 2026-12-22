//! The composer's message as it is kept across runs; see
//! [`crate::unsent`].

use gpui_kit::{App, Context, Window};
use rho_ui_core::{Attachment, Prompt};

use super::{ComposerState, Delivery, Item};
use crate::{
    attachments::Preview,
    unsent::{Attached, Message},
};

impl ComposerState {
    /// The message to keep, if there is one: its files still being read
    /// too, by their paths, but not an MCP resource that is, which only the
    /// session can read.
    pub(crate) fn unsent(&self, cx: &App) -> Option<Message> {
        if !self.has_message(cx) {
            return None;
        }
        let held = self
            .attachments
            .iter()
            .map(|item| (item.order, Attached::from(&item.attachment)));
        let reading = self
            .files
            .iter()
            .map(|(id, path)| (*id, Attached::ByPath(path.clone())));
        let mut attachments: Vec<_> = held.chain(reading).collect();
        attachments.sort_by_key(|(order, _)| *order);
        Some(Message {
            text: self.prompt(cx).into_parts().0,
            attachments: attachments.into_iter().map(|(_, held)| held).collect(),
            maybe_sent: matches!(
                self.delivery,
                Some(Delivery::MaybeSent | Delivery::Uncertain)
            ),
        })
    }

    /// Puts back `message`, kept from an earlier run. A file that goes by
    /// its path is read again, and refused as one attached now is if it is
    /// gone.
    pub(crate) fn put_back(
        &mut self,
        message: Message,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.give_back(Prompt::from(message.text), window, cx);
        for attached in message.attachments {
            match attached {
                Attached::Whole(attachment) => self.put_back_whole(attachment),
                Attached::ByPath(path) => self.attach_paths(vec![path], cx),
            }
        }
        if message.maybe_sent {
            self.delivery = Some(Delivery::MaybeSent);
        }
        cx.notify();
    }

    fn put_back_whole(&mut self, attachment: Attachment) {
        self.next_id += 1;
        self.attachments.push(Item {
            id: self.next_id,
            order: self.next_id,
            preview: Preview::new(&attachment).unwrap_or_else(Preview::unreadable),
            attachment,
        });
    }
}
