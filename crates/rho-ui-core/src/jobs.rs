//! What the daemon's job list (`rho/job/list`) says, with every session's
//! background work (`rho/session/background/list`): which sessions have
//! work under way, for the sidebar, and the subagent and workflow runs each
//! session started. A session's own background list names its runs; the
//! job list adds what that lacks: where a queued run waits, why a failed
//! one failed, and the agent runs a run started in turn, such as a
//! workflow's agent nodes.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};

use rho_protocol::{
    Ask, BackgroundItem, Budget, InputAsker, JobId, JobKind, JobState, JobSummary,
    ListedSessionBackground, MachineStarter, PromptedBy, SessionActivity, SessionAddress,
    SessionId as WireSessionId, SessionSeen,
};

use crate::{
    background::{BackgroundId, BackgroundKind},
    child::{Child, Listed},
    daemon::SessionId,
    input::InputRequest,
    leads::Kind,
    runtime::Runtime,
};

/// The daemon's jobs at one moment: read once with [`crate::Daemon::jobs`],
/// or as a [`crate::JobFeed`] keeps them current.
#[derive(Clone, Debug, Default)]
pub struct Jobs {
    /// The sessions with work under way, whichever client started them,
    /// and the subagents whose ended runs the daemon still lists.
    pub active: Vec<Job>,
    /// What each child session in the listing is to the session that
    /// started it, at work or at rest: a session at rest has no
    /// [`Self::active`] job, but its job still says.
    pub children: HashMap<SessionId, Child>,
    /// How each session's last turn stands, as the latest job of its turns
    /// says, at work or at rest.
    pub last_turns: HashMap<SessionId, LastTurn>,
    /// The Discord channel each session of the machine's bot answers in, by
    /// id, at work or at rest.
    pub bot_channels: HashMap<SessionId, String>,
    /// The runs each session started.
    pub runs: Runs,
}

impl Jobs {
    /// `jobs` is the whole job listing, and `background` each loaded
    /// session's background work, empty from a daemon that can't list it or
    /// whose jobs say that no session waits.
    /// Only work the session waits on counts: a service it keeps running
    /// doesn't, nor work from a daemon that doesn't say. Work that ended
    /// doesn't either, though the daemon may not have started the turn
    /// that gives the model its result yet: a listing between the two can
    /// show the session at rest until the next one shows that turn.
    pub(crate) fn from_list(jobs: Vec<JobSummary>, background: &[ListedSessionBackground]) -> Self {
        let mut children = HashMap::new();
        let active = Job::from_list(&jobs, &awaiting(&jobs, background), &mut children);
        Self {
            active,
            children,
            last_turns: last_turns(&jobs),
            bot_channels: (jobs.iter())
                .filter_map(|job| Some((job.session.clone()?.into(), job.bot_channel.clone()?)))
                .collect(),
            runs: Runs::from_list(jobs),
        }
    }
}

/// How a session's last turn stands. A turn that starts clears all of it
/// but [`Self::prompted_by`], which is then its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LastTurn {
    /// When it ended and when a person last saw the session since, which
    /// say whether it is Done ([`SessionSeen::ended_unseen`]). Empty from a
    /// daemon before rho 3.14, whose sessions are never Done.
    pub seen: SessionSeen,
    /// Whether it failed. One someone stopped didn't.
    pub failed: bool,
    /// Who is behind it, or the turn under way, and so waits on what it
    /// answers. It may become [`PromptedBy::Person`] until the turn ends,
    /// and never changes back. `None` from a daemon before rho 3.28, and
    /// for a turn one ran.
    pub prompted_by: Option<PromptedBy>,
}

impl LastTurn {
    /// Whether a person is behind it, and waits on what it answers.
    pub fn is_persons(&self) -> bool {
        self.prompted_by == Some(PromptedBy::Person)
    }

    /// Whether its daemon says that no person is behind it, in a kind this
    /// core knows or not. A person's turn stays theirs, so after one this
    /// is another turn.
    pub fn is_anothers(&self) -> bool {
        self.prompted_by.is_some_and(|by| by != PromptedBy::Person)
    }

    fn of(job: &JobSummary) -> Self {
        let failed = match job.state {
            JobState::Failed | JobState::TimedOut => true,
            // The daemon stopped first. After a restart rho continues the
            // turn of a session a person opened, once a client attaches,
            // but not of one started through session control. The listing
            // doesn't say which turns it will continue.
            JobState::Interrupted => {
                job.grant_limit.is_some()
                    || job.parent_address.is_some()
                    || job.started_by_machine.is_some()
                    || matches!(Listed::of(job), Some(Listed::Child(_)))
            }
            _ => false,
        };
        Self {
            seen: job.seen,
            failed,
            prompted_by: job.prompted_by,
        }
    }
}

/// The job that says what each subagent's session does. It has one for each
/// run and one of its own, which keeps its place in `jobs` through later
/// turns: the one under way tells, else the one that changed last. Its own
/// tells nothing while idle, as before its first turn and after a rewind.
fn telling_jobs(jobs: &[JobSummary]) -> HashMap<&WireSessionId, &JobSummary> {
    let rank = |job: &JobSummary| {
        let idle = job.kind == JobKind::Session && job.state == JobState::Idle;
        (Listed::is_subagent_at_work(job), !idle, job.updated_at)
    };
    let mut telling: HashMap<&WireSessionId, &JobSummary> = HashMap::new();
    for job in jobs.iter().filter(|job| Listed::is_subagents(job)) {
        let Some(session) = &job.session else {
            continue;
        };
        if telling
            .get(session)
            .is_none_or(|told| rank(told) <= rank(job))
        {
            telling.insert(session, job);
        }
    }
    telling
}

/// Each session's [`LastTurn`] in `jobs`, a whole listing, from the
/// latest job of its turns, as the daemon orders them.
fn last_turns(jobs: &[JobSummary]) -> HashMap<SessionId, LastTurn> {
    let mut latest: HashMap<&WireSessionId, &JobSummary> = HashMap::new();
    for job in jobs.iter().filter(|job| job.kind == JobKind::Session) {
        let Some(session) = &job.session else {
            continue;
        };
        let later = |last: &&JobSummary| (last.created_at, &last.id) < (job.created_at, &job.id);
        if latest.get(session).is_none_or(later) {
            latest.insert(session, job);
        }
    }
    latest
        .into_iter()
        .map(|(session, job)| (SessionId::from(session.clone()), LastTurn::of(job)))
        .collect()
}

