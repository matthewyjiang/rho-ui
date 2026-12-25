//! The calls that start a session's children, as rho's tools make them:
//! the prompt "subagent"'s `agent` call, which links the subagent it starts
//! once it returns, and the card that delivers the subagent's result,
//! which names it; and the `sessions` call that starts a session. A
//! parent's follow-up of its subagent runs the subagent's session again.
//! As with rho, each run of a subagent has a job, and so have, together,
//! the turns clients prompt in its session, which stays loaded after them
//! until [`FakeDaemon::unload`].

use rho_protocol::{
    display::{
        NotificationCard, NotificationDelivery, NotificationId, NotificationInfo, NotificationItem,
        NotificationOutcome, NotificationPreview, NotificationSubject, NotificationTone,
        NotificationUrgency, NotificationVisibility, ToolBody, ToolFamily, ToolHeader,
    },
    methods::{JobKind, SessionCall, SessionId, ToolCallId},
    CardTone, DetachReason, JobState, SessionRef, SubagentRef, ToolContent, ToolKind, ToolStatus,
    TurnError, TurnErrorKind, TurnOutcome,
};

use super::{
    card, text, Card, FakeDaemon, FakeSession, SUBAGENT_AGENT, SUBAGENT_TASK, WORKFLOW_ERROR,
};
use crate::SessionId as UiSessionId;

/// The session the prompt "agents" starts on Claude Code.
pub const AGENTS_SESSION: &str = "w1";

/// [`AGENTS_SESSION`]'s title.
pub const AGENTS_SESSION_TITLE: &str = "Port the tokenizer to logos";

impl FakeSession {
    /// Calls `agent`, as call `call`, to run [`SUBAGENT_TASK`] in the
    /// background as run `run`, which writes session `child`: the call
    /// returns at once, naming the run, shown as its task.
    pub(super) fn delegate(&mut self, call: &str, run: &str, child: &str) {
        let shown = card(
            ToolStatus::Completed,
            ToolFamily::Agent,
            ToolHeader::status_first(SUBAGENT_AGENT, "running in background"),
        )
        .with_body(ToolBody::Lines(vec![SUBAGENT_TASK.to_owned()]));
        let started = SubagentRef::new(run, Some(SessionId::new(child))).titled(SUBAGENT_TASK);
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
                ToolContent::Session(
                    SessionRef::new(SessionId::new(child)).called(SessionCall::Started),
                ),
            ],
            shown,
        );
    }
}

/// The card that delivers subagent run `run`'s result, `body`, from
/// session `child`, as rho sends it: its markdown opens with the card's
/// routing line, which the typed card keeps apart.
pub(super) fn result_card(run: &str, child: &str, body: &str) -> Card {
    let title = format!("Completed · {SUBAGENT_TASK}");
    let display = NotificationCard {
        title: title.clone(),
        sender: SUBAGENT_AGENT.to_owned(),
        recipient: "parent".to_owned(),
        delivery: NotificationDelivery::Received,
        tone: NotificationTone::Success,
        preview: NotificationPreview::default(),
        visibility: NotificationVisibility::default(),
        reference: Some(run.to_owned()),
        subtitle: None,
        body: body.to_owned(),
        output: None,
        details: Vec::new(),
    };
    let routed = format!("{SUBAGENT_AGENT} → parent · {run}\n{body}");
    Card {
        about: Some(result_info(run, child, &title)),
        display: Some(Box::new(display)),
        ..Card::new(&title, &routed, CardTone::Neutral)
    }
}

