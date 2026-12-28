//! What the daemon makes of `rho/session/steer`. It reads a steer's
//! attachments and names `steer_attachments`, unless
//! [`FakeDaemon::steer_with_text_alone`] has it act as a rho from before
//! that feature: then it refuses a steer with attachments, as rho-protocol's
//! default for such a daemon does, so a client that sends them anyway fails
//! loudly. [`FakeDaemon::steers`] lists what each steer carried, refused or
//! not.

use std::collections::HashMap;

use rho_protocol::{ContentBlock, ErrorCode, RpcError, SessionSteerQuery, SteerId};

use super::FakeDaemon;
use crate::Prompt;

/// The steers the daemon received.
#[derive(Debug, Default)]
pub(super) struct FakeSteers {
    /// Sequence for naming new steers; a retry reuses its original ID.
    sequence: u64,
    /// Whether it acts as a rho from before `steer_attachments`.
    text_alone: bool,
    /// Whether a busy session's messages are refused, not kept.
    no_queue: bool,
    /// What each carried, by session, oldest first.
    received: HashMap<String, Vec<Prompt>>,
}

impl FakeSteers {
    /// Whether it reads a steer's attachments, and names
    /// `steer_attachments` in its hello.
    pub(super) fn reads_attachments(&self) -> bool {
        !self.text_alone
    }

    /// Whether it keeps a busy session's messages, and names
    /// `prompt_queue`, which came after `steer_attachments`.
    pub(super) fn keeps_queue(&self) -> bool {
        self.reads_attachments() && !self.no_queue
    }

    pub(super) fn record(&mut self, query: &SessionSteerQuery) {
        let session = query.params.session.as_str().to_owned();
        self.received
            .entry(session)
            .or_default()
            .push(Prompt::from_wire(&user_content(query)));
    }

    /// Names a new steer.
    ///
    /// # Errors
    ///
    /// `InvalidParams` for attachments, while it steers with text alone.
    pub(super) fn name(&mut self, query: &SessionSteerQuery) -> Result<SteerId, RpcError> {
        if self.text_alone && !query.attachments.is_empty() {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "this daemon steers with text alone",
            ));
        }
        self.sequence += 1;
        Ok(SteerId::new(format!("steer-{}", self.sequence)))
    }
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
    /// Has the daemon act as a rho from before `steer_attachments`: its
    /// hellos don't name it, and it refuses a steer with attachments.
    pub fn steer_with_text_alone(&self) {
        self.service.lock().steers.text_alone = true;
    }

    /// Has the daemon act as a rho from before `prompt_queue`: its hellos
    /// don't name it, and it refuses a busy session's prompt.
    pub fn keep_no_queue(&self) {
        self.service.lock().steers.no_queue = true;
    }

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
        let turn = session.turn.as_mut().expect("a turn");
        let steer = turn.queued.remove(0);
        session.publish(rho_protocol::SessionEvent::UserMessage {
            message: rho_protocol::MessageId::new(format!("u-{steer}")),
            content: vec![ContentBlock::Text {
                text: text.to_owned(),
            }],
            steer: Some(steer),
        });
    }

    /// What each steer of session `id` carried, refused or not, oldest
    /// first.
    pub fn steers(&self, id: &str) -> Vec<Prompt> {
        let state = self.service.lock();
        state.steers.received.get(id).cloned().unwrap_or_default()
    }
}