/// Whether `job`'s session is settled, when its daemon says. One that isn't
/// may wait on another session's turn alone, or be about to settle.
pub(crate) fn activity(job: &JobSummary) -> Option<SessionActivity> {
    job.live.as_ref()?.activity
}

/// The sessions in `background`, every loaded session's background work,
/// that wait on some of it still running, unless their job in `jobs` says
/// by now that they are settled.
pub(crate) fn awaiting<'a>(
    jobs: &[JobSummary],
    background: &'a [ListedSessionBackground],
) -> HashSet<&'a WireSessionId> {
    let settled: HashSet<&WireSessionId> = jobs
        .iter()
        .filter(|job| activity(job).is_some_and(SessionActivity::is_settled))
        .filter_map(|job| job.session.as_ref())
        .collect();
    background
        .iter()
        .filter(|session| !settled.contains(&session.session))
        .filter(|session| {
            session
                .work
                .iter()
                .any(|listed| listed.work.status.is_running() && listed.awaited == Some(true))
        })
        .map(|session| &session.session)
        .collect()
}

/// What a session's job is doing, from `rho/job/list` and its background list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobActivity {
    /// A turn runs.
    Working,
    /// The session waits for a person: an approval or a question.
    Waiting,
    /// Its open requests are all questions a session holds, which answers
    /// them or passes them on ([`crate::InputRequest::holder`]).
    Asking,
    /// No turn runs, but background work a turn started still does: a
    /// subagent or workflow run the job list shows, or work its session
    /// waits on, such as a task process.
    Background,
    /// It waits for a slot in a concurrency budget: where, once the daemon
    /// places it.
    Queued(Option<QueuePlace>),
    /// A subagent's run is over, as the job list still shows it.
    Ended(RunEnd),
    /// Nothing of it runs, but a session it started works, itself or through
    /// others: a lead between turns. Only for a job that names its agent.
    Resting,
}

/// Where a queued job waits: its place in line in a concurrency budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueuePlace {
    /// 1 for the job that starts when the next slot frees.
    pub position: u32,
    /// How many runs the budget lets run at once.
    pub limit: u32,
    /// The budget it waits on.
    pub budget: QueueBudget,
}

impl QueuePlace {
    fn from_wire(place: rho_protocol::QueuePlace) -> Self {
        Self {
            position: place.position,
            limit: place.limit,
            budget: match place.budget {
                Budget::AgentConcurrency => QueueBudget::Agents,
                Budget::ClaudeAgentConcurrency => QueueBudget::ClaudeAgents,
                _ => QueueBudget::Other,
            },
        }
    }
}

/// The concurrency budget a queued job waits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueBudget {
    /// Every agent run the daemon hosts: `behavior.agent_concurrency`.
    Agents,
    /// Claude Code's runs, within [`Self::Agents`]:
    /// `RHO_CLAUDE_AGENT_CONCURRENCY` in the daemon's environment.
    ClaudeAgents,
    /// One a newer daemon names.
    Other,
}

/// How a subagent's run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunEnd {
    /// It finished by itself.
    Done,
    /// It failed, timed out, or the daemon stopped before it ended.
    Failed,
    /// Someone stopped it.
    Stopped,
}

/// A session with work under way in the daemon, whichever client started it.
#[derive(Clone, Debug)]
pub struct Job {
    session: SessionId,
    cwd: PathBuf,
    title: Option<String>,
    activity: JobActivity,
    turn_elapsed: Option<Duration>,
    parent: Option<SessionId>,
    parent_address: Option<SessionAddress>,
    started_by_machine: Option<MachineStarter>,
    kind: Option<Kind>,
    runtime: Option<Runtime>,
    updated: i64,
    waits_since: Option<i64>,
    person_requests: Vec<InputRequest>,
}

impl Job {
    /// The session the job runs. Pass to [`crate::Daemon::attach`] to
    /// follow it.
    pub fn session(&self) -> &SessionId {
        &self.session
    }

    /// The workspace the job runs in.
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// The session's title, once it has one.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// What the job is doing.
    pub fn activity(&self) -> JobActivity {
        self.activity
    }

    /// How long the turn under way has run, when the daemon says. It grows
    /// between two listings of the same job.
    pub fn turn_elapsed(&self) -> Option<Duration> {
        self.turn_elapsed
    }

    /// The session that started this one, which it folds under unless it is
    /// a lead ([`crate::session_list::Row::folds_under`]): a subagent's
    /// parent, when that is a session or another subagent; for a session
    /// started through session control, as rho's `sessions` tool does, the
    /// nearest session or subagent up its job's parents, as a workflow node
    /// that starts a session runs in its session's turn. It names a session
    /// that saved nothing yet too, which the saved list can't.
    pub fn parent(&self) -> Option<&SessionId> {
        self.parent.as_ref()
    }

    /// The session of another machine that started this one through
    /// session control (rho 3.16 on); [`Self::parent`] is then `None`.
    pub fn parent_address(&self) -> Option<&SessionAddress> {
        self.parent_address.as_ref()
    }

    /// The linked machine that started this one for an outside agent there,
    /// with no session of its own (rho 3.18 on); [`Self::parent`] and
    /// [`Self::parent_address`] are then `None`.
    pub fn started_by_machine(&self) -> Option<&MachineStarter> {
        self.started_by_machine.as_ref()
    }

    /// The kind of the session, by the agent the daemon says it runs as (rho
    /// 3.34). `None` for a subagent, which is no lead whatever agent it runs.
    pub fn kind(&self) -> Option<Kind> {
        self.kind
    }

    /// What runs its turns, when the daemon says (rho 3.10).
    pub fn runtime(&self) -> Option<Runtime> {
        self.runtime
    }

    /// When its state last changed, in Unix seconds: a session the saved
    /// list lacks, as a subagent's, is dated by it.
    pub fn updated(&self) -> i64 {
        self.updated
    }

    /// When the turn began to wait for the person, in Unix seconds on the
    /// daemon's clock; `None` where the daemon doesn't date it, as with a
    /// subagent's question, or one another session may have held first.
    pub fn waits_since(&self) -> Option<i64> {
        self.waits_since
    }

