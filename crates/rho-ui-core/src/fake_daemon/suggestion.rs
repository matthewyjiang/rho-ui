//! The next message Rho suggests, which the fake daemon guesses only when a
//! test says so.

use rho_protocol::SessionEvent;

use super::FakeDaemon;
use crate::SessionId as UiSessionId;

impl FakeDaemon {
    /// Suggests `text` as the next message of session `id`, or withdraws
    /// what it suggested. As rho's does, the daemon replays the last one to
    /// who opens the session, and withdraws it as a turn starts.
    ///
    /// # Panics
    ///
    /// If the fake daemon has no session `id`.
    pub fn suggest(&self, id: &UiSessionId, text: Option<&str>) {
        self.service
            .lock()
            .session_mut(id)
            .suggest(text.map(str::to_owned));
    }
}

impl super::FakeSession {
    pub(super) fn suggest(&mut self, text: Option<String>) {
        if text.is_some() || self.suggestion.is_some() {
            self.suggestion.clone_from(&text);
            self.publish(SessionEvent::Suggestion { text });
        }
    }
}
