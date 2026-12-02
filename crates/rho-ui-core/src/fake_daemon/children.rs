//! The calls that start a session's children, as rho's tools make them:
//! the prompt "subagent"'s `agent` call, which links the subagent it starts
//! once it returns, and the card that delivers the subagent's result,
//! which names it; and the `sessions` call that starts a session.

use rho_protocol::{
    display::{
        NotificationId, NotificationInfo, NotificationItem, NotificationOutcome,
        NotificationSubject, NotificationTone, NotificationUrgency, ToolBody, ToolFamily,
        ToolHeader,
    },
    methods::{SessionId, ToolCallId},
    SessionRef, SubagentRef, ToolContent, ToolKind, ToolStatus,
};

use super::{card, text, FakeSession, SUBAGENT_AGENT, SUBAGENT_TASK};

/// The session the prompt "agents" starts on Claude Code.
pub const AGENTS_SESSION: &str = "w1";

/// [`AGENTS_SESSION`]'s title.
pub const AGENTS_SESSION_TITLE: &str = "Port the tokenizer to logos";

impl FakeSession {
    /// Calls `agent`, as call `call`, to run [`SUBAGENT_TASK`] in the
    /// background as run `run`, which writes session `child`: the call
    /// returns at once, naming the run.
    pub(super) fn delegate(&mut self, call: &str, run: &str, child: &str) {
        let shown = card(
            ToolStatus::Completed,
            ToolFamily::Agent,
            ToolHeader::status_first(SUBAGENT_AGENT, "running in background"),
        )
        .with_body(ToolBody::Lines(vec![SUBAGENT_TASK.to_owned()]));
        let started = SubagentRef::new(run, Some(SessionId::new(child)));
        self.tool(
            &ToolCallId::new(call),
            ("agent", ToolKind::Other),
            ToolStatus::Completed,
            vec![
                text(&format!("Started {run} in the background.")),
                ToolContent::Subagent(started),
            ],
            shown,
        );
    }
}

impl FakeSession {
    /// Calls `sessions`, as call `call`, to start session `child`, titled
    /// `title`: the call names it once it returns.
    pub(super) fn start_through_sessions(&mut self, call: &str, child: &str, title: &str) {
        let shown = card(
            ToolStatus::Completed,
            ToolFamily::Default,
            ToolHeader::status_first("started", title),
        );
        self.tool(
            &ToolCallId::new(call),
            ("new session", ToolKind::Other),
            ToolStatus::Completed,
            vec![
                text(&format!("{{\"session\":\"{child}\"}}")),
                ToolContent::Session(SessionRef::new(SessionId::new(child))),
            ],
            shown,
        );
    }
}

/// What the card titled `title` that delivers subagent run `run`'s result,
/// from session `child`, is about.
pub(super) fn result_info(run: &str, child: &str, title: &str) -> Box<NotificationInfo> {
    let subject = NotificationSubject::Subagent {
        run: run.to_owned(),
        session: Some(SessionId::new(child)),
    };
    let item = NotificationItem::new(
        NotificationOutcome::Completed,
        NotificationUrgency::Notable,
        NotificationTone::Success,
        subject.clone(),
        title,
    );
    Box::new(NotificationInfo::new(
        NotificationId::new(format!("n-{run}")),
        NotificationUrgency::Notable,
        subject,
        vec![item],
    ))
}