    /// The requests open on the session that wait on a person, oldest
    /// first ([`InputRequest::for_person`]): its turn's own and its
    /// subagents'. A question a session holds isn't one. A daemon before
    /// rho 3.11 lists none, though the job may be [`JobActivity::Waiting`].
    pub fn person_requests(&self) -> &[InputRequest] {
        &self.person_requests
    }

    /// Whether `other` is this job as an earlier or later listing would
    /// show it: everything but [`Self::turn_elapsed`] is the same. Two
    /// listings that differ only in elapsed time changed nothing to show.
    pub fn is_same_work(&self, other: &Job) -> bool {
        self.session == other.session
            && self.cwd == other.cwd
            && self.title == other.title
            && self.activity == other.activity
            && self.parent == other.parent
            && self.parent_address == other.parent_address
            && self.started_by_machine == other.started_by_machine
            && self.kind == other.kind
            && self.runtime == other.runtime
            && self.updated == other.updated
            && self.waits_since == other.waits_since
            && self.person_requests == other.person_requests
    }

    /// The sessions with work under way among `jobs`, a whole listing.
    /// `awaiting` holds the sessions whose background list says work they
    /// wait on runs.
    fn from_list(
        jobs: &[JobSummary],
        awaiting: &HashSet<&WireSessionId>,
        children: &mut HashMap<SessionId, Child>,
    ) -> Vec<Self> {
        // The jobs with background work: a subagent or workflow run names
        // the job that started it, and the background list names a session
        // that waits on work still running.
        let started: HashSet<&JobId> = jobs
            .iter()
            .filter(|job| job.kind != JobKind::Session && job.state.in_progress())
            .filter_map(|job| job.parent.as_ref())
            .chain(
                jobs.iter()
                    .filter(|job| job.session.as_ref().is_some_and(|id| awaiting.contains(id)))
                    .map(|job| &job.id),
            )
            .collect();
        let by_id: HashMap<&JobId, &JobSummary> = jobs.iter().map(|job| (&job.id, job)).collect();
        let mut above = HashSet::new();
        for job in jobs {
            let works = job.state.in_progress() || started.contains(&job.id);
            let mut next = job.parent.as_ref().filter(|_| works);
            while let Some(id) = next.filter(|id| above.insert(*id)) {
                next = by_id.get(id).and_then(|job| job.parent.as_ref());
            }
        }
        let telling = telling_jobs(jobs);
        jobs.iter()
            .filter(|job| {
                let told = job.session.as_ref().and_then(|id| telling.get(id));
                told.is_none_or(|told| {
                    told.id == job.id
                        || !Listed::is_subagents(job) && !Listed::is_subagent_at_work(told)
                })
            })
            .filter_map(|job| Self::from_wire(job, &started, &above, &by_id, children))
            .collect()
    }

    /// The job as the sidebar needs it, or `None` for one that is neither
    /// a session with work under way or above one, nor a subagent. `started`
    /// holds the jobs whose background work runs, `above` those up the
    /// parents of a job at work; `children` also records sessions at rest,
    /// which may no longer appear in the saved list.
    fn from_wire(
        job: &JobSummary,
        started: &HashSet<&JobId>,
        above: &HashSet<&JobId>,
        by_id: &HashMap<&JobId, &JobSummary>,
        children: &mut HashMap<SessionId, Child>,
    ) -> Option<Self> {
        let listed = Listed::of(job)?;
        let delegated = listed.is_delegated();
        let parent = starter(job, &listed, by_id);
        if let Listed::Child(mut child) = listed {
            if !delegated {
                child.starter.clone_from(&parent);
                child.title = title_of(job);
            }
            children.insert(job.session.clone()?.into(), child);
        }
        // A subagent shows only under its parent: one whose parent the
        // listing lacks is left out, as the daemon keeps ended runs long
        // after their sessions go. A turn of its own shows without one.
        let own_turn = Listed::is_own_turn(job);
        if delegated && parent.is_none() && !own_turn {
            return None;
        }
        let live = job.live.as_ref();
        let inputs = live.map_or(&[][..], |live| &live.inputs);
        let activity = match job.state {
            // A subagent's question waits whether or not a turn runs.
            _ if job.waits_on_person() => JobActivity::Waiting,
            _ if !inputs.is_empty() => JobActivity::Asking,
            JobState::Running => JobActivity::Working,
            JobState::Queued => JobActivity::Queued(job.queue.map(QueuePlace::from_wire)),
            _ if started.contains(&job.id) => JobActivity::Background,
            _ if above.contains(&job.id) && job.agent.is_some() && !delegated => {
                JobActivity::Resting
            }
            // A subagent's session its user moved back, not a run in line.
            JobState::Idle if job.kind == JobKind::Session => return None,
            _ if delegated => match RunStatus::of(job) {
                RunStatus::Completed => JobActivity::Ended(RunEnd::Done),
                RunStatus::Failed { .. } => JobActivity::Ended(RunEnd::Failed),
                RunStatus::Cancelled => JobActivity::Ended(RunEnd::Stopped),
                RunStatus::Queued { place } => JobActivity::Queued(place),
                RunStatus::Running => JobActivity::Working,
            },
            _ => return None,
        };
        let updated = i64::try_from(job.updated_at).unwrap_or(i64::MAX);
        // A turn's own request moves the job to this state, once for all
        // that are open together. A subagent's doesn't, and may have waited
        // longer. Nor does a question passing to the person from the
        // session that started this one, which held it first: how long ago
        // that was, nothing says. An approval is never held, nor anything a
        // subagent's own turn asks.
        let started = (job.parent.is_some() || job.parent_address.is_some()) && !own_turn;
        let dated = job.state == JobState::WaitingForInput
            && inputs.iter().all(|request| {
                request.for_person()
                    && request.asker == InputAsker::Turn
                    && (!started || matches!(request.ask, Ask::Approval(_)))
            });
        Some(Self {
            session: job.session.clone()?.into(),
            cwd: job.workspace.clone(),
            turn_elapsed: live
                .and_then(|live| live.turn_elapsed_ms)
                .map(Duration::from_millis),
            title: title_of(job),
            activity,
            parent,
            parent_address: job.parent_address.clone(),
            started_by_machine: job.started_by_machine.clone(),
            kind: job.agent.as_deref().filter(|_| !delegated).map(Kind::of),
            runtime: job
                .child
                .as_ref()
                .and_then(|child| child.engine)
                .and_then(Runtime::from_wire),
            updated,
            waits_since: dated.then_some(updated),
            person_requests: inputs
                .iter()
                .filter(|request| request.for_person())
                .map(|request| InputRequest::from_wire(request.clone()))
                .collect(),
        })
    }
}

