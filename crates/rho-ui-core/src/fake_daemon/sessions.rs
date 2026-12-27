//! The calls the prompt "sessions" makes: one `sessions` call of each kind
//! a lead makes, with the cards rho's daemon draws for them. Each call that
//! acted on one session names it ([`ToolContent::Session`]), as rho does:
//! [`WORKER`], which the test starts first
//! ([`super::FakeDaemon::start_session`]).

use rho_protocol::{
    display::{ToolBody, ToolFact, ToolFamily, ToolHeader},
    methods::{SessionCall, SessionId, SessionRef},
    SessionEvent, ToolCallId, ToolCallUpdate, ToolContent, ToolKind, ToolStatus,
};

use super::{card, text, FakeSession};

/// The session the prompt "sessions"'s calls act on.
pub const WORKER: &str = "worker-1";

/// [`WORKER`]'s title, as the calls' cards name it.
pub const WORKER_TITLE: &str = "Fix fold jump";

/// One `sessions` call: its action, how it ended, its card's header and
/// facts, its body, and whether it acted on [`WORKER`].
struct Call {
    action: &'static str,
    status: ToolStatus,
    header: (&'static str, String),
    facts: Vec<ToolFact>,
    body: &'static [&'static str],
    names_worker: bool,
}

impl Call {
    /// A call that acted on [`WORKER`] and ended well, headed `header`.
    fn on_worker(
        action: &'static str,
        header: (&'static str, String),
        facts: Vec<ToolFact>,
    ) -> Self {
        Self {
            action,
            status: ToolStatus::Completed,
            header,
            facts,
            body: &[],
            names_worker: true,
        }
    }

    fn with_body(self, body: &'static [&'static str]) -> Self {
        Self { body, ..self }
    }
}

fn meta(text: &str) -> ToolFact {
    ToolFact::Meta {
        text: text.to_owned(),
    }
}

/// The calls, in order: as a lead lists its sessions, starts a worker,
/// prompts it and waits for its answer, steers it, finds it waiting on a
/// question and answers it, stops its turn, reads its transcript, searches
/// history, and fails to prompt a session that is busy.
fn calls() -> Vec<Call> {
    let worker = |verb| (verb, WORKER_TITLE.to_owned());
    let answer = "The fold jump came from measuring rows before their text loaded.";
    vec![
        Call {
            action: "list",
            status: ToolStatus::Completed,
            header: ("listed", "2 sessions".to_owned()),
            facts: vec![meta("1 running · 1 idle")],
            body: &[
                "running  worker-1  Fix fold jump      rho-ui",
                "idle     s1        first              rho-ui",
            ],
            names_worker: false,
        },
        Call::on_worker(
            "new",
            (
                "started",
                "\"Fix the fold jump in the transcript\"".to_owned(),
            ),
            vec![meta("worker-1 · rho-ui")],
        ),
        Call::on_worker(
            "prompt",
            worker("prompted"),
            vec![meta("\"Now add a test for it.\"")],
        ),
        Call::on_worker(
            "wait",
            ("waited", format!("{WORKER_TITLE} · completed")),
            vec![meta(answer)],
        )
        .with_body(&[
            "The fold jump came from measuring rows before their text loaded.",
            "",
            "Rows now keep their measured height until the text is in, and",
            "`fold_keeps_its_place` covers it.",
        ]),
        Call::on_worker(
            "steer",
            worker("steered"),
            vec![meta("\"Keep the diff small.\"")],
        ),
        Call::on_worker(
            "wait",
            ("waited", format!("{WORKER_TITLE} · needs an answer")),
            vec![meta("asks \"Branch\" · 1 question · request 7")],
        )
        .with_body(&[
            "Branch: Which branch should the fix go on?",
            "  • main (default)",
            "  • fold-fix",
        ]),
        Call::on_worker("answer", worker("answered"), vec![meta("Branch: main")]),
        Call::on_worker(
            "cancel",
            worker("cancelled"),
            vec![meta("its turn was asked to stop")],
        ),
        Call::on_worker(
            "read",
            worker("read"),
            vec![meta("transcript · chars 0–212 of 5400 · more available")],
        )
        .with_body(&[
            "user: Fix the fold jump in the transcript",
            "agent: Looking at how rows are measured.",
        ]),
        Call {
            action: "search",
            status: ToolStatus::Completed,
            header: ("searched", "\"fold jump\"".to_owned()),
            facts: vec![meta("2 sessions · 3 matches")],
            body: &["Fix fold jump · 2 matches", "first · 1 match"],
            names_worker: false,
        },
        Call {
            action: "prompt",
            status: ToolStatus::Failed,
            header: ("prompted", "s1".to_owned()),
            facts: vec![ToolFact::Error {
                text: "session already has a turn in progress".to_owned(),
            }],
            body: &[],
            names_worker: false,
        },
    ]
}

impl FakeSession {
    /// The prompt "sessions"'s calls ([`calls`]), as calls `{id}-0`,
    /// `{id}-1`, and so on.
    pub(super) fn sessions_calls(&mut self, id: &str) {
        for (n, call) in calls().into_iter().enumerate() {
            let (verb, target) = call.header;
            let mut shown = card(
                call.status,
                ToolFamily::Default,
                ToolHeader::status_first(verb, target),
            )
            .with_facts(call.facts);
            if !call.body.is_empty() {
                let lines = call.body.iter().map(|line| (*line).to_owned()).collect();
                shown = shown.with_body(ToolBody::Lines(lines));
            }
            // What the model read, which the cards stand in for.
            let mut content = vec![text(&format!("{{\"action\":\"{}\"}}", call.action))];
            if call.names_worker {
                // As rho says it: `new` started the worker; the rest act on
                // it.
                let how = if call.action == "new" {
                    SessionCall::Started
                } else {
                    SessionCall::Named
                };
                let named = SessionRef::new(SessionId::new(WORKER)).called(how);
                content.push(ToolContent::Session(named));
            }
            let to = if call.names_worker { WORKER } else { "s1" };
            self.publish(SessionEvent::tool_call(ToolCallUpdate {
                id: ToolCallId::new(format!("{id}-{n}")),
                title: Some(format!("sessions({})", call.action)),
                kind: Some(ToolKind::Other),
                status: Some(call.status),
                raw_input: Some(serde_json::json!({
                    "action": call.action, "session": to, "prompt": "Go on.",
                    "answers": {"Branch": ["main"]},
                })),
                content: Some(content),
                locations: None,
                display: Some(shown.into()),
            }));
        }
    }
}
