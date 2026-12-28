//! Pull requests: each session's, as its machine's rho daemon reads them
//! through the forge that serves each one's host. rho-ui only asks: `list`
//! for the sidebar's rows and the title bar, `show` for the PR on the Pull
//! request surface, or a read by its ID for one there that no session has
//! ([`Which::Unlinked`]), `link` and `unlink` for the user's links, `act` to
//! comment, merge, or mark ready or draft ([`PullRequests::act`]); and
//! each change to a followed session's set arrives as an event
//! ([`PullRequests::replaced`]).

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use web_time::Instant;

use gpui_kit::{App, Context, Entity, EntityId, EventEmitter, Image, SharedString, Task};

use rho_ui_core::{
    found_pr, same_pr,
    session_list::{PrTree, TreePr},
    set_prs, BranchLookup, BranchPullRequest, Daemon, DaemonError, ForgeActParams,
    ForgePullRequestAction, HostPath, LinkedPullRequest, PrFrom, PullRequestArtifact,
    PullRequestDetail, PullRequestError, PullRequestId, PullRequestRead, PullRequestState,
    PullRequestSummary, PullRequestTarget, SessionId, SessionPullRequests,
};

pub(crate) use self::avatars::every_post;
use self::avatars::Avatars;
pub(crate) use self::changes::OffersChanges;
pub(crate) use self::link::{PrLink, PrPart};
pub(crate) use self::reading::{link_trouble, site_name, Reading, Seen};

use crate::{
    folders::NoHost,
    forge::{self, Forges},
    machines::{MachineId, SessionKey},
    pictures::Site,
    web_link,
    workspaces::Workspaces,
};

mod artifacts;
mod avatars;
mod changes;
mod link;
mod reading;

/// How often the PR on screen is shown again: the protocol asks for `show`
/// within 30 s to keep the daemon reading it, and the daemon's lease lasts
/// two of these, 60 s, so a request that takes a second still renews it in
/// time (rho's `crates/rho/src/app/pull_requests/interest.rs`).
const SHOW_EVERY: Duration = Duration::from_secs(30);

/// How often a machine's listed sessions are listed again while the window
/// has the focus. A `list` reads no GitHub: it answers from the daemon's
/// last read and runs `git` twice a session, 3 to 4 ms each, so about
/// 0.2 s of `git` a minute for 30 rows; [`ENDED_EVERY`] spares it most of
/// a lead's tree. Nothing pushes a change to a session rho-ui lists but
/// doesn't follow, so this is how far a row trails the daemon's read; it
/// renews the daemon's 10-minute lease ten times over. Unfocused, only a
/// change in the work lists ([`PullRequests::work_changed`]).
const LIST_EVERY: Duration = Duration::from_secs(60);

/// How often a session that rests is listed ([`MachinePrs::rests`]). In a
/// lead's tree of 224 sessions 161 do, which spares rho 3.31 half its work
/// for the list: 165 ms of CPU a minute instead of 353. It is within the
/// daemon's lease of 10 minutes, so the daemon goes on reading them every
/// 5: a pull request reopened shows within about 11 minutes, and one linked
/// from elsewhere within about 6.
const ENDED_EVERY: Duration = Duration::from_mins(5);

/// How long a session is listed every [`LIST_EVERY`] after its last work,
/// before it may rest: the daemon looks its branch up only every 5 minutes
/// (rho's `LISTED_POLL`), so a pull request the work opened may take that
/// long to be found, and a list more to show.
const RESTS_AFTER: Duration = Duration::from_mins(7);

/// How often a machine is listed again instead of [`LIST_EVERY`] while
/// its last answer holds a listed session still looking, with no trouble:
/// a daemon's first read of 100 summaries took 3.0 s, and the marks of a
/// just-started app shouldn't wait a minute. It ends by itself: a read
/// that fails sets a trouble.
const LOOKING_EVERY: Duration = Duration::from_secs(5);

/// The hosts whose PRs open here before a machine lists its forges, as every
/// rho serves them; the others wait for the list.
const BUILT_IN: [&str; 2] = ["github.com", "gitlab.com"];

/// What an answer says when `PullRequests` went away first.
const GONE: &str = "Rho UI is closing.";

/// Which of a session's pull requests the Pull request surface shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Which {
    /// The one of the branch its workspace has checked out.
    Branch,
    /// One linked to it, by the user or the agent.
    Linked(PullRequestId),
    /// The one of the branch that the repository at this folder, one of
    /// those the session's folder holds, has checked out.
    Repo(HostPath),
    /// None of them: one a link led to, read for as long as it shows.
    Unlinked(PullRequestId),
}

impl Which {
    /// The branch of `set` whose lookup finds it; `None` for one named by
    /// itself, or once the session's folder no longer holds the repository.
    pub(crate) fn branch<'a>(&self, set: &'a SessionPullRequests) -> Option<&'a BranchPullRequest> {
        match self {
            Self::Branch => set.branch.as_ref(),
            Self::Linked(_) | Self::Unlinked(_) => None,
            Self::Repo(folder) => {
                let repo = set.repos.iter().find(|repo| repo.folder == *folder)?;
                Some(&repo.branch)
            }
        }
    }
}

/// What the Pull request surface on screen shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Shown {
    pub(crate) session: SessionKey,
    pub(crate) which: Which,
}

/// A session's pull request as its sidebar row and its title bar mark it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mark<'a> {
    /// Its branch's, else the last linked one read.
    pub(crate) pr: &'a PullRequestSummary,
    /// Whether the session's agent watches `pr`.
    pub(crate) watched: bool,
    /// How many more the session links.
    pub(crate) more: usize,
}

/// Whether a machine's daemon serves pull requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Serving {
    /// Not answered since it connected.
    Asking,
    Served,
    /// It is from before pull requests (`MethodNotFound`): nothing more is
    /// asked of it until it connects again.
    Unserved,
}

/// Whether the window has the focus: requests wait while it doesn't, so
/// the daemon's leases lapse and it stops reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Focus {
    Focused,
    Unfocused,
}

impl Focus {
    /// Whether `window` has the focus now.
    pub(crate) fn of(window: &gpui_kit::Window) -> Self {
        if window.is_window_active() {
            Focus::Focused
        } else {
            Focus::Unfocused
        }
    }
}

/// Whether a request loop's request runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Run {
    Idle,
    Running,
    /// Running, and something asked for another request after it.
    RunningThenAgain,
}

/// One request loop's timing: whether a request runs, what the last one
/// was for and when it started, and the task that runs it or waits for
/// the next.
struct Cadence<K> {
    run: Run,
    /// On the executor's clock.
    last: Option<(K, Instant)>,
    task: Task<()>,
}

impl<K: PartialEq> Cadence<K> {
    fn new() -> Self {
        Self {
            run: Run::Idle,
            last: None,
            task: Task::ready(()),
        }
    }

    fn is_running(&self) -> bool {
        self.run != Run::Idle
    }

    /// Whether the last request, or the one under way, was for `key`.
    fn was_for(&self, key: &K) -> bool {
        self.last.as_ref().is_some_and(|(last, _)| last == key)
    }

    /// Asks for another request once the one under way ends; whether one
    /// is under way.
    fn again(&mut self) -> bool {
        if self.run == Run::Running {
            self.run = Run::RunningThenAgain;
        }
        self.is_running()
    }

    /// Notes a request for `key` starting `now`.
    fn start(&mut self, key: K, now: Instant) {
        self.run = Run::Running;
        self.last = Some((key, now));
    }

    /// Ends the request under way: whether another was asked for.
    fn finish(&mut self) -> bool {
        let again = self.run == Run::RunningThenAgain;
        self.run = Run::Idle;
        again
    }