/// What the card titled `title` that delivers subagent run `run`'s result,
/// from session `child`, is about.
fn result_info(run: &str, child: &str, title: &str) -> Box<NotificationInfo> {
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

/// The jobs rho lists for a session: the one its last turn ran in, whose
/// state is the session's, and those before it, at rest. Only a subagent's
/// session has more than one: one for each run, and one of its own.
#[derive(Debug)]
pub(super) struct SessionJobs {
    kind: JobKind,
    /// Its place among the session's jobs, oldest first.
    place: usize,
    resting: Vec<RestingJob>,
    /// Whether a subagent's session is loaded between turns.
    loaded: bool,
}

/// A job another has run in since.
#[derive(Debug)]
pub(super) struct RestingJob {
    pub(super) kind: JobKind,
    pub(super) place: usize,
    pub(super) state: JobState,
    pub(super) changed: u64,
}

impl Default for SessionJobs {
    fn default() -> Self {
        Self {
            kind: JobKind::Session,
            place: 0,
            resting: Vec::new(),
            loaded: false,
        }
    }
}

impl SessionJobs {
    /// Those of a subagent's session whose first run starts.
    pub(super) fn of_a_run() -> Self {
        Self {
            kind: JobKind::Subagent,
            ..Self::default()
        }
    }

    pub(super) fn kind(&self) -> JobKind {
        self.kind
    }

    pub(super) fn place(&self) -> usize {
        self.place
    }

    pub(super) fn resting(&self) -> &[RestingJob] {
        &self.resting
    }

    /// Whether the last turn was a subagent's run.
    pub(super) fn is_run(&self) -> bool {
        self.kind == JobKind::Subagent
    }

    pub(super) fn unload(&mut self) {
        self.loaded = false;
    }

    pub(super) fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// `now`, or later than any job at rest changed: tests change several
    /// within one second.
    pub(super) fn after_resting(&self, now: u64) -> u64 {
        let changed = self.resting.iter().map(|job| job.changed).max();
        changed.map_or(now, |changed| now.max(changed + 1))
    }

    /// Goes on in a job of `kind`, leaving the last one at rest in `state`
    /// since `changed`: in a new job, but in the session's own if it has
    /// one.
    fn go_on(&mut self, kind: JobKind, state: JobState, changed: u64) {
        self.resting.push(RestingJob {
            kind: self.kind,
            place: self.place,
            state,
            changed,
        });
        let own = (self.resting.iter())
            .position(|job| kind == JobKind::Session && job.kind == JobKind::Session);
        self.place = match own {
            Some(ix) => self.resting.remove(ix).place,
            None => self.resting.len(),
        };
        self.kind = kind;
    }
}

impl FakeDaemon {
    /// Runs subagent session `child` again, as its parent's follow-up of
    /// the subagent does: a run writes it until
    /// [`Self::end_subagent_follow_up`], so a client can't attach to it
    /// meanwhile.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `child`, or has it loaded still, when
    /// rho refuses the follow-up: the test has a bug.
    pub fn follow_up_subagent(&self, child: &UiSessionId) {
        let mut state = self.service.lock();
        let turn = state.next_turn();
        let session = state.session_mut(child);
        assert!(!session.jobs.loaded, "{child} is loaded: unload it first");
        session.runs_in(JobKind::Subagent);
        session.turn = Some(turn);
        session.state(JobState::Running);
    }

    /// Ends the run [`Self::follow_up_subagent`] began in `child`, which
    /// answers, and ends the observes of its session as its daemon unloads
    /// it.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `child`: the test has a bug.
    pub fn end_subagent_follow_up(&self, child: &UiSessionId) {
        self.service
            .lock()
            .session_mut(child)
            .end_run("sub-m3", "Looked further.");
    }

    /// Fails the run [`Self::follow_up_subagent`] began in `child`, and ends
    /// the observes of its session, as [`Self::end_subagent_follow_up`]
    /// does.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `child`: the test has a bug.
    pub fn fail_subagent_follow_up(&self, child: &UiSessionId) {
        let mut state = self.service.lock();
        let session = state.session_mut(child);
        let error = TurnError {
            kind: TurnErrorKind::Other,
            message: WORKFLOW_ERROR.to_owned(),
        };
        session.end_turn(TurnOutcome::Failed { error }, JobState::Failed);
        session.run_over();
    }
}

impl FakeSession {
    /// Saves the session, a prompt taken at `date`: in a subagent's whose
    /// run ended, from here on its own.
    pub(super) fn prompted(&mut self, date: u64) {
        self.saved = true;
        self.updated_at = date;
        if self.subagent {
            self.jobs.loaded = true;
            if self.jobs.is_run() {
                self.runs_in(JobKind::Session);
            }
        }
    }

    /// Has the next turn run in a job of `kind`.
    fn runs_in(&mut self, kind: JobKind) {
        let changed = self.state_changed.unwrap_or(self.updated_at);
        self.jobs.go_on(kind, self.state, changed);
    }

    /// Ends a subagent's run, which answers `text` as message `message`,
    /// and the observes of its session, as its daemon unloads it.
    pub(super) fn end_run(&mut self, message: &str, text: &str) {
        self.answer(message, text);
        self.run_over();
    }

    /// Ends the observes of the session, as its daemon unloads it once a run
    /// ended.
    fn run_over(&mut self) {
        for publisher in self.publishers.drain(..) {
            publisher.close(DetachReason::NotLoaded);
        }
    }
}
