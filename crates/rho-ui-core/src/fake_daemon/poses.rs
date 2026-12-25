//! Puts the fake's sessions in the states a lead's tree shows, lead →
//! orchestrator → workers, without driving a turn for each:
//! [`FakeDaemon::pose`], [`FakeDaemon::finish`],
//! [`FakeDaemon::set_prompted_by`] and [`FakeDaemon::set_agent`].

use std::path::PathBuf;
use std::time::{Duration, Instant};

use rho_protocol::{
    ApprovalAsk, ApprovalSource, Ask, InputAsker, InputRequest, InputRequestId, JobState,
    Operation, PromptedBy, QuestionAsk, SessionEvent, SessionId,
};

use super::FakeDaemon;

/// What [`FakeDaemon::pose`] puts a session in.
#[derive(Clone, Copy, Debug)]
pub enum Pose<'a> {
    /// A turn runs.
    Working,
    /// Its turn asks the person this question.
    Question(&'a str),
    /// Its turn asks this question, which the session that started it
    /// holds, as rho 3.12 names it.
    AsksStarter(&'a str),
    /// Its turn asks the person to approve running this command.
    Approval(&'a str),
    /// Its turn asks the person to approve acting on another session.
    Control(FakeControl<'a>),
}

/// What an agent's `sessions` tool asks to do to another session, as rho
/// sends it.
#[derive(Clone, Copy, Debug)]
pub struct FakeControl<'a> {
    /// The action's name on the wire, such as `new`.
    pub action: &'a str,
    /// The session it acts on; `None` for one it starts.
    pub session: Option<&'a str>,
    /// That session's folder.
    pub workspace: &'a str,
    /// What it sends.
    pub text: Option<&'a str>,
    /// Rho's own line.
    pub reason: &'a str,
}

impl FakeDaemon {
    /// Makes session `id` run as agent `agent`, as the job list names it.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`: the test has a bug.
    pub fn set_agent(&self, id: &str, agent: &str) {
        let mut state = self.service.lock();
        let session = state.sessions.get_mut(id).expect("a session of the test's");
        agent.clone_into(&mut session.agent);
    }

    /// Says `by` is behind session `id`'s turn, the one under way or the
    /// next.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`: the test has a bug.
    pub fn set_prompted_by(&self, id: &str, by: PromptedBy) {
        let mut state = self.service.lock();
        let session = state.sessions.get_mut(id).expect("a session of the test's");
        session.prompted_by = Some(by);
    }

    /// Puts session `id` in `pose`, in a turn of its own.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`: the test has a bug.
    pub fn pose(&self, id: &str, pose: Pose<'_>) {
        let mut state = self.service.lock();
        let turn = state.next_turn();
        let session = state.sessions.get_mut(id).expect("a session of the test's");
        let question = |title: &str| {
            Ask::Question(QuestionAsk {
                title: title.to_owned(),
                reason: None,
                questions: super::questions(),
            })
        };
        let approval = |tool: &str, operation, reason: &str| {
            Ask::Approval(ApprovalAsk {
                source: ApprovalSource::BuiltInTool {
                    name: tool.to_owned(),
                },
                operation,
                reason: reason.to_owned(),
            })
        };
        let starter = session.parent.as_deref().map(SessionId::new);
        let (ask, held_by) = match pose {
            Pose::Working => {
                session.turn = Some(turn);
                session.state(JobState::Running);
                return;
            }
            Pose::Question(title) => (question(title), None),
            Pose::AsksStarter(title) => (question(title), starter),
            Pose::Approval(command) => {
                let operation = Operation::RunProcess {
                    program: PathBuf::from(command.split(' ').next().unwrap_or(command)),
                    args: Vec::new(),
                    shell_command: Some(command.to_owned()),
                    cwd: session.cwd.clone(),
                };
                (approval("bash", operation, "a test's"), None)
            }
            Pose::Control(control) => {
                let operation = Operation::ControlSession {
                    action: serde_json::from_value(control.action.into())
                        .expect("any name reads as an action"),
                    session: control.session.map(SessionId::new),
                    workspace: control.workspace.into(),
                    text: control.text.map(str::to_owned),
                };
                (approval("sessions", operation, control.reason), None)
            }
        };
        let mut request = InputRequest {
            id: InputRequestId(turn.number),
            ask,
            tool_call: None,
            timeout: None,
            asker: InputAsker::Turn,
            subagent: None,
            told_starter: false,
            held_by: None,
        };
        request.set_held_by(held_by);
        session.turn = Some(super::Turn {
            input: Some(request.clone()),
            ..turn
        });
        session.state(JobState::Running);
        session.publish(SessionEvent::InputRequested {
            request: Box::new(request),
        });
        session.state(JobState::WaitingForInput);
    }

    /// Session `id` was last active, and its state last changed, `ago`: what
    /// its row says of that stays the same however long a test takes.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`: the test has a bug.
    pub fn active_ago(&self, id: &str, ago: Duration) {
        let mut state = self.service.lock();
        let session = state.sessions.get_mut(id).expect("a session of the test's");
        session.updated_at = super::unix_now() - ago.as_secs();
        if session.state_changed.is_some() {
            session.state_changed = Some(session.updated_at);
        }
    }

    /// Session `id`'s turn has run for `ran` by now.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`, or no turn of it runs: the test
    /// has a bug.
    pub fn ran_for(&self, id: &str, ran: Duration) {
        let mut state = self.service.lock();
        let session = state.sessions.get_mut(id).expect("a session of the test's");
        let turn = session.turn.as_mut().expect("a turn runs");
        // No instant is from before the machine started, on Windows.
        (turn.began, turn.ran) = (Instant::now(), ran);
    }

    /// Ends session `id`'s turn that `pose(Pose::Working)` started,
    /// answered, and saves the session now, as rho does at a turn's end.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`, or no turn of it runs: the test
    /// has a bug.
    pub fn finish(&self, id: &str) {
        let mut state = self.service.lock();
        let date = state.next_date();
        let session = state.sessions.get_mut(id).expect("a session of the test's");
        assert!(session.turn.is_some(), "{id} runs no turn to finish");
        session.updated_at = date;
        session.answer(&format!("{id}-m{date}"), "Done.");
    }
}