    /// Drops the request under way, or the timer waiting for the next:
    /// whether another was asked for after it.
    fn cancel(&mut self) -> bool {
        self.task = Task::ready(());
        self.finish()
    }

    /// How long until a request for `key` is due, `period` after the last
    /// one for it; `None` when it is due now.
    fn due_in(&self, key: &K, period: Duration, now: Instant) -> Option<Duration> {
        let (_, at) = self.last.as_ref().filter(|_| self.was_for(key))?;
        (*at + period)
            .checked_duration_since(now)
            .filter(|wait| !wait.is_zero())
    }
}

/// Says on stderr that the picture at `url` didn't load, and `why`: by
/// its name, as its query may hold a token.
#[expect(clippy::print_stderr, reason = "the desktop app has no log")]
fn report_avatar(url: &str, why: &str) {
    let picture = avatars::name(url);
    eprintln!("rho-ui: the profile picture at {picture} didn't load, so initials show: {why}");
}

/// Runs `then` after `wait`, unless the task is dropped first.
fn after(
    wait: Duration,
    then: impl FnOnce(&mut PullRequests, &mut Context<'_, PullRequests>) + 'static,
    cx: &mut Context<'_, PullRequests>,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(wait).await;
        let _ = this.update(cx, then);
    })
}

/// Whether a request loop's next request is due now, or waits: for a
/// timer, or for the request under way, whose end arms the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Due {
    Now,
    Armed,
}

/// Arms `cadence`'s next request for `key`, `period` after its last one:
/// nothing while one runs, as its end arms the next; else a timer that
/// runs `request` once it is due, or [`Due::Now`], for the caller to send
/// it.
fn arm<K: PartialEq>(
    cadence: &mut Cadence<K>,
    key: &K,
    period: Duration,
    request: impl FnOnce(&mut PullRequests, &mut Context<'_, PullRequests>) + 'static,
    cx: &mut Context<'_, PullRequests>,
) -> Due {
    if cadence.is_running() {
        return Due::Armed;
    }
    match cadence.due_in(key, period, cx.background_executor().now()) {
        Some(wait) => {
            cadence.task = after(wait, request, cx);
            Due::Armed
        }
        None => Due::Now,
    }
}

/// How sentences name `machine`.
pub(crate) fn on(machine: &MachineId) -> String {
    if machine.is_local() {
        crate::machines::THIS_MACHINE.to_owned()
    } else {
        machine.to_string()
    }
}

/// What is said of a machine whose daemon serves no pull requests.
fn unserved(machine: &MachineId) -> SharedString {
    let on = on(machine);
    format!("Update Rho on {on} to see its pull requests here.").into()
}

/// What is said of a machine whose daemon can act on no pull request.
fn cannot_act(machine: &MachineId) -> SharedString {
    let on = on(machine);
    format!("Update Rho on {on} to act on its pull requests here.").into()
}

/// The identity stays pinned even if the workspace changes branches.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Selection {
    Branch(PullRequestId),
    Linked(PullRequestId),
    /// On the branch of the repository at this folder.
    Repo(PullRequestId, HostPath),
    /// Not the session's, with its page on the web.
    Unlinked(PullRequestId, SharedString),
}

impl Selection {
    pub(crate) fn id(&self) -> &PullRequestId {
        match self {
            Self::Branch(id) | Self::Linked(id) | Self::Repo(id, _) | Self::Unlinked(id, _) => id,
        }
    }

    pub(crate) fn same_pr(&self, other: &Self) -> bool {
        same_pr(self.id(), other.id())
    }

    pub(crate) fn which(&self) -> Which {
        match self {
            Self::Branch(_) => Which::Branch,
            Self::Linked(id) => Which::Linked(id.clone()),
            Self::Repo(_, folder) => Which::Repo(folder.clone()),
            Self::Unlinked(id, _) => Which::Unlinked(id.clone()),
        }
    }
}

/// What is said of a machine that isn't connected.
pub(crate) fn not_connected(machine: &MachineId) -> SharedString {
    let on = on(machine);
    format!("Not connected to {on}.").into()
}

/// The branches the daemon looks up for `set`: the session's own, and those
/// of the repositories its folder holds.
fn branches(set: &SessionPullRequests) -> impl Iterator<Item = &BranchPullRequest> {
    let repos = set.repos.iter().map(|repo| &repo.branch);
    set.branch.iter().chain(repos)
}

/// Whether the daemon is still looking up `branch`, with no trouble to say
/// why it can't.
fn is_looking(branch: &BranchPullRequest) -> bool {
    matches!(branch.lookup, BranchLookup::Looking) && branch.trouble.is_none()
}

/// Whether the daemon is still looking up something of `set`, with no
/// trouble to say why it can't: it will have an answer in seconds.
fn still_looking(set: &SessionPullRequests) -> bool {
    let branch = branches(set).any(is_looking);
    let linked = set
        .linked
        .iter()
        .any(|linked| linked.summary.is_none() && linked.trouble.is_none());
    branch || linked
}

/// Whether nothing of `set` is left to change but by a new link or one
/// reopened: every pull request in it merged or closed, and none is
/// watched, looked up or in trouble.
fn all_ended(set: &SessionPullRequests) -> bool {
    use PullRequestState::{Closed, Merged};
    let ended = |pr: &PullRequestSummary| matches!(pr.state, Merged | Closed);
    !still_looking(set)
        && branches(set)
            .all(|branch| branch.trouble.is_none() && found_pr(branch).is_none_or(ended))
        && set.linked.iter().all(|link| {
            !link.watched && link.trouble.is_none() && link.summary.as_ref().is_some_and(ended)
        })
}

/// What one connected machine's daemon said of its sessions' pull
/// requests.
struct MachinePrs {
    /// Which of the machine's connections this is; an answer sent on an
    /// earlier one is dropped.
    connection: u64,
    daemon: Daemon,
    serving: Serving,
    /// Each session's set, replaced whole by every event and by each answer
    /// no event of its session came after ([`Self::answered`]), never
    /// merged.
    sessions: HashMap<SessionId, SessionPullRequests>,
    /// Each pull request's detail, from the last `show` that carried one:
    /// per machine, as two machines may read one PR as two accounts.
    details: HashMap<PullRequestId, PullRequestDetail>,
    /// Each one's artifacts, as last read ([`artifacts`]).
    artifacts: HashMap<PullRequestId, Vec<PullRequestArtifact>>,
    /// Why the daemon itself last failed to answer, until it answers: what
    /// befell the machine, not what it refused of one request, which goes
    /// back to whoever asked.
    failed: Option<SharedString>,
    /// Reissues `list` for this machine's listed sessions.
    list: Cadence<()>,
    /// When the last `list` that answered for each session was sent.
    listed_at: HashMap<SessionId, Instant>,
    /// How many lists in a row left out each session: see [`Self::is_gone`].
    left_out: HashMap<SessionId, u32>,
    /// Events taken from this connection, and the count at each session's
    /// last: see [`Self::answered`].
    events: u64,
    last_event: HashMap<SessionId, u64>,
    /// The reads of what its pull requests change.
    changes: changes::Reads,
}

/// What a `show` asks the daemon for.
enum Target {
    /// A pull request of the session, whose set comes with it.
    Its(PullRequestTarget),
    /// One that isn't.
    Unlinked(PullRequestId),
}

/// What a `show` answers: the session's set, if it is of the session's, and
/// the detail, if the daemon has it.
type ShowAnswer =
    Result<(Option<SessionPullRequests>, Option<Box<PullRequestDetail>>), PullRequestError>;

