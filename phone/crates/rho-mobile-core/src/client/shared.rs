//! What was shared in a session, read by the list the desktop has too.
use rho_ui_core::{
    shared::{Pasted, SharedList, SharedPage, Synced, Voice},
    HistoryError, SessionId,
};

use super::{Client, ClientError};
use crate::ImageError;

impl Client {
    /// Takes what `session` shows now into `list` ([`SharedList::sync`]), of
    /// a bot's chat only what was sent there. `Same` while the session, or
    /// what kind of chat it is, isn't known.
    pub fn sync_shared(&self, machine: &str, session: &str, list: &mut SharedList) -> Synced {
        let Ok(link) = self.inner.machine(machine) else {
            return Synced::Same;
        };
        let state = link.state();
        let Some((transcript, session)) = state.read(session) else {
            return Synced::Same;
        };
        let Some(voice) = transcript.voice() else {
            return Synced::Same;
        };
        if list.voice() != voice {
            *list = SharedList::new(voice);
        }
        list.sync(session)
    }

    /// The items of the messages before `through` ([`SharedList::earlier`]),
    /// for [`SharedList::add`].
    ///
    /// # Errors
    ///
    /// The machine isn't connected or refused, or the history changed.
    pub async fn shared_page(
        &self,
        machine: &str,
        session: &str,
        through: &rho_ui_core::Earlier,
        voice: Voice,
    ) -> Result<SharedPage, ClientError> {
        let daemon = self.daemon(machine)?;
        let session = SessionId::from(session);
        let page = daemon.shared_page(&session, through, voice).await;
        page.map_err(|error| match error {
            HistoryError::Moved => ClientError::HistoryMoved,
            HistoryError::Daemon(error) => error.into(),
        })
    }

    /// The bytes of `pasted`, a picture someone put into their message.
    ///
    /// # Errors
    ///
    /// [`ImageError::Unread`] when the machine can't be asked now, or no
    /// longer has it.
    pub async fn shared_picture(
        &self,
        machine: &str,
        session: &str,
        pasted: &Pasted,
    ) -> Result<Vec<u8>, ImageError> {
        if let Some(image) = pasted.image() {
            return Ok(image.bytes().to_vec());
        }
        let daemon = self.daemon(machine)?;
        let session = SessionId::from(session);
        match daemon.shared_picture(&session, pasted).await {
            Ok(Some(image)) => Ok(image.bytes().to_vec()),
            Ok(None) | Err(HistoryError::Moved) => Err(ClientError::HistoryMoved.into()),
            Err(HistoryError::Daemon(error)) => Err(ClientError::from(error).into()),
        }
    }
}