/// The session of the nearest job up `job`'s parents in `by_id`, a whole
/// listing, that runs agent turns of a session the sidebar lists: a
/// session's job, or a subagent's, whose own subagents and sessions fold
/// with it. A subagent's is its own parent's, or `None` when that is one
/// the sidebar leaves out, as a workflow's agent node, whose subagents its
/// workflow shows; a session another started walks past those, as it runs
/// in its session's turn. `listed` is what `job` is. `None` once a parent
/// isn't listed, or the parents loop.
fn starter(
    job: &JobSummary,
    listed: &Listed,
    by_id: &HashMap<&JobId, &JobSummary>,
) -> Option<SessionId> {
    let mut seen = HashSet::new();
    let mut next = job.parent.as_ref();
    while let Some(id) = next {
        if !seen.insert(id) {
            return None;
        }
        let parent = by_id.get(id)?;
        if Listed::lists(parent) {
            return parent.session.clone().map(SessionId::from);
        }
        if listed.is_delegated() {
            return None;
        }
        next = parent.parent.as_ref();
    }
    None
}

/// The subagent and workflow runs in a job listing, to put together for the
/// session that started them with [`Self::of`]. The daemon keeps a record
/// of every run, so ended ones are here too, with how they ended.
#[derive(Clone, Debug, Default)]
pub struct Runs {
    /// The whole listing, oldest first.
    jobs: Vec<JobSummary>,
    /// The subagent and workflow jobs each job started, as indices into
    /// `jobs`, oldest first.
    started: HashMap<JobId, Vec<usize>>,
}

impl Runs {
    fn from_list(jobs: Vec<JobSummary>) -> Self {
        let mut started: HashMap<JobId, Vec<usize>> = HashMap::new();
        for (ix, job) in jobs.iter().enumerate() {
            if let (Some(parent), JobKind::Subagent | JobKind::Workflow) = (&job.parent, job.kind) {
                started.entry(parent.clone()).or_default().push(ix);
            }
        }
        Self { jobs, started }
    }

    /// The runs `session` started, oldest first, each with those it
    /// started in turn. A subagent's own session has runs too, when the
    /// subagent delegates.
    pub fn of(&self, session: &SessionId) -> Vec<Run> {
        let writers: Vec<&JobId> = self
            .jobs
            .iter()
            .filter(|job| {
                job.session
                    .as_ref()
                    .is_some_and(|id| id.as_str() == session.as_str())
            })
            .map(|job| &job.id)
            .collect();
        let mut seen = writers.iter().copied().collect();
        self.started_by(&writers, &mut seen)
    }

    /// The runs the jobs `parents` started. A workflow run driven more than
    /// once has a job for each drive: they make one run, where the newest
    /// drive is, holding the agent runs of every drive. `seen` holds the
    /// jobs placed so far, so a daemon whose parents loop can't recurse
    /// forever.
    fn started_by<'a>(&'a self, parents: &[&JobId], seen: &mut HashSet<&'a JobId>) -> Vec<Run> {
        let mut children: Vec<usize> = parents
            .iter()
            .filter_map(|parent| self.started.get(*parent))
            .flatten()
            .copied()
            .collect();
        children.sort_unstable();
        let mut runs: Vec<(Run, Vec<&JobId>)> = Vec::new();
        for job in children.into_iter().map(|ix| &self.jobs[ix]) {
            if !seen.insert(&job.id) {
                continue;
            }
            let id = match (job.kind, &job.run, &job.workflow_run) {
                (JobKind::Subagent, Some(run), _) => BackgroundItem::Subagent {
                    run: run.clone(),
                    session: job.session.clone(),
                },
                (JobKind::Workflow, _, Some(run)) => BackgroundItem::Workflow { run: run.clone() },
                // A run with no ID matches nothing the session lists.
                _ => continue,
            };
            let id = BackgroundId(id);
            let title = title_of(job);
            let status = RunStatus::of(job);
            match runs.iter_mut().find(|(run, _)| run.id == id) {
                Some((run, drives)) => {
                    run.status = status;
                    run.title = title.or_else(|| run.title.take());
                    drives.push(&job.id);
                }
                None => runs.push((
                    Run {
                        id,
                        title,
                        status,
                        runs: Vec::new(),
                    },
                    vec![&job.id],
                )),
            }
        }
        runs.into_iter()
            .map(|(mut run, drives)| {
                run.runs = self.started_by(&drives, seen);
                run
            })
            .collect()
    }
}

/// One subagent or workflow run, as the job list says it.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    id: BackgroundId,
    title: Option<String>,
    status: RunStatus,
    runs: Vec<Run>,
}

/// Where a run is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunStatus {
    /// Waiting for a free agent slot.
    Queued {
        /// Where it waits; `None` until the daemon places it.
        place: Option<QueuePlace>,
    },
    /// Under way. A state a newer daemon sends counts as this, so an
    /// unknown run never looks ended.
    Running,
    /// It finished by itself.
    Completed,
    /// It failed, timed out, or the daemon stopped before it ended.
    Failed {
        /// Why, when the daemon says.
        error: Option<String>,
    },
    /// Someone stopped it.
    Cancelled,
}

impl Run {
    /// The same ID as the run's item in its session's background list.
    pub fn id(&self) -> &BackgroundId {
        &self.id
    }

    /// A subagent or a workflow: [`Runs`] makes no other kind.
    pub fn kind(&self) -> BackgroundKind {
        match self.id.0 {
            BackgroundItem::Workflow { .. } => BackgroundKind::Workflow,
            _ => BackgroundKind::Subagent,
        }
    }

    /// A subagent's own session, once it opened one. Follow it with
    /// [`crate::Daemon::observe`].
    pub fn session(&self) -> Option<SessionId> {
        self.id.session()
    }

    /// A subagent session's title, once it has one (`title_of`).
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Where it is.
    pub fn status(&self) -> &RunStatus {
        &self.status
    }