impl Target {
    async fn ask(self, daemon: &Daemon, session: &SessionId, read: PullRequestRead) -> ShowAnswer {
        match self {
            Self::Its(target) => {
                let shown = daemon.show_pull_request(session, target, read).await?;
                Ok((Some(shown.pull_requests), shown.detail))
            }
            Self::Unlinked(id) => {
                let detail = daemon.read_pull_request(id).await?;
                Ok((None, Some(Box::new(detail))))
            }
        }
    }
}

/// When a request went to a machine: on which of its connections, and
/// after how many of that connection's events.
#[derive(Clone, Copy)]
struct Asked {
    connection: u64,
    events: u64,
}

impl MachinePrs {
    /// Replaces `session`'s set with `set`: whether it changed.
    fn store(&mut self, session: &SessionId, set: SessionPullRequests) -> bool {
        self.left_out.remove(session);
        if self.sessions.get(session) == Some(&set) {
            return false;
        }
        self.sessions.insert(session.clone(), set);
        true
    }

    /// What a `show` of `shown` names; none once its link is gone, or its
    /// folder from those the session's holds: the daemon would refuse it
    /// each time.
    fn show_target(&self, shown: &Shown) -> Option<Target> {
        let set = self.sessions.get(&shown.session.id);
        Some(Target::Its(match (&shown.which, set) {
            // Its machine may have come back with an older rho.
            (Which::Unlinked(id), _) => {
                let reads = self.daemon.info().reads_unlinked();
                return reads.then(|| Target::Unlinked(id.clone()));
            }
            // Not answered since it connected: the branch's show answers with
            // the set, and the set shows the link or the repository
            // ([`PullRequests::show_if_moved`]).
            (Which::Branch, _) | (_, None) => PullRequestTarget::Branch,
            // Named by the link's own `url`, as `unlink` names it.
            (Which::Linked(id), Some(set)) => PullRequestTarget::Linked {
                pull_request: set.link(id)?.url.clone(),
            },
            (Which::Repo(folder), Some(set)) => {
                shown.which.branch(set)?;
                PullRequestTarget::Repo {
                    folder: folder.clone(),
                }
            }
        }))
    }

    /// Whether `session`, which has done nothing since `idle`, needs no
    /// `list` sent `now`: its pull requests have all ended, it had time to
    /// show another, and it was listed within [`ENDED_EVERY`].
    fn rests(&self, session: &SessionId, idle: Instant, now: Instant) -> bool {
        now >= idle + RESTS_AFTER
            && self.sessions.get(session).is_some_and(all_ended)
            && (self.listed_at.get(session)).is_some_and(|&at| now < at + ENDED_EVERY)
    }

    /// Whether the daemon has nothing under `session`, as far as its lists
    /// tell: nothing is known of it, and two in a row left it out. One
    /// does that too when its lookup fails, so none takes away what is
    /// known; only [`PullRequests::deleted`] does.
    fn is_gone(&self, session: &SessionId) -> bool {
        !self.sessions.contains_key(session)
            && self.left_out.get(session).is_some_and(|&lists| lists > 1)
    }

    /// Notes that a `list` that asked for `session` left it out. Whether it
    /// is gone since.
    fn omitted(&mut self, session: &SessionId) -> bool {
        let was = self.is_gone(session);
        *self.left_out.entry(session.clone()).or_default() += 1;
        self.is_gone(session) != was
    }

    /// Whether the daemon is still looking up something of `session`.
    fn is_looking(&self, session: &SessionId) -> bool {
        !self.left_out.contains_key(session)
            && self.sessions.get(session).is_some_and(still_looking)
    }

    /// A request sent now.
    fn asked(&self) -> Asked {
        Asked {
            connection: self.connection,
            events: self.events,
        }
    }

    /// Notes an event for `session`, newer than any answer to what was
    /// asked before.
    fn event(&mut self, session: &SessionId) {
        self.events += 1;
        self.last_event.insert(session.clone(), self.events);
    }

    /// Stores `set`, from an event. Whether it changed.
    fn evented(&mut self, session: &SessionId, set: SessionPullRequests) -> bool {
        self.event(session);
        self.store(session, set)
    }

    /// Stores `set`, from the answer to a request sent when `asked`, unless
    /// an event for `session` came since. Neither says which is newer, and
    /// the event may be: the daemon read the answer's set before it
    /// answered, and a change in between still arrives first, so the late
    /// answer would undo it. Skipping loses nothing as long as an event
    /// carries every change the answer could: rho sends each change of a
    /// followed session's set to its feed, and what a request read before
    /// it answers, and sends a session's events before an answer that
    /// names it (`show`, `link`, `unlink`). A session no one follows has no
    /// events, so its answers always store. Whether it changed.
    fn answered(&mut self, session: &SessionId, set: SessionPullRequests, asked: Asked) -> bool {
        if self
            .last_event
            .get(session)
            .is_some_and(|&at| at > asked.events)
        {
            return false;
        }
        self.store(session, set)
    }

    /// Takes `answer` to a request to `machine`'s daemon. An answer means
    /// the daemon serves pull requests and whatever failed before is over;
    /// a refusal comes back as people read it, noted first as
    /// [`Self::refused`] says.
    fn take<T>(
        &mut self,
        machine: &MachineId,
        answer: Result<T, PullRequestError>,
    ) -> Result<T, SharedString> {
        match answer {
            Ok(value) => {
                self.serving = Serving::Served;
                self.failed = None;
                Ok(value)
            }
            Err(error) => Err(self.refused(machine, error)),
        }
    }

    /// What `error` says of `machine`, as people read it: a daemon from
    /// before pull requests is [`Serving::Unserved`] from now on, and a
    /// failure of the daemon itself is [`Self::failed`]; what it refused
    /// of the request alone (`Invalid`, or its session is deleted) is only
    /// the caller's.
    fn refused(&mut self, machine: &MachineId, error: PullRequestError) -> SharedString {
        match error {
            PullRequestError::Unserved => {
                self.serving = Serving::Unserved;
                unserved(machine)
            }
            PullRequestError::Invalid(message)
            | PullRequestError::Daemon(DaemonError::SessionMissing(message)) => message.into(),
            PullRequestError::Daemon(error) => {
                let why = SharedString::from(error.to_string());
                self.failed = Some(why.clone());
                why
            }
        }
    }

    /// Whether the daemon serves pull requests, and why it last failed: to
    /// tell whether an answer changed them.
    fn health(&self) -> (Serving, Option<SharedString>) {
        (self.serving, self.failed.clone())
    }
}

/// Each session's pull requests, as each machine's daemon serves them.
/// Two request loops keep the daemons reading what is on screen: `list`
/// per machine for the sidebar's rows and the title bar, every
/// [`LIST_EVERY`], and `show` for the Pull request surface, every
/// [`SHOW_EVERY`]. Each runs one request at a time: a request asked for
/// while one is in flight is folded into one more after it. Neither runs
/// while the window is unfocused, for a machine that isn't connected, or
/// for one whose daemon is [`Serving::Unserved`].
pub(crate) struct PullRequests {
    /// Whose account acts, and what signs in to fetch pictures.
    forges: Entity<Forges>,
    /// How to act on a machine's pull requests, and fetch their pictures.
    workspaces: Entity<Workspaces>,
    machines: HashMap<MachineId, MachinePrs>,
    /// The sets each machine's last connection left, until the next one's
    /// first list: what the title bar and the sidebar say meanwhile, so a
    /// link that drops for a moment takes no mark away.
    left: HashMap<MachineId, HashMap<SessionId, SessionPullRequests>>,
    connections: u64,
    /// The sidebar's sessions, and the one on screen with those under it.
    listed: Vec<SessionKey>,
    /// Since when each is idle, of those listed since it last worked or was
    /// on screen. One that leaves the list keeps its time.
    idle: HashMap<SessionKey, Instant>,
    shown: Option<Shown>,
    /// The surface that asked for `shown`: two may show the same, and only
    /// the one that asked last can stop it.
    shown_by: Option<EntityId>,
    /// Reissues `show` for what is on screen.
    show: Cadence<Shown>,
    /// What the next `show` asks.
    next: PullRequestRead,
    /// Why the daemon refused the last `show` of each, until one is
    /// answered.
    show_refused: HashMap<Shown, SharedString>,
    focus: Focus,
    avatars: Avatars,
    /// The read of the artifacts of the PR last shown.
    artifacts: Task<()>,
    _forges_changed: gpui_kit::Subscription,
}

