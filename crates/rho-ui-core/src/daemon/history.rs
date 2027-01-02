//! A session's older history (`rho/session/history`), for one that opened
//! with only its newest saved entries: the entries before them, a page at
//! a time, newest first.

use std::collections::HashMap;

use rho_protocol::methods::{self, HistoryFilter, SessionHistoryParams};
use rho_protocol::{ClientError, ContentBlock, ErrorCode, SessionEvent};

use super::{Daemon, DaemonError, SessionId};
use crate::session::{Earlier, HistoryPage};
use crate::shared::{Pasted, Saved, SharedPage, Voice};
use crate::{Attachment, Entry, Image, Session, UserMessage};

/// How many bytes of events the daemon reads for one page of messages
/// alone. It sends about a fiftieth of them: of a bot's chat of 276 MB of
/// events, a page took 0.2 s at most and carried 0.3 MB.
const MESSAGES_PAGE_BYTES: u64 = 32 << 20;

/// Why a page of older history got no answer.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HistoryError {
    /// The session's conversation no longer holds the entry the page was
    /// to end at (`ConversationMoved`), as after a rewind: attach again.
    #[error("the conversation moved on since it was read")]
    Moved,
    /// Any other failure: an unknown session, or the connection is gone.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
}

/// Reads the refusals that mean something here from the error code, before
/// [`DaemonError`] folds every refusal into one.
fn refusal(error: ClientError) -> HistoryError {
    match error.error_code() {
        Some(ErrorCode::ConversationMoved) => HistoryError::Moved,
        _ => HistoryError::Daemon(error.into()),
    }
}

impl Daemon {
    /// The newest of `session`'s saved entries through `through` whose
    /// events fit in a page, and at least one: the page just before
    /// what the session shows ([`crate::Session::earlier`]), for
    /// [`crate::Session::prepend_history`].
    ///
    /// # Errors
    ///
    /// [`HistoryError::Moved`] once the conversation no longer holds
    /// `through`, and [`HistoryError::Daemon`] for an unknown session or
    /// if the connection is gone. Only a daemon that pages history leaves
    /// a session an [`Earlier`] to ask for.
    pub async fn history(
        &self,
        session: &SessionId,
        through: &Earlier,
    ) -> Result<HistoryPage, HistoryError> {
        let mut params = SessionHistoryParams::new(
            session.to_wire(),
            through.through.clone(),
            through.page_bytes,
        );
        if let Some(deferral) = self.deferral() {
            params = params.with_defer_tool_output(deferral);
        }
        let page = self
            .client
            .request::<methods::SessionHistory>(&params)
            .await
            .map_err(refusal)?;
        Ok(HistoryPage::from_wire(through.clone(), page))
    }

    /// What was shared in the messages of `session` through `through`, as far
    /// back as one page reads. A page can have nothing and still have an
    /// [`Earlier`] to go on from ([`crate::shared::SharedList::earlier`]).
    ///
    /// # Errors
    ///
    /// As [`Self::history`].
    pub async fn shared_page(
        &self,
        session: &SessionId,
        through: &Earlier,
        voice: Voice,
    ) -> Result<SharedPage, HistoryError> {
        let params = SessionHistoryParams::new(
            session.to_wire(),
            through.through.clone(),
            MESSAGES_PAGE_BYTES,
        )
        .with_only(HistoryFilter::Messages);
        let page = self
            .client
            .request::<methods::SessionHistory>(&params)
            .await
            .map_err(refusal)?;
        let mut saved = HashMap::new();
        for sent in &page.events {
            let (
                SessionEvent::UserMessage {
                    message, content, ..
                },
                Some(entry),
            ) = (&sent.event, &sent.entry)
            else {
                continue;
            };
            let pictures = content
                .iter()
                .filter(|block| matches!(block, ContentBlock::DeferredImage { .. }))
                .count();
            if pictures > 0 {
                let entry = entry.clone();
                saved.insert(message.as_str().to_owned(), Saved { entry, pictures });
            }
        }
        let entries = Session::of_page(session.clone(), page.events);
        let earlier = page.earlier.map(Earlier::new);
        Ok(SharedPage::of(
            through.clone(),
            &entries,
            &saved,
            voice,
            earlier,
        ))
    }

    /// A picture the person put into a message that isn't loaded; `None` if
    /// its message has none this app shows.
    ///
    /// # Errors
    ///
    /// As [`Self::history`].
    pub async fn shared_picture(
        &self,
        session: &SessionId,
        pasted: &Pasted,
    ) -> Result<Option<Image>, HistoryError> {
        let Some(entry) = pasted.entry() else {
            return Ok(pasted.image().cloned());
        };
        // One byte fits no entry, so the page is that one alone.
        let params = SessionHistoryParams::new(session.to_wire(), entry.clone(), 1);
        let page = self
            .client
            .request::<methods::SessionHistory>(&params)
            .await
            .map_err(refusal)?;
        let entries = Session::of_page(session.clone(), page.events);
        let message = entries.iter().find_map(|entry| match entry {
            Entry::User(message) if message.id() == pasted.message => Some(message),
            _ => None,
        });
        let images = message.into_iter().flat_map(UserMessage::attachments);
        let mut images = images.filter_map(|attachment| match attachment {
            Attachment::Image(image) => Some(image.clone()),
            Attachment::File(_) => None,
        });
        Ok(images.nth(pasted.nth))
    }
}
