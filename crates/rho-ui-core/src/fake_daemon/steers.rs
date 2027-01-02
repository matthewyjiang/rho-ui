//! What the daemon makes of `rho/session/steer`. [`FakeDaemon::steers`]
//! lists what each steer carried, refused or not.

use std::collections::HashMap;

use rho_protocol::{ContentBlock, SessionSteerQuery, SteerId};

use super::FakeDaemon;
use crate::Prompt;

/// The steers the daemon received.
#[derive(Debug, Default)]
pub(super) struct FakeSteers {
    /// Sequence for naming new steers; a retry reuses its original ID.
    sequence: u64,
    /// What each carried, by session, oldest first.
    received: HashMap<String, Vec<Prompt>>,
}

impl FakeSteers {
    pub(super) fn record(&mut self, query: &SessionSteerQuery) {
        let session = query.params.session.as_str().to_owned();
        self.received
            .entry(session)
            .or_default()
            .push(Prompt::from_wire(&user_content(query)));
    }

    /// Names a new steer.
    pub(super) fn name(&mut self) -> SteerId {
        self.sequence += 1;
        SteerId::new(format!("steer-{}", self.sequence))
    }

    /// Records a message kept for the turn under way.
    pub(super) fn record_kept(&mut self, session: &str, content: &[ContentBlock]) {
        let received = self.received.entry(session.to_owned()).or_default();
        received.push(Prompt::from_wire(content));
    }
}

/// Whether the model leaves a steer that says `text` unread, until
/// [`FakeDaemon::read_steer`].
pub(super) fn stays_unread(text: &str) -> bool {
    text == "wait" || text.starts_with("Wait ")
}

/// The user message `query` becomes: its text, unless empty, then its
/// attachments.
pub(super) fn user_content(query: &SessionSteerQuery) -> Vec<ContentBlock> {
    let text = (!query.params.text.is_empty()).then(|| ContentBlock::Text {
        text: query.params.text.clone(),
    });
    text.into_iter()
        .chain(query.attachments.iter().cloned())
        .collect()
}

impl FakeDaemon {
    /// How many steers the running turn has yet to read.
    pub fn unread_steers(&self, id: &str) -> usize {
        self.service
            .lock()
            .sessions
            .get(id)
            .and_then(|s| s.turn.as_ref())
            .map_or(0, |turn| turn.queued.len())
    }

    /// Has the model of session `id` read `text`, its first unread steer.
    ///
    /// # Panics
    ///
    /// If it has none.
    pub fn read_steer(&self, id: &str, text: &str) {
        let mut state = self.service.lock();
        let session = state.sessions.get_mut(id).expect("a test session");
        if let Some(read) = session.read_first_kept() {
            assert_eq!(Prompt::from_wire(&read).text(), text, "the first unread");
            return;
        }
        let turn = session.turn.as_mut().expect("a turn");
        let steer = turn.queued.remove(0);
        session.publish(rho_protocol::SessionEvent::UserMessage {
            message: rho_protocol::MessageId::new(format!("u-{steer}")),
            content: vec![ContentBlock::Text {
                text: text.to_owned(),
            }],
            steer: Some(steer),
            origin: None,
            about: None,
        });
    }

    /// What each steer of session `id` carried, refused or not, oldest
    /// first.
    pub fn steers(&self, id: &str) -> Vec<Prompt> {
        let state = self.service.lock();
        state.steers.received.get(id).cloned().unwrap_or_default()
    }
}