/// This session was deleted.
pub(crate) struct SessionDeleted(pub(crate) SessionKey);

impl EventEmitter<SessionDeleted> for PullRequests {}

impl PullRequests {
    pub(crate) fn new(
        forges: Entity<Forges>,
        workspaces: Entity<Workspaces>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        // A machine's forges answering changes whose account comments.
        let forges_changed = cx.observe(&forges, |_, _, cx| cx.notify());
        Self {
            forges,
            workspaces,
            machines: HashMap::new(),
            left: HashMap::new(),
            connections: 0,
            listed: Vec::new(),
            idle: HashMap::new(),
            shown: None,
            shown_by: None,
            show: Cadence::new(),
            next: PullRequestRead::Cached,
            show_refused: HashMap::new(),
            focus: Focus::Focused,
            avatars: Avatars::default(),
            artifacts: Task::ready(()),
            _forges_changed: forges_changed,
        }
    }

    /// `machine` connected to `daemon`, replacing what an earlier
    /// connection said: its listed sessions are listed, and what is on
    /// screen of it shown, at once.
    pub(crate) fn connected(
        &mut self,
        machine: &MachineId,
        daemon: Daemon,
        cx: &mut Context<'_, Self>,
    ) {
        self.connections += 1;
        self.machines.insert(
            machine.clone(),
            MachinePrs {
                connection: self.connections,
                daemon,
                serving: Serving::Asking,
                sessions: HashMap::new(),
                details: HashMap::new(),
                artifacts: HashMap::new(),
                failed: None,
                list: Cadence::new(),
                listed_at: HashMap::new(),
                left_out: HashMap::new(),
                events: 0,
                last_event: HashMap::new(),
                changes: changes::Reads::default(),
            },
        );
        // What they did while it was away may show only now.
        self.idle.retain(|session, _| session.machine != *machine);
        cx.notify();
        self.list_now(machine, cx);
        if self
            .shown
            .as_ref()
            .is_some_and(|shown| shown.session.machine == *machine)
        {
            // Whose account comments on it and fetches its images, asked
            // afresh: the connection dropped what was known.
            self.forges
                .update(cx, |forges, cx| forges.ensure_listed(machine, cx));
            self.show_now(cx);
        }
    }

    /// `machine`'s connection is gone, or the machine is: what it said
    /// goes with it, but for the marks ([`Self::left`]). A `show` still
    /// waiting on that connection goes too, as it would hold up the show of
    /// every machine's PRs.
    pub(crate) fn forget(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(gone) = self.machines.remove(machine) else {
            return;
        };
        if !gone.sessions.is_empty() {
            self.left.insert(machine.clone(), gone.sessions);
        }
        self.drop_show(|session| session.machine == *machine, cx);
        cx.notify();
    }

    /// Drops the `show` under way if it is of a session that `is_gone`. One
    /// asked for after it, of another's PR, goes now.
    fn drop_show(&mut self, is_gone: impl Fn(&SessionKey) -> bool, cx: &mut Context<'_, Self>) {
        let last = self.show.last.as_ref();
        let waiting =
            self.show.is_running() && last.is_some_and(|(shown, _)| is_gone(&shown.session));
        if waiting && self.show.cancel() {
            self.show_now(cx);
        }
    }

    /// `session` was deleted: what is known of it goes, and nothing asked
    /// before brings it back.
    pub(crate) fn deleted(&mut self, session: &SessionKey, cx: &mut Context<'_, Self>) {
        self.idle.remove(session);
        if let Some(entry) = self.machines.get_mut(&session.machine) {
            entry.event(&session.id);
            entry.sessions.remove(&session.id);
        }
        // Its daemon would refuse to show it, as if it failed.
        self.shown.take_if(|shown| shown.session == *session);
        self.drop_show(|shown| shown == session, cx);
        cx.emit(SessionDeleted(session.clone()));
        cx.notify();
    }

    /// `session`'s daemon says its set is now `set`. When that moved the PR
    /// on screen past the detail last read of it, it is shown again now.
    pub(crate) fn replaced(
        &mut self,
        session: &SessionKey,
        set: SessionPullRequests,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.machines.get_mut(&session.machine) else {
            return;
        };
        // An event answers no request, so it leaves `failed` alone: only
        // an answer says the daemon is over what kept it from answering.
        if entry.serving == Serving::Asking {
            entry.serving = Serving::Served;
        }
        if !entry.evented(&session.id, set) {
            return;
        }
        cx.notify();
        self.show_if_moved(session, cx);
    }

    /// The window gained the focus or lost it: requests wait while it is
    /// unfocused, but for [`Self::work_changed`]'s, and whatever is due goes
    /// when it comes back.
    pub(crate) fn set_focus(&mut self, focus: Focus, cx: &mut Context<'_, Self>) {
        if self.focus == focus {
            return;
        }
        self.focus = focus;
        if focus == Focus::Focused {
            self.show_when_due(cx);
            let machines: Vec<MachineId> = self.machines.keys().cloned().collect();
            for machine in machines {
                self.list_when_due(&machine, cx);
            }
        }
    }

    /// The sessions at work on `machine` changed. While the window is
    /// unfocused it is listed for that alone: whether a lead's turn is news
    /// to the user depends on what its sessions watch, which changes as
    /// they work.
    pub(crate) fn work_changed(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        if self.focus == Focus::Unfocused {
            self.list_unfocused_too(machine, cx);
        }
    }

    /// Lists `listed` for the sidebar: its sessions, and the one on screen
    /// with those under it, each on its machine. A machine that gained one
    /// is listed at once. Those not in `closely` do nothing now, and may
    /// rest ([`MachinePrs::rests`]).
    pub(crate) fn set_listed(
        &mut self,
        listed: Vec<SessionKey>,
        closely: &HashSet<&SessionKey>,
        cx: &mut Context<'_, Self>,
    ) {
        let now = cx.background_executor().now();
        self.idle.retain(|session, _| !closely.contains(session));
        for session in &listed {
            if !closely.contains(session) && !self.idle.contains_key(session) {
                self.idle.insert(session.clone(), now);
            }
        }
        if self.listed == listed {
            return;
        }
        let before: HashSet<&SessionKey> = self.listed.iter().collect();
        let gained: HashSet<MachineId> = listed
            .iter()
            .filter(|session| !before.contains(session))
            .map(|session| session.machine.clone())
            .collect();
        self.listed = listed;
        for machine in gained {
            self.list_now(&machine, cx);
        }
    }

