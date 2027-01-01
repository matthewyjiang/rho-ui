//! What the daemon makes of `rho/session/steer`. It reads a steer's
//! attachments and names `steer_attachments`, unless
//! [`FakeDaemon::steer_with_text_alone`] has it act as a rho from before
//! that feature: then it refuses a steer with attachments, as rho-protocol's
//! default for such a daemon does, so a client that sends them anyway fails
//! loudly. [`FakeDaemon::steers`] lists what each steer carried, refused or
//! not.

use std::collections::HashMap;

use rho_protocol::{ContentBlock, DaemonFeature, ErrorCode, RpcError, SessionSteerQuery, SteerId};

use super::FakeDaemon;
use crate::Prompt;

/// Successive versions of prompt support, oldest first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Support {
    Text,
    Attachments,
    Queue,
    Steers,
    About,
    #[default]
    SendNow,
}

/// The steers the daemon received.
#[derive(Debug, Default)]
pub(super) struct FakeSteers {
    /// Sequence for naming new steers; a retry reuses its original ID.
    sequence: u64,
    support: Support,
    /// What each carried, by session, oldest first.
    received: HashMap<String, Vec<Prompt>>,
}

impl FakeSteers {
    fn through(&mut self, support: Support) {
        self.support = self.support.min(support);
    }

    /// Whether it reads a steer's attachments, and names
    /// `steer_attachments` in its hello.
    pub(super) fn reads_attachments(&self) -> bool {
        self.support >= Support::Attachments
    }

    /// Whether it keeps a busy session's messages, and names
    /// `prompt_queue`, which came after `steer_attachments`.
    pub(super) fn keeps_queue(&self) -> bool {
        self.support >= Support::Queue
    }

    /// Whether its queue keeps a message until the turn under way reads it,
    /// and it names `prompt_steers`, which came after `prompt_queue`.
    pub(super) fn keeps_steers(&self) -> bool {
        self.support >= Support::Steers
    }

    pub(super) fn reads_about(&self) -> bool {
        self.support >= Support::About
    }

    /// The features it names in its hello.
    pub(super) fn features(&self) -> impl Iterator<Item = DaemonFeature> {
        let named = [
            (self.reads_attachments(), DaemonFeature::SteerAttachments),
            (self.keeps_queue(), DaemonFeature::PromptQueue),
            (self.keeps_steers(), DaemonFeature::PromptSteers),
            (self.reads_about(), DaemonFeature::PromptAbout),
            (self.support >= Support::SendNow, DaemonFeature::SendNow),
        ];
        (named.into_iter()).filter_map(|(names, feature)| names.then_some(feature))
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
        if !self.reads_attachments() && !query.attachments.is_empty() {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "this daemon steers with text alone",
            ));
        }
        self.sequence += 1;
        Ok(SteerId::new(format!("steer-{}", self.sequence)))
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
    /// Has the daemon act as a rho from before `steer_attachments`: its
    /// hellos don't name it, and it refuses a steer with attachments.
    pub fn steer_with_text_alone(&self) {
        self.service.lock().steers.through(Support::Text);
    }

    /// Has the daemon act as a rho from before `prompt_queue`: its hellos
    /// don't name it, and it refuses a busy session's prompt.
    pub fn keep_no_queue(&self) {
        self.service.lock().steers.through(Support::Attachments);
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

    /// Has the daemon act as a rho from before `prompt_steers`: its hellos
    /// don't name it, and a message kept with it runs as a turn of its own.
    pub fn keep_no_steers(&self) {
        self.service.lock().steers.through(Support::Queue);
    }

    /// Advertise queue and steer support but not reactions or replies.
    pub fn without_prompt_about(&self) {
        self.service.lock().steers.through(Support::Steers);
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
        });
    }

    /// What each steer of session `id` carried, refused or not, oldest
    /// first.
    pub fn steers(&self, id: &str) -> Vec<Prompt> {
        let state = self.service.lock();
        state.steers.received.get(id).cloned().unwrap_or_default()
    }
}