    /// The runs this one started, oldest first: a workflow's agent nodes,
    /// or a subagent's own subagents.
    pub fn runs(&self) -> &[Run] {
        &self.runs
    }
}

impl RunStatus {
    fn of(job: &JobSummary) -> Self {
        let failed = || Self::Failed {
            error: job.error.clone(),
        };
        match job.state {
            JobState::Idle | JobState::Queued => Self::Queued {
                place: job.queue.map(QueuePlace::from_wire),
            },
            JobState::Completed => Self::Completed,
            JobState::Failed | JobState::TimedOut | JobState::Interrupted => failed(),
            JobState::Cancelled => Self::Cancelled,
            _ => Self::Running,
        }
    }
}

/// `job`'s title: its live one while it runs, else its child's task or its
/// own, which rho keeps once it ends, as its live state is not.
fn title_of(job: &JobSummary) -> Option<String> {
    let live = job.live.as_ref().and_then(|live| live.title.clone());
    live.or_else(|| job.child.as_ref()?.title.clone())
        .or_else(|| job.title.clone())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn summary(
        id: &str,
        kind: &str,
        state: &str,
        parent: Option<&str>,
        live: &serde_json::Value,
    ) -> JobSummary {
        let summary = json!({"id": id, "kind": kind, "state": state, "parent": parent,
            "workspace": "/w", "session": format!("s-{id}"), "created_at": 0, "updated_at": 0,
            "live": live});
        serde_json::from_value(summary).expect("a valid job summary")
    }

    fn job(kind: &str, state: &str, live: &serde_json::Value) -> Option<Job> {
        Jobs::from_list(vec![summary("j1", kind, state, None, live)], &[])
            .active
            .pop()
    }

    fn live(elapsed_ms: u64, inputs: &serde_json::Value) -> serde_json::Value {
        json!({"title": "t", "model": {"provider": "p", "model": "m"},
            "turn_elapsed_ms": elapsed_ms, "inputs": inputs})
    }

    #[test]
    fn only_sessions_with_work_under_way_are_jobs_to_show() {
        let none = json!([]);
        let activity = |job: Option<Job>| job.map(|job| job.activity());
        assert_eq!(
            activity(job("session", "running", &live(5, &none))),
            Some(JobActivity::Working)
        );
        assert_eq!(
            activity(job("session", "queued", &live(5, &none))),
            Some(JobActivity::Queued(None))
        );
        assert_eq!(
            activity(job("session", "waiting_for_input", &live(5, &none))),
            Some(JobActivity::Waiting)
        );
        assert_eq!(activity(job("session", "completed", &live(5, &none))), None);
        assert_eq!(activity(job("session", "idle", &json!(null))), None);
        assert_eq!(
            activity(job("subagent", "running", &live(5, &none))),
            None,
            "a subagent's session can't be attached to"
        );

        // A subagent's question keeps its parent waiting between turns.
        let asks = json!([{"id": 1, "asker": "subagent", "ask": {"kind": "question",
            "title": "Which?", "questions": []}}]);
        assert_eq!(
            activity(job("session", "completed", &live(5, &asks))),
            Some(JobActivity::Waiting)
        );
    }

    /// Only a wait that began as the job's state changed is dated by it: not
    /// one with a subagent's question, nor a question the session that
    /// started this one may have held before it passed to the person.
    #[test]
    fn a_wait_is_dated_only_when_its_state_change_began_it() {
        let question = json!({"id": 1, "ask": {"kind": "question", "title": "Which?",
            "questions": []}});
        let approval = json!({"id": 2, "ask": {"kind": "approval",
            "source": {"kind": "built_in_tool", "name": "bash"}, "reason": "a test's",
            "operation": {"kind": "run_process", "program": "ls", "args": [], "cwd": "/w"}}});
        let mut subagents = question.clone();
        subagents["asker"] = json!("subagent");
        let cases = [
            ("its question", None, json!([question]), Some(0)),
            ("a subagent's too", None, json!([question, subagents]), None),
            (
                "a started one's question",
                Some("top"),
                json!([question]),
                None,
            ),
            (
                "a started one's approval",
                Some("top"),
                json!([approval]),
                Some(0),
            ),
        ];
        for (case, parent, inputs, dated) in cases {
            let live = live(5, &inputs);
            let jobs = vec![
                summary("top", "session", "running", None, &json!(null)),
                summary("j1", "session", "waiting_for_input", parent, &live),
            ];
            let jobs = Jobs::from_list(jobs, &[]).active;
            let job = jobs.iter().find(|job| job.session().as_str() == "s-j1");
            let job = job.expect("listed");
            assert_eq!(job.activity(), JobActivity::Waiting, "{case}");
            assert_eq!(job.waits_since(), dated, "{case}");
        }
    }

    /// A job asks the person only what no session holds: a question a
    /// session holds leaves the job asking that session, and out of its
    /// asks, until it moves to the person.
    #[test]
    fn a_job_asks_the_person_only_what_no_session_holds() {
        let question = |held_by: Option<&str>| {
            json!([{"id": 2, "ask": {"kind": "question", "title": "Which base?",
                "questions": []}, "told_starter": held_by.is_some(), "held_by": held_by}])
        };
        let asked = |held_by| {
            let job = job("session", "running", &live(5, &question(held_by))).expect("a job");
            let titles: Vec<String> = job
                .person_requests()
                .iter()
                .map(|ask| ask.title().to_owned())
                .collect();
            (job.activity(), titles)
        };
        assert_eq!(asked(Some("lead")), (JobActivity::Asking, vec![]));
        assert_eq!(
            asked(None),
            (JobActivity::Waiting, vec!["Which base?".to_owned()])
        );
    }

    /// A session whose turn ended while a subagent or workflow run it
    /// started goes on waits on that run, and only while it runs.
    #[test]
    fn a_session_waits_on_the_runs_its_turn_started() {
        let cases = [
            ("subagent", "running", Some(JobActivity::Background)),
            ("subagent", "queued", Some(JobActivity::Background)),
            ("workflow", "running", Some(JobActivity::Background)),
            ("subagent", "completed", None),
        ];
        for (kind, state, want) in cases {
            let jobs = vec![
                summary("j1", "session", "completed", None, &live(5, &json!([]))),
                summary("j2", kind, state, Some("j1"), &serde_json::Value::Null),
            ];
            let activities: Vec<_> = Jobs::from_list(jobs, &[])
                .active
                .iter()
                .map(Job::activity)
                .collect();
            assert_eq!(activities, Vec::from_iter(want), "a {state} {kind}");
        }
    }

    /// A subagent's session a client prompted has a job of its own beside
    /// its run's, which rho reuses, so either may come last. The one under
    /// way says what the session does: its own, known parent or not, or
    /// the run once the parent follows the subagent up. It stays a subagent
    /// throughout. An older daemon's own job names no parent or role, and
    /// stands by itself.
    #[test]
    fn a_subagents_job_under_way_tells_what_its_session_does() {
        let delegated = json!({"role": "delegated", "agent": "explorer"});
        let question = json!([{"id": 1, "ask": {"kind": "question", "title": "Which?",
            "questions": []}}]);
        let (idle, waits, none) = (live(5, &json!([])), live(5, &question), json!(null));
        let under = Some("j1");
        let (working, waiting) = (JobActivity::Working, JobActivity::Waiting);
        let failed = JobActivity::Ended(RunEnd::Failed);
        let done = JobActivity::Ended(RunEnd::Done);
        // The run's state and when it changed, its own job changing at 1,
        // then that job's state and the rest, then what the session does,
        // and whether in a turn of its own.
        let cases = [
            (("failed", 0), ("running", under, &idle), working, true),
            (
                ("failed", 0),
                ("waiting_for_input", under, &waits),
                waiting,
                true,
            ),
            // A subagent it started itself asks, its own turn over.
            (("failed", 0), ("completed", under, &waits), waiting, true),
            (("failed", 0), ("running", None, &idle), working, true),
            // Both at rest, the later tells.
            (("failed", 0), ("completed", under, &none), done, false),
            (("failed", 2), ("completed", under, &none), failed, false),
            // Rewound, its own job is idle again: the run's says how it ended.
            (("failed", 0), ("idle", under, &none), failed, false),
            (("running", 0), ("completed", under, &idle), working, false),
        ];
        for ((ran, changed), (state, parent, live), activity, own_turn) in cases {
            let mut run = summary("sub", "subagent", ran, under, &none);
            run.child = serde_json::from_value(delegated.clone()).expect("a valid child");
            let mut own = summary("own", "session", state, parent, live);
            (run.updated_at, own.updated_at) = (changed, 1);
            own.session.clone_from(&run.session);
            own.child.clone_from(&run.child);
            let top = summary("j1", "session", "completed", None, &none);
            for listing in [[&top, &run, &own], [&top, &own, &run]] {
                let last = &listing[2].id;
                let case =
                    format!("run {ran} at {changed}, own {state} under {parent:?}, {last} last");
                let jobs = Jobs::from_list(listing.map(Clone::clone).to_vec(), &[]);
                let session = SessionId::from("s-sub");
                let told = jobs.active.iter().rfind(|job| job.session == session);
                let told = told.expect(&case);
                assert_eq!(told.activity(), activity, "{case}");
                let parent = parent.map(|_| SessionId::from("s-j1"));
                assert_eq!(told.parent().cloned(), parent, "{case}");
                let child = &jobs.children[&session];
                assert!(child.is_delegated(), "{case}");
                assert_eq!(child.runs_own_turn(), own_turn, "{case}");
                if state == "waiting_for_input" {
                    assert_eq!(told.waits_since(), Some(1), "{case}: nobody held it");
                }
            }
            own.child = None;
            let jobs = Jobs::from_list(vec![top, run, own], &[]);
            assert!(!jobs.children[&SessionId::from("s-sub")].runs_own_turn());
        }
    }

    /// A child is listed by its role, not its job's kind: a subagent under
    /// its parent's session, through its run's end; a workflow's agent node
    /// is left to its workflow, as is a subagent from a daemon that names no
    /// role, and a subagent whose parent the listing lacks. A session a
    /// subagent started folds under the subagent's, and one at rest still
    /// says what it is. A subagent whose run ended keeps its task's title.
    #[test]
    fn a_child_is_listed_by_its_role() {
        let child = |role: &str| json!({"role": role, "agent": "explorer", "engine": "rho"});
        let parent = SessionId::from("s-j1");
        let cases = [
            (
                "subagent",
                "running",
                child("delegated"),
                Some(JobActivity::Working),
            ),
            (
                "subagent",
                "completed",
                child("delegated"),
                Some(JobActivity::Ended(RunEnd::Done)),
            ),
            (
                "subagent",
                "failed",
                child("delegated"),
                Some(JobActivity::Ended(RunEnd::Failed)),
            ),
            ("subagent", "queued", child("workflow_node"), None),
            ("subagent", "running", json!(null), None),
            (
                "session",
                "running",
                child("started"),
                Some(JobActivity::Working),
            ),
        ];
        for (kind, state, child, want) in cases {
            let mut job = summary("j2", kind, state, Some("j1"), &serde_json::Value::Null);
            job.child = serde_json::from_value(child).expect("a valid child");
            let jobs = vec![
                summary("j1", "session", "completed", None, &json!(null)),
                job,
            ];
            let listed = Jobs::from_list(jobs, &[]).active;
            let found = listed.iter().find(|job| job.session().as_str() == "s-j2");
            assert_eq!(found.map(Job::activity), want, "a {state} {kind}");
            if let Some(found) = found {
                assert_eq!(found.parent(), Some(&parent), "a {state} {kind}");
            }
        }

        // A started session at rest has no work under way, but says what it
        // is to its parent.
        let mut resting = summary("j2", "session", "completed", Some("j1"), &json!(null));
        resting.child = serde_json::from_value(json!({"role": "started", "agent": "lead"}))
            .expect("a valid child");
        let resting = Jobs::from_list(
            vec![
                summary("j1", "session", "completed", None, &json!(null)),
                resting,
            ],
            &[],
        );
        assert!(resting.active.is_empty());
        let told = &resting.children[&SessionId::from("s-j2")];
        assert_eq!(told.label(None), Some("lead"));
        assert_eq!(told.starter.as_ref(), Some(&parent));

        let mut ended = summary("j2", "subagent", "completed", Some("j1"), &json!(null));
        ended.child = serde_json::from_value(
            json!({"role": "delegated", "agent": "explorer", "title": "Map the lexer"}),
        )
        .expect("a valid child");
        let jobs = vec![
            summary("j1", "session", "completed", None, &json!(null)),
            ended,
        ];
        let listed = Jobs::from_list(jobs, &[]).active;
        let ended = listed.iter().find(|job| job.session().as_str() == "s-j2");
        assert_eq!(ended.and_then(Job::title), Some("Map the lexer"));

        let mut orphan = summary("j2", "subagent", "completed", Some("gone"), &json!(null));
        orphan.child = serde_json::from_value(child("delegated")).expect("a valid child");
        assert!(Jobs::from_list(vec![orphan], &[]).active.is_empty());

        let mut subagent = summary("j2", "subagent", "running", Some("j1"), &json!(null));
        subagent.child = serde_json::from_value(child("delegated")).expect("a valid child");
        let mut started = summary("j3", "session", "running", Some("j2"), &json!(null));
        started.child = serde_json::from_value(child("started")).expect("a valid child");
        let jobs = vec![
            summary("j1", "session", "running", None, &json!(null)),
            subagent,
            started,
        ];
        let listed = Jobs::from_list(jobs, &[]).active;
        let started = listed.iter().find(|job| job.session().as_str() == "s-j3");
        assert_eq!(
            started.and_then(Job::parent).map(SessionId::as_str),
            Some("s-j2")
        );
    }

    /// A session whose turn ended while a task process it started runs
    /// waits on it, as its background list says. A service it keeps
    /// running, work that ended whose result the model has yet to read,
    /// and work from a daemon that doesn't say what is awaited keep it
    /// waiting no longer, nor does any once its job says it is settled.
    #[test]
    fn a_session_waits_on_the_tasks_its_turn_left_running() {
        let cases = [
            (
                "running",
                json!(true),
                "active",
                Some(JobActivity::Background),
            ),
            (
                "running",
                json!(true),
                "later",
                Some(JobActivity::Background),
            ),
            ("running", json!(true), "settled", None),
            ("completed", json!(true), "active", None),
            ("running", json!(false), "active", None),
            ("running", json!(null), "active", None),
        ];
        for (status, awaited, activity, want) in cases {
            let background: ListedSessionBackground = serde_json::from_value(json!({
                "session": "s-j1",
                "work": [{"item": {"kind": "process", "id": "p1"}, "title": "sleep 30",
                    "status": status, "awaited": awaited}],
            }))
            .expect("a valid background list");
            let mut live = live(5, &json!([]));
            live["activity"] = json!(activity);
            let jobs = vec![summary("j1", "session", "completed", None, &live)];
            let activities: Vec<_> = Jobs::from_list(jobs, &[background])
                .active
                .iter()
                .map(Job::activity)
                .collect();
            assert_eq!(
                activities,
                Vec::from_iter(want),
                "a {status} process, awaited {awaited}, session {activity}"
            );
        }
    }

    /// A session another session started names that session, even when a
    /// subagent of it started the session; a parent the listing lacks, or
    /// parents that loop, name none.
    #[test]
    fn a_started_session_names_the_nearest_session_up_its_parents() {
        let idle = || json!(null);
        let running = || live(5, &json!([]));
        let jobs = vec![
            summary("lead", "session", "completed", None, &idle()),
            summary("sub", "subagent", "running", Some("lead"), &idle()),
            summary("x", "subagent", "running", Some("y"), &idle()),
            summary("y", "subagent", "running", Some("x"), &idle()),
            summary("direct", "session", "running", Some("lead"), &running()),
            summary("by-sub", "session", "running", Some("sub"), &running()),
            summary("orphan", "session", "running", Some("gone"), &running()),
            summary("looped", "session", "running", Some("x"), &running()),
        ];
        let parents: Vec<_> = Jobs::from_list(jobs, &[])
            .active
            .iter()
            .map(|job| (job.session().as_str().to_owned(), job.parent().cloned()))
            .collect();
        let lead = Some(SessionId::from("s-lead"));
        assert_eq!(
            parents,
            [
                // Its subagent runs keep the lead waiting on them.
                ("s-lead".to_owned(), None),
                ("s-direct".to_owned(), lead.clone()),
                ("s-by-sub".to_owned(), lead),
                ("s-orphan".to_owned(), None),
                ("s-looped".to_owned(), None),
            ]
        );
    }

    /// Each session's runs nest as the daemon's parents say, and carry
    /// what the session's background list lacks: a queued run's place in
    /// line and a failed one's error. A workflow's drives make one run. A
    /// run whose parent isn't listed belongs to no session.
    #[test]
    fn runs_nest_under_the_session_that_started_them() {
        let run = |id: &str, kind: &str, state: &str, parent: &str, more: serde_json::Value| {
            let mut job = json!({"id": id, "kind": kind, "state": state, "parent": parent,
                "workspace": "/w", "created_at": 0, "updated_at": 0});
            job.as_object_mut()
                .expect("an object")
                .extend(more.as_object().expect("an object").clone());
            serde_json::from_value::<JobSummary>(job).expect("a valid job summary")
        };
        // The workflow failed a node on its first drive and was driven
        // again: one run, where the second drive is, with both drives'
        // nodes.
        let queue = json!({"budget": "agent_concurrency", "limit": 10, "position": 2});
        let jobs = vec![
            summary("j1", "session", "completed", None, &json!(null)),
            run(
                "w1",
                "workflow",
                "failed",
                "j1",
                json!({"workflow_run": "wf"}),
            ),
            run(
                "b",
                "subagent",
                "failed",
                "w1",
                json!({"run": "rb", "error": "boom"}),
            ),
            run(
                "w2",
                "workflow",
                "running",
                "j1",
                json!({"workflow_run": "wf"}),
            ),
            run(
                "a",
                "subagent",
                "queued",
                "w2",
                json!({"run": "ra", "session": "s-a", "queue": queue}),
            ),
            run("c", "subagent", "running", "j1", json!({"run": "rc"})),
            run("x", "subagent", "running", "gone", json!({"run": "rx"})),
        ];
        let runs = Jobs::from_list(jobs, &[]).runs;
        let of_j1 = runs.of(&SessionId::from("s-j1"));
        let ids: Vec<_> = of_j1
            .iter()
            .map(|run| (run.id().key(), run.status().clone()))
            .collect();
        assert_eq!(
            ids,
            [
                (Some((BackgroundKind::Workflow, "wf")), RunStatus::Running),
                (Some((BackgroundKind::Subagent, "rc")), RunStatus::Running)
            ]
        );
        let nodes: Vec<_> = of_j1[0]
            .runs()
            .iter()
            .map(|run| (run.status().clone(), run.session()))
            .collect();
        assert_eq!(
            nodes,
            [
                (
                    RunStatus::Failed {
                        error: Some("boom".to_owned())
                    },
                    None
                ),
                (
                    RunStatus::Queued {
                        place: Some(QueuePlace {
                            position: 2,
                            limit: 10,
                            budget: QueueBudget::Agents,
                        }),
                    },
                    Some(SessionId::from("s-a"))
                ),
            ]
        );
        assert_eq!(runs.of(&SessionId::from("s-a")), Vec::<Run>::new());
    }

    /// Sessions at rest above one at work are listed, however far up, so that
    /// a worker has its lead. One whose job names no agent, as an older
    /// rho's, is left to the saved list, and so are those above no work.
    #[test]
    fn sessions_at_rest_above_work_are_listed_by_their_agent() {
        let cases = [
            ("running", Some("lead"), vec!["s-lead", "s-mid", "s-low"]),
            ("running", None, vec!["s-low"]),
            ("completed", Some("lead"), vec![]),
        ];
        for (state, agent, listed) in cases {
            let named = |id, state, parent, agent: Option<&str>| {
                let mut job = summary(id, "session", state, parent, &json!(null));
                job.agent = agent.map(str::to_owned);
                job.title = Some(id.to_owned());
                job
            };
            let jobs = vec![
                named("lead", "completed", None, agent),
                named("mid", "completed", Some("lead"), agent),
                named("low", state, Some("mid"), None),
            ];
            let active = Jobs::from_list(jobs, &[]).active;
            let case = format!("{state} under {agent:?}");
            let sessions = active.iter().map(|job| job.session().as_str());
            assert_eq!(Vec::from_iter(sessions), listed, "{case}");
            for job in active.iter().take(listed.len().saturating_sub(1)) {
                assert_eq!(job.activity(), JobActivity::Resting, "{case}");
                assert!(job.title().is_some(), "{case}");
            }
        }
    }

    /// A subagent is no lead, whatever agent it runs, and a rho before 3.34
    /// doesn't say.
    #[test]
    fn a_session_job_tells_its_kind_by_its_agent() {
        let kind = |role: &str, agent: Option<&str>| {
            let parent = summary("p", "session", "completed", None, &json!(null));
            let mut job = summary("j", "session", "running", Some("p"), &live(5, &json!([])));
            job.child = serde_json::from_value(json!({ "role": role })).expect("a valid child");
            job.agent = agent.map(str::to_owned);
            let jobs = Jobs::from_list(vec![parent, job], &[]);
            let mut active = jobs.active.iter();
            let job = active.find(|job| job.session().as_str() == "s-j");
            job.expect("it works").kind()
        };
        assert_eq!(kind("started", Some("lead")), Some(Kind::Lead));
        assert_eq!(kind("started", Some("default")), Some(Kind::Session));
        assert_eq!(kind("started", None), None);
        assert_eq!(kind("delegated", Some("lead")), None);
    }

    /// The daemon reports a running turn's elapsed time anew at each
    /// listing. If that alone made a job look changed, the sidebar would
    /// reload the session list at every poll while anything runs.
    #[test]
    fn elapsed_time_alone_does_not_change_a_job() {
        let at = |ms| job("session", "running", &live(ms, &json!([]))).expect("a running job");
        let (earlier, later) = (at(1_000), at(2_000));
        assert_ne!(earlier.turn_elapsed(), later.turn_elapsed());
        assert!(earlier.is_same_work(&later));

        let waiting = job("session", "waiting_for_input", &live(2_000, &json!([])));
        assert!(!earlier.is_same_work(&waiting.expect("a waiting job")));
    }

    /// A session's Done is what the latest job of its turns says, at rest
    /// too, however the listing orders them; a subagent's run says none.
    #[test]
    fn a_sessions_seen_is_its_latest_session_jobs() {
        let job = |id: &str, kind: &str, session: &str, created_at: u64, ended: u64| {
            let job = json!({"id": id, "kind": kind, "state": "completed", "workspace": "/w",
                "session": session, "created_at": created_at, "updated_at": 0,
                "turn_ended_at_ms": ended});
            serde_json::from_value::<JobSummary>(job).expect("a valid job summary")
        };
        let jobs = [
            job("j2", "session", "s1", 2, 20),
            job("j1", "session", "s1", 1, 10),
            job("j3", "subagent", "sub", 3, 30),
        ];
        let turns = last_turns(&jobs);
        assert_eq!(
            turns.get(&SessionId::from("s1")).map(|turn| turn.seen),
            Some(SessionSeen::new(Some(20), None))
        );
        assert_eq!(turns.get(&SessionId::from("sub")), None);
    }

    /// A turn that failed or ran out of time failed, and one someone
    /// stopped didn't. One the daemon's stop cut short failed only in a
    /// session started through session control, which rho doesn't continue.
    #[test]
    fn a_turn_failed_unless_someone_stopped_it_or_rho_continues_it() {
        let failed = |state: &str, child: serde_json::Value| {
            let mut job = summary("j1", "session", state, None, &json!(null));
            job.child = serde_json::from_value(child).expect("a valid child");
            LastTurn::of(&job).failed
        };
        let cases = [
            ("failed", true, true),
            ("timed_out", true, true),
            ("interrupted", false, true),
            ("cancelled", false, false),
            ("completed", false, false),
            ("running", false, false),
        ];
        for (state, main, started) in cases {
            assert_eq!(failed(state, json!(null)), main, "a main session's {state}");
            let child = json!({"role": "started"});
            assert_eq!(failed(state, child), started, "a started session's {state}");
        }

        // An outside agent's, through this machine's `rho mcp serve`, has no
        // job that started it, only the limit it opened under.
        let mut job = summary("j1", "session", "interrupted", None, &json!(null));
        job.grant_limit = Some(
            serde_json::from_value(json!({"depth": 1, "access": "write", "workspaces": "any"}))
                .expect("a valid grant"),
        );
        assert!(LastTurn::of(&job).failed);
    }
}