    /// `session` is followed from this attach or observe on, so changes to
    /// its set arrive as events. rho sends none for a change made before,
    /// so one since the last list would wait for the next, up to
    /// [`LIST_EVERY`]: its machine is listed now. While the window is
    /// unfocused nothing is listed, and the next list waits for its period.
    pub(crate) fn followed(&mut self, session: &SessionKey, cx: &mut Context<'_, Self>) {
        if self.reads_unlinked(&session.machine) {
            // Which hosts' PRs a link in it may open here.
            self.forges
                .update(cx, |forges, cx| forges.ensure_listed(&session.machine, cx));
        }
        if self.listed.contains(session) {
            self.list_now(&session.machine, cx);
        }
    }

    /// Shows `shown` for `surface`, the Pull request surface on screen, in
    /// place of what another showed. What wasn't shown in the last
    /// [`SHOW_EVERY`] is shown at once.
    pub(crate) fn show(&mut self, surface: EntityId, shown: Shown, cx: &mut Context<'_, Self>) {
        self.shown_by = Some(surface);
        if self.shown.as_ref() == Some(&shown) {
            return;
        }
        if self.show.is_running() && !self.show.was_for(&shown) {
            // One for this follows the one under way for another.
            self.show.again();
        }
        let machine = shown.session.machine.clone();
        // The branch route can now name a different PR than the one that
        // armed the timer, even in the same session.
        let missing = self
            .summary(&shown)
            .is_some_and(|pr| self.detail(&machine, &pr.id).is_none());
        self.shown = Some(shown);
        // Whose account comments on it.
        self.forges
            .update(cx, |forges, cx| forges.ensure_listed(&machine, cx));
        if missing {
            self.show_now(cx);
        } else {
            self.show_when_due(cx);
        }
        cx.notify();
    }

    /// Stops showing for `surface`, as it left the screen. Another surface
    /// may show already, as tabs switch: what it shows stays.
    pub(crate) fn hide(&mut self, surface: EntityId, cx: &mut Context<'_, Self>) {
        if self.shown_by != Some(surface) {
            return;
        }
        self.shown_by = None;
        self.shown = None;
        if !self.show.is_running() {
            // Nothing to show: a timer waiting for the next show goes.
            self.show.task = Task::ready(());
        }
        cx.notify();
    }

    /// Shows what is on screen now with `read: fresh`, as a turn ended,
    /// which may have changed the PR.
    pub(crate) fn show_fresh(&mut self, cx: &mut Context<'_, Self>) {
        self.next = PullRequestRead::Fresh;
        self.show_now(cx);
    }

    /// Refresh: [`Self::show_fresh`], and pictures that didn't load are
    /// asked for again, and so are the machine's forges, one of which the
    /// user may have just signed in to.
    pub(crate) fn refresh(&mut self, cx: &mut Context<'_, Self>) {
        self.avatars.forget_failed();
        if let Some(shown) = &self.shown {
            let machine = shown.session.machine.clone();
            self.forges
                .update(cx, |forges, cx| forges.list_again(&machine, cx));
        }
        self.show_fresh(cx);
    }

    /// Whether `machine`'s daemon serves pull requests; `None` while the
    /// machine isn't connected.
    pub(crate) fn serving(&self, machine: &MachineId) -> Option<Serving> {
        self.machines.get(machine).map(|entry| entry.serving)
    }

    /// Whether a show is on its way, or waits for the one on its way.
    pub(crate) fn is_showing(&self) -> bool {
        self.show.is_running()
    }

    /// `session`'s set, once its daemon answered with one.
    pub(crate) fn of(&self, session: &SessionKey) -> Option<&SessionPullRequests> {
        self.machines
            .get(&session.machine)?
            .sessions
            .get(&session.id)
    }

    /// Whether `session`'s daemon has nothing under it, as far as its lists
    /// tell.
    pub(crate) fn is_gone(&self, session: &SessionKey) -> bool {
        self.machines
            .get(&session.machine)
            .is_some_and(|entry| entry.is_gone(&session.id))
    }

    /// `session`'s link to PR `id`, as its daemon last said, whichever way
    /// either spells it.
    pub(crate) fn link_to(
        &self,
        session: &SessionKey,
        id: &PullRequestId,
    ) -> Option<&LinkedPullRequest> {
        let linked = &self.of(session)?.linked;
        linked.iter().find(|link| same_pr(&link.id, id))
    }

    /// The summary of what `shown` names, once the daemon found or read
    /// it: what [`Self::reading`] shows as [`Seen::Pr`].
    pub(crate) fn summary(&self, shown: &Shown) -> Option<&PullRequestSummary> {
        match self.reading(shown).seen {
            Seen::Pr(summary) => Some(summary),
            Seen::Disconnected(_) | Seen::Unserved(_) | Seen::Looking | Seen::Nothing(_) => None,
        }
    }

    /// The detail of PR `id` as `machine`'s daemon last showed it; it may
    /// be older than its summary.
    pub(crate) fn detail(
        &self,
        machine: &MachineId,
        id: &PullRequestId,
    ) -> Option<&PullRequestDetail> {
        self.machines.get(machine)?.details.get(id)
    }

    /// The PR that marks `session` on its sidebar row and in its title
    /// bar: its branch's, else the last linked one read, which the Pull
    /// request surface opens on ([`Self::which`]). Those of the repositories
    /// its folder holds aren't its own: only its panel shows them.
    pub(crate) fn mark(&self, session: &SessionKey) -> Option<Mark<'_>> {
        let left = || self.left.get(&session.machine)?.get(&session.id);
        let set = self.of(session).or_else(left)?;
        let pr = set.branch_pull_request().or_else(|| {
            set.linked
                .iter()
                .rev()
                .find_map(|linked| linked.summary.as_ref())
        })?;
        Some(Mark {
            pr,
            watched: set.link(&pr.id).is_some_and(|link| link.watched),
            more: set
                .linked
                .iter()
                .filter(|linked| linked.id != pr.id)
                .count(),
        })
    }

    /// Every session whose agent watches a pull request, as the daemons
    /// last said: its daemon wakes it when the PR changes, so the session
    /// isn't done while it does. Of a session no longer listed, that is
    /// what its daemon said while it was.
    pub(crate) fn watching(&self) -> HashSet<SessionKey> {
        let heard = self.machines.iter();
        heard
            .map(|(machine, entry)| (machine, &entry.sessions))
            .chain(&self.left)
            .flat_map(|(machine, sessions)| {
                sessions
                    .iter()
                    .filter(|(_, set)| set.linked.iter().any(|linked| linked.watched))
                    .map(|(session, _)| SessionKey::new(machine.clone(), session.clone()))
            })
            .collect()
    }

    /// Resolve a specific target to its daemon spelling and read route.
    pub(crate) fn target(&self, session: &SessionKey, id: &PullRequestId) -> Option<Selection> {
        let pr = set_prs(self.of(session)?).find(|pr| same_pr(pr.id, id))?;
        let id = pr.id.clone();
        Some(match pr.from {
            PrFrom::Branch => Selection::Branch(id),
            PrFrom::Link => Selection::Linked(id),
            PrFrom::Repo(folder) => Selection::Repo(id, folder.clone()),
        })
    }

    /// The PRs of `tree`, each under its owner: those the Pull request
    /// surface of its top session lists, and shows from a link.
    pub(crate) fn of_tree(&self, tree: &PrTree) -> Vec<TreePr<'_>> {
        tree.pull_requests(|session| self.of(session))
    }

    /// The PR at `url`, if it is one of `tree`'s or the machine of its top
    /// session can read it: a link to it opens in the Pull request surface,
    /// and any other in the browser, as one to its changes where its machine
    /// can't read them.
    pub(crate) fn at_url(&self, tree: &PrTree, url: &str, cx: &App) -> Option<PrLink> {
        let (page, part) = PrPart::split(url);
        let at = |other: &str| web_link::same_page(other, page);
        let listed = self.of_tree(tree).into_iter().find(|pr| {
            pr.link.is_some_and(|link| at(&link.url))
                || pr.summary.is_some_and(|summary| at(&summary.url))
        });
        if let Some(pr) = listed {
            return self.panel_link(&tree.members[pr.owner].id, pr.id, part);
        }
        self.unlisted(tree, &link::id_at(page)?, page, part, cx)
    }

    /// The transcript's news identifies the PR even when its address differs from the
    /// one the forge lists. The same parts can open here as for a web link.
    pub(crate) fn at_card(
        &self,
        tree: &PrTree,
        id: &PullRequestId,
        url: &str,
        cx: &App,
    ) -> Option<PrLink> {
        let (page, part) = PrPart::split(url);
        match self.owner(tree, id) {
            Some(owner) => self.panel_link(owner, id, part),
            None => self.unlisted(tree, id, page, part, cx),
        }
    }

    /// PR `id`, at `page` and none of `tree`'s, if the machine of its top
    /// session can read it.
    fn unlisted(
        &self,
        tree: &PrTree,
        id: &PullRequestId,
        page: &str,
        part: Option<PrPart>,
        cx: &App,
    ) -> Option<PrLink> {
        let top = &tree.members.first()?.id;
        let is_served = BUILT_IN.contains(&id.host.as_str())
            || self.forges.read(cx).serves(&top.machine, &id.host);
        if !is_served || !self.reads_unlinked(&top.machine) {
            return None;
        }
        Some(PrLink {
            page: Some(page.to_owned().into()),
            ..self.panel_link(top, id, part)?
        })
    }

    /// Whether `machine`'s rho reads a PR that no session has.
    fn reads_unlinked(&self, machine: &MachineId) -> bool {
        let entry = self.machines.get(machine);
        entry.is_some_and(|entry| entry.daemon.info().reads_unlinked())
    }

    fn panel_link(
        &self,
        owner: &SessionKey,
        id: &PullRequestId,
        part: Option<PrPart>,
    ) -> Option<PrLink> {
        if part == Some(PrPart::Changes)
            && self.offers_changes(&owner.machine, &id.host) != Some(OffersChanges::Yes)
        {
            return None;
        }
        Some(PrLink {
            id: id.clone(),
            part,
            page: None,
        })
    }

    /// The session of `tree` that PR `id` shows under, if it is one of the
    /// tree's.
    pub(crate) fn owner<'t>(&self, tree: &'t PrTree, id: &PullRequestId) -> Option<&'t SessionKey> {
        let prs = self.of_tree(tree);
        let pr = prs.iter().find(|pr| same_pr(pr.id, id))?;
        Some(&tree.members[pr.owner].id)
    }

    /// Links the PR `text` names to `session`, as the user typed it; the
    /// daemon reads it. Answers with the PR it named, or why not, as the
    /// daemon says it.
    pub(crate) fn link(
        &mut self,
        session: &SessionKey,
        text: String,
        cx: &mut Context<'_, Self>,
    ) -> Task<Result<PullRequestId, SharedString>> {
        let entry = match self.served(&session.machine) {
            Ok(entry) => entry,
            Err(why) => return Task::ready(Err(why)),
        };
        let (daemon, asked, session) = (entry.daemon.clone(), entry.asked(), session.clone());
        cx.spawn(async move |this, cx| {
            let answer = daemon.link_pull_request(&session.id, &text).await;
            this.update(cx, |this, cx| {
                let Some(entry) = this.current(&session.machine, asked) else {
                    return Err(not_connected(&session.machine));
                };
                let linked = entry.take(&session.machine, answer).map(|response| {
                    entry.answered(&session.id, response.pull_requests, asked);
                    response.pull_request
                });
                cx.notify();
                linked
            })
            .unwrap_or_else(|_| Err(GONE.into()))
        })
    }

    /// Unlinks PR `id` from `session`, ending the agent's watch on it if
    /// it watched it. Answers with why not, as the daemon says it.
    pub(crate) fn unlink(
        &mut self,
        session: &SessionKey,
        id: &PullRequestId,
        cx: &mut Context<'_, Self>,
    ) -> Task<Result<(), SharedString>> {
        // The link's own `url`, never `owner/name#N`, which the daemon
        // reads as github.com.
        let text = self.link_to(session, id).map(|link| link.url.clone());
        let entry = match self.served(&session.machine) {
            Ok(entry) => entry,
            Err(why) => return Task::ready(Err(why)),
        };
        let Some(text) = text else {
            // Unlinked already.
            return Task::ready(Ok(()));
        };
        let (daemon, asked, session) = (entry.daemon.clone(), entry.asked(), session.clone());
        cx.spawn(async move |this, cx| {
            let answer = daemon.unlink_pull_request(&session.id, &text).await;
            this.update(cx, |this, cx| {
                let Some(entry) = this.current(&session.machine, asked) else {
                    return Err(not_connected(&session.machine));
                };
                let unlinked = entry.take(&session.machine, answer).map(|set| {
                    entry.answered(&session.id, set, asked);
                });
                cx.notify();
                unlinked
            })
            .unwrap_or_else(|_| Err(GONE.into()))
        })
    }

    /// The picture of a post's author, served at `url`
    /// ([`rho_ui_core::PullRequestPost::avatar_url`]), once fetched.
    pub(crate) fn avatar(&self, url: &str) -> Option<Arc<Image>> {
        self.avatars.get(url)
    }

    /// Why nothing can be done to `machine`'s pull requests: its rho is from
    /// before it chose the forge that acts on each.
    pub(crate) fn too_old_to_act(&self, machine: &MachineId, cx: &App) -> Option<SharedString> {
        let too_old = self.forges.read(cx).too_old(machine, cx);
        too_old.then(|| cannot_act(machine))
    }

    /// The login that comments on `host`'s pull requests from `machine`,
    /// once its forge named one.
    pub(crate) fn login<'a>(
        &self,
        machine: &MachineId,
        host: &str,
        cx: &'a App,
    ) -> Option<&'a str> {
        self.forges.read(cx).login(machine, host)
    }

    /// The page of the PR of `summary` that shows its changes, on GitHub:
    /// other forges have theirs at addresses of their own.
    pub(crate) fn changes_page(
        &self,
        machine: &MachineId,
        summary: &PullRequestSummary,
        cx: &App,
    ) -> Option<String> {
        let host = &summary.id.host;
        let is_github =
            host.eq_ignore_ascii_case("github.com") || self.forges.read(cx).is_gh(machine, host);
        let page = web_link::web_url(&summary.url).filter(|_| is_github)?;
        Some(format!("{}/files", page.trim_end_matches('/')))
    }

    /// The forge whose pictures PR `shown` shows, and how its machine signs
    /// in to it; `None` until the daemon found the PR.
    pub(crate) fn picture_site(&self, shown: &Shown, cx: &App) -> Option<Site> {
        let host = match (self.summary(shown), &shown.which) {
            (Some(summary), _) => &summary.id.host,
            (None, Which::Linked(id) | Which::Unlinked(id)) => &id.host,
            (None, Which::Branch | Which::Repo(_)) => return None,
        };
        let machine = &shown.session.machine;
        Some(Site {
            machine: machine.clone(),
            host: host.clone(),
            signing: self.forges.read(cx).signing(machine, host),
        })
    }

    /// Does `act` to its PR, the one on screen, through its machine's
    /// daemon, which chooses the forge by the PR's host, then has the PR
    /// read again to show what it did, or what moved if it was refused. One
    /// that changed the PR's state is done once that read lands or fails, on
    /// screen or not, so no one acts on the state it left behind. A refusal
    /// is told at once.
    pub(crate) fn act(
        &mut self,
        act: ForgeActParams,
        cx: &mut Context<'_, Self>,
    ) -> Task<Result<(), SharedString>> {
        let Some(mut shown) = self.shown.clone() else {
            return Task::ready(Err("No pull request is on screen.".into()));
        };
        let comments = matches!(act.action, ForgePullRequestAction::Comment { .. });
        let host = self.workspaces.read(cx).forges(&shown.session.machine);
        cx.spawn(async move |this, cx| {
            let host = host.map_err(|why| SharedString::from(why.to_string()))?;
            let acted = host.act_on_pull_request(&act).await;
            let acted = acted.map_err(|why| SharedString::from(why.to_string()));
            let read = this.update(cx, |this, cx| {
                // Its branch may have moved on, and left it to its link.
                if let Some(target) = this.target(&shown.session, &act.pull_request) {
                    shown.which = target.which();
                }
                this.read_again(shown, cx)
            });
            let Ok(read) = read else { return acted };
            if comments || acted.is_err() {
                read.detach();
            } else {
                // Why it couldn't be read shows on the PR.
                let _ = read.await;
            }
            acted
        })
    }

    /// Has the daemon read the PR `shown` names from its forge now, on
    /// screen or not. Ends once the answer lands, with why if the daemon
    /// refused.
    pub(crate) fn read_again(
        &self,
        shown: Shown,
        cx: &Context<'_, Self>,
    ) -> Task<Result<(), SharedString>> {
        let entry = match self.served(&shown.session.machine) {
            Ok(entry) => entry,
            Err(why) => return Task::ready(Err(why)),
        };
        let Some(target) = entry.show_target(&shown) else {
            // Unlinked since.
            return Task::ready(Ok(()));
        };
        let (daemon, asked) = (entry.daemon.clone(), entry.asked());
        cx.spawn(async move |this, cx| {
            let read = PullRequestRead::Fresh;
            let answer = target.ask(&daemon, &shown.session.id, read).await;
            this.update(cx, |this, cx| {
                this.showed(&shown, asked, answer, cx);
                this.show_refused.get(&shown).cloned().map_or(Ok(()), Err)
            })
            .unwrap_or_else(|_| Err(GONE.into()))
        })
    }

    /// `machine`'s state, if it is connected and its daemon may serve pull
    /// requests; else what to say instead.
    fn served(&self, machine: &MachineId) -> Result<&MachinePrs, SharedString> {
        let entry = self
            .machines
            .get(machine)
            .ok_or_else(|| not_connected(machine))?;
        if entry.serving == Serving::Unserved {
            return Err(unserved(machine));
        }
        Ok(entry)
    }

    /// `machine`'s state, while it is still on the connection a request
    /// was `asked` on: an answer sent on an earlier one is dropped.
    fn current(&mut self, machine: &MachineId, asked: Asked) -> Option<&mut MachinePrs> {
        self.machines
            .get_mut(machine)
            .filter(|entry| entry.connection == asked.connection)
    }

    /// Shows what is on screen again now if it is of `session`, whose set
    /// just changed, and its summary moved past the detail last read of it,
    /// or no detail was read yet.
    fn show_if_moved(&mut self, session: &SessionKey, cx: &mut Context<'_, Self>) {
        let moved = self
            .shown
            .as_ref()
            .filter(|shown| shown.session == *session)
            .and_then(|shown| self.summary(shown))
            .is_some_and(|summary| {
                self.detail(&session.machine, &summary.id)
                    .is_none_or(|detail| detail.summary != *summary)
            });
        if moved {
            self.show_now(cx);
        }
    }

    /// Shows now if what is on screen wasn't shown in the last
    /// [`SHOW_EVERY`], else once it is due.
    fn show_when_due(&mut self, cx: &mut Context<'_, Self>) {
        let Some(shown) = &self.shown else {
            return;
        };
        if self.serving(&shown.session.machine) == Some(Serving::Unserved) {
            return;
        }
        if arm(&mut self.show, shown, SHOW_EVERY, Self::show_now, cx) == Due::Now {
            self.show_now(cx);
        }
    }

    /// Shows what is on screen now, or once the show under way ends.
    fn show_now(&mut self, cx: &mut Context<'_, Self>) {
        if self.show.again() || self.focus == Focus::Unfocused {
            return;
        }
        let Some(shown) = self.shown.clone() else {
            return;
        };
        let Ok(entry) = self.served(&shown.session.machine) else {
            // Its connection, if it comes, shows it.
            return;
        };
        let Some(target) = entry.show_target(&shown) else {
            return;
        };
        let (daemon, asked) = (entry.daemon.clone(), entry.asked());
        let read = std::mem::take(&mut self.next);
        self.show
            .start(shown.clone(), cx.background_executor().now());
        self.show.task = cx.spawn(async move |this, cx| {
            let answer = target.ask(&daemon, &shown.session.id, read).await;
            let _ = this.update(cx, |this, cx| {
                let again = this.show.finish();
                this.showed(&shown, asked, answer, cx);
                // Whatever it answered, who waits for its end hears of it.
                cx.notify();
                // What it answered may have started the next.
                if again && !this.show.is_running() {
                    this.show_now(cx);
                } else {
                    this.show_when_due(cx);
                }
            });
        });
    }

    /// Takes the answer to a `show` of `shown` sent when `asked`. A
    /// refusal stays with what it showed, and what was shown before stays,
    /// with why it may be out of date, unless the session was deleted.
    fn showed(
        &mut self,
        shown: &Shown,
        asked: Asked,
        answer: ShowAnswer,
        cx: &mut Context<'_, Self>,
    ) {
        let machine = &shown.session.machine;
        let Some(entry) = self.current(machine, asked) else {
            return;
        };
        let missing = matches!(
            answer,
            Err(PullRequestError::Daemon(DaemonError::SessionMissing(_)))
        );
        if missing {
            return self.deleted(&shown.session, cx);
        }
        let before = entry.health();
        let mut stored = false;
        let mut read = None;
        let mut detailed = None;
        let refused = match entry.take(machine, answer) {
            Ok((set, detail)) => {
                stored = set.is_some_and(|set| entry.answered(&shown.session.id, set, asked));
                if let Some(detail) = detail {
                    let id = detail.summary.id.clone();
                    detailed = Some(id.clone());
                    if entry.details.get(&id) != Some(&*detail) {
                        entry.details.insert(id.clone(), *detail);
                        read = Some(id);
                    }
                }
                None
            }
            Err(why) => Some(why),
        };
        let mut changed = stored || entry.health() != before;
        let was_refused = match refused {
            Some(why) => self.show_refused.insert(shown.clone(), why.clone()) != Some(why),
            None => self.show_refused.remove(shown).is_some(),
        };
        changed |= was_refused;
        let detail = read.and_then(|id| self.machines.get(machine)?.details.get(&id));
        if let Some(detail) = detail {
            self.avatars.queue(detail, machine);
            changed = true;
        }
        if changed {
            cx.notify();
            self.fetch_next_avatar(cx);
        }
        if let Some(id) = detailed {
            self.read_artifacts(machine, id, cx);
        }
        if stored {
            self.show_if_moved(&shown.session, cx);
        }
    }

    /// Whether `session` is among those listed.
    #[cfg(test)]
    pub(crate) fn lists(&self, session: &SessionKey) -> bool {
        self.listed.contains(session)
    }

    /// Whether a `list` is under way on `machine`.
    #[cfg(test)]
    pub(crate) fn is_listing(&self, machine: &MachineId) -> bool {
        self.machines
            .get(machine)
            .is_some_and(|entry| entry.list.is_running())
    }

    /// How often `machine` is listed: [`LOOKING_EVERY`] while its last
    /// answer holds a listed session still looking, else [`LIST_EVERY`].
    fn list_period(&self, machine: &MachineId) -> Duration {
        let Some(entry) = self.machines.get(machine) else {
            return LIST_EVERY;
        };
        let mut listed = self
            .listed
            .iter()
            .filter(|session| session.machine == *machine);
        if listed.any(|session| entry.is_looking(&session.id)) {
            LOOKING_EVERY
        } else {
            LIST_EVERY
        }
    }

    /// Lists `machine`'s listed sessions now if they are due, else once
    /// they are; not for a daemon from before pull requests.
    fn list_when_due(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let period = self.list_period(machine);
        let Some(entry) = self.machines.get_mut(machine) else {
            return;
        };
        if entry.serving == Serving::Unserved {
            return;
        }
        let then = machine.clone();
        let list = arm(
            &mut entry.list,
            &(),
            period,
            move |this, cx| this.list_now(&then, cx),
            cx,
        );
        if list == Due::Now {
            self.list_now(machine, cx);
        }
    }

    /// Lists `machine`'s listed sessions now, or once the list under way
    /// ends, unless the window is unfocused.
    fn list_now(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        if self.focus == Focus::Focused {
            self.list_unfocused_too(machine, cx);
        }
    }

    /// [`Self::list_now`], whether or not the window has the focus.
    fn list_unfocused_too(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(entry) = self.machines.get_mut(machine) else {
            return;
        };
        if entry.list.again() || entry.serving == Serving::Unserved {
            return;
        }
        let now = cx.background_executor().now();
        let mut listed = self
            .listed
            .iter()
            .filter(|session| session.machine == *machine)
            .peekable();
        if listed.peek().is_none() {
            return;
        }
        let sessions: Vec<SessionId> = listed
            .filter(|session| {
                let idle = self.idle.get(session);
                !idle.is_some_and(|&idle| entry.rests(&session.id, idle, now))
            })
            .map(|session| session.id.clone())
            .collect();
        let (daemon, asked) = (entry.daemon.clone(), entry.asked());
        entry.list.start((), now);
        if sessions.is_empty() {
            // All of them rest: none is due before the next period.
            entry.list.finish();
            self.list_when_due(machine, cx);
            return;
        }
        let machine = machine.clone();
        entry.list.task = cx.spawn(async move |this, cx| {
            let answer = daemon.list_pull_requests(&sessions).await;
            let _ = this.update(cx, |this, cx| {
                this.list_answered(&machine, asked, now, &sessions, answer, cx);
            });
        });
    }

    /// Takes the answer to a `list` of `named` sent to `machine` when
    /// `asked`, at `sent`, and schedules the next.
    fn list_answered(
        &mut self,
        machine: &MachineId,
        asked: Asked,
        sent: Instant,
        named: &[SessionId],
        answer: Result<Vec<(SessionId, SessionPullRequests)>, PullRequestError>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.current(machine, asked) else {
            return;
        };
        let before = entry.health();
        // What the daemon refused of the list alone has no one to tell: the
        // next list asks again.
        let answered = entry.take(machine, answer);
        let mut gone = false;
        if let Ok(sets) = &answered {
            let told: HashSet<&SessionId> = sets.iter().map(|(session, _)| session).collect();
            for session in named {
                entry.listed_at.insert(session.clone(), sent);
                if !told.contains(session) {
                    gone |= entry.omitted(session);
                }
            }
        }
        let sets = answered.unwrap_or_default();
        let mut stored = Vec::new();
        for (session, set) in sets {
            if entry.answered(&session, set, asked) {
                stored.push(session);
            }
        }
        let changed = gone || !stored.is_empty() || entry.health() != before;
        let heard = entry.failed.is_none();
        let again = entry.list.finish();
        let changed = (heard && self.left.remove(machine).is_some()) || changed;
        // Every notify redraws the sidebar and syncs the panel's tabs: only
        // when something changed.
        if changed {
            cx.notify();
        }
        // As for an event: only the shown session's own set can move its PR.
        for session in stored {
            self.show_if_moved(&SessionKey::new(machine.clone(), session), cx);
        }
        if again {
            self.list_unfocused_too(machine, cx);
        } else {
            self.list_when_due(machine, cx);
        }
    }

    /// Fetches the next picture waiting, unless a fetch runs; its end
    /// starts the one after. One that doesn't load leaves its author's
    /// initials, and says why on stderr, unless its machine's rho is too
    /// old to fetch any.
    fn fetch_next_avatar(&mut self, cx: &mut Context<'_, Self>) {
        let (host, url) = loop {
            let Some((machine, url)) = self.avatars.start_next() else {
                return;
            };
            match self.workspaces.read(cx).host(&machine) {
                Ok(host) => break (host, url),
                Err(NoHost::Unconnected) => self.avatars.abandon(&url, &machine),
                Err(NoHost::Older { .. }) => self.avatars.finish(&url, None),
            }
        };
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let picture = forge::picture::avatar(&host, &url, &executor).await;
            let picture = picture.inspect_err(|why| report_avatar(&url, why)).ok();
            let _ = this.update(cx, |this, cx| {
                this.avatars.finish(&url, picture);
                cx.notify();
                this.fetch_next_avatar(cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use rho_ui_core::{
        PullRequestLinkOrigin, PullRequestRollup, PullRequestTrouble, RepoPullRequest,
    };

    use super::*;

    /// A session whose links all merged is listed as often as its folder's
    /// repositories need: within seconds while one is looked up, and every
    /// minute while one has an open pull request or couldn't be read.
    #[test]
    fn a_folders_repositories_keep_a_session_from_resting() {
        use PullRequestState::{Merged, Open};
        let pr = |number, state| {
            let id = PullRequestId::new("github.com", "acme", "app", number);
            PullRequestSummary::new(id, "", "", state, PullRequestRollup::Passing, "", "")
        };
        let found = |state| BranchLookup::Found {
            pull_request: Box::new(pr(2, state)),
        };
        let trouble = || Some(PullRequestTrouble::NotInstalled);
        // What a repository's lookup says, and whether the daemon still
        // looks and whether all of it ended.
        let cases = [
            (found(Merged), None, (false, true)),
            (BranchLookup::DefaultBranch, None, (false, true)),
            (found(Open), None, (false, false)),
            (found(Merged), trouble(), (false, false)),
            (BranchLookup::Looking, None, (true, false)),
            (BranchLookup::Looking, trouble(), (false, false)),
        ];
        let origin = PullRequestLinkOrigin::Agent;
        let mut link = LinkedPullRequest::new(pr(1, Merged).id, "", origin, 1);
        link.summary = Some(pr(1, Merged));
        for (lookup, trouble, expected) in cases {
            let case = format!("{lookup:?}, {trouble:?}");
            let branch = |lookup, trouble| BranchPullRequest::new(None, lookup, trouble);
            let repo = |folder, branch| RepoPullRequest::new(HostPath::new(folder), branch);
            let repos = vec![
                repo("/w/docs", branch(BranchLookup::None, None)),
                repo("/w/app", branch(lookup, trouble)),
            ];
            let own = branch(BranchLookup::NotGit, None);
            let set = SessionPullRequests::new(Some(own), vec![link.clone()]);
            let set = set.with_repos(repos, 0, false);
            assert_eq!((still_looking(&set), all_ended(&set)), expected, "{case}");
        }
    }
}
