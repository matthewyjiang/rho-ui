//! The sidebar's data: every listed session of every machine as a flat row,
//! newest first, which shelf each is on, and the items the sidebar's one
//! scrolling list shows: each machine's bot (`bot`), drafts of new sessions
//! the user left unsent, active sessions, the leads ([`Kind::Lead`]) first,
//! then the others, each part under a header that folds it ([`Section`])
//! when there are leads, and ranked as an inbox by what they want of the
//! user (`Attention`), a gap, then the header of those at work without the user (`working`) and
//! each shelf's, and, when it's open, its newest
//! [`SHELF_PAGE`] sessions, then a Show more that adds as many again. A
//! session represents the sessions it started (`family`) until a search or
//! filter lists each match separately. A [`Filter`] hides machines and
//! keeps to chosen projects: a session shows for any project it works in (see rho-ui's
//! `project_stack`), and a lead given none shows always. Plain data with
//! no GUI code; rho-ui's sidebar draws it.
//!
//! Which sessions are Done is their daemons' to say, the same on every
//! client: [`SessionList::set_last_turns`] takes what the jobs say, and
//! [`SessionList::mark_on_screen_seen`] names the session to tell its
//! daemon a person saw. One whose turn failed says so instead
//! ([`Status::Failed`]).

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    iter,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use crate::{
    session_control::Whereabouts, visible::visible_line, Bot, BotFace, BotId, Child, DaemonId,
    InputRequest, JobActivity, Kind, LastTurn, MachineId, MachineStarter, Place, QueuePlace,
    RowPlace, RunEnd, Runtime, SessionAddress, SessionControl, SessionId, SessionKey, SessionMark,
    TurnInstant,
};

mod agents;
pub use agents::{AgentsLine, AgentsPart, Stage, Stages};
mod bot;
pub use bot::{is_in_bot_folder, BotDoes, BotSeat, UNREAD};
mod family;
mod headline;
mod lead_tree;
mod order;
mod pr_tree;
mod remote;
mod seen;
pub mod shelf;
mod working;

use family::{Agents, Families, Rank};
pub use family::{Audience, Counts, Family, FamilyMarks, Fold};
pub use headline::Headline;
pub use lead_tree::{
    AskLine, LeadSummary, LeadTree, PrState, Progress, Rollup, Says, Stream, StreamKind,
};
pub use order::{Elsewhere, Landing, Spot, Step};
pub use pr_tree::{
    Check, EndedOf, EndedPrs, FoldEnded, Listing, Naming, Note, PrList, PrMember, PrTree, Standing,
    TreePr, Urgency,
};
pub use remote::{Heard, Origin, RemoteSession, StartedBy};
use seen::Seen;
use shelf::Shelf;

/// What a session is doing, for the status at the right of its row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Activity {
    /// No turn runs, and nothing waits.
    #[default]
    Idle,
    /// A turn is running; it started at this moment, `None` where nothing
    /// says when.
    Working(Option<TurnInstant>),
    /// The session waits for a person; the first request arrived at this
    /// moment, `None` where nothing says when.
    Waiting(Option<TurnInstant>),
    /// It asks only questions a session holds, which answers them or
    /// passes them on ([`crate::InputRequest::holder`]).
    Asking,
    /// No turn runs, but background work a turn started does, such as a
    /// subagent or a process: the session waits on it.
    Background,
    /// Its runtime couldn't restore the conversation, as only its open view
    /// knows: it takes no more turns.
    Lost,
    /// It waits for a slot in a concurrency budget: where, once the daemon
    /// places it.
    Queued(Option<QueuePlace>),
    /// A subagent's run is over.
    Ended(RunEnd),
}

impl Activity {
    /// Whether nothing of it runs: at rest, or a subagent whose run ended.
    pub fn is_idle(self) -> bool {
        matches!(self, Activity::Idle | Activity::Ended(_))
    }
}

/// What a session wants of the user, which orders the unpinned rows of the
/// active list, first to last: the list reads as an inbox.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Attention {
    /// It waits for an answer.
    Asks,
    /// Its turn failed since a person last saw it.
    Failed,
    /// Its turn ended since a person last saw it.
    Done,
    /// At rest, and seen.
    #[default]
    Rests,
    /// A turn, or the background work one left, runs without the user, or
    /// its agent watches a pull request, which wakes it without the user.
    Runs,
}

/// A session from the daemon's saved list.
#[derive(Debug)]
pub struct SavedSession {
    /// Which session, on which machine.
    pub id: SessionKey,
    /// Its workspace.
    pub cwd: PathBuf,
    /// Its title, once the agent names it.
    pub title: Option<Arc<str>>,
    /// Last activity in Unix seconds; 0 when unknown.
    pub updated: i64,
    /// How the user marked it, as its daemon keeps it.
    pub mark: Option<SessionMark>,
    /// Where the user put it among the pinned ones, as its daemon keeps it.
    pub place: Option<RowPlace>,
    /// Index into the app's workspaces.
    pub workspace: usize,
    /// Its added directories' indices into the workspaces.
    pub added: Vec<usize>,
    /// The session that started it, as the daemon's list says.
    pub parent: Option<SessionKey>,
    /// The session of another machine that started it, as the daemon's
    /// list says; `parent` is then `None`.
    pub parent_address: Option<SessionAddress>,
    /// The linked machine that started it for an outside agent there, as
    /// the daemon's list says; `parent` and `parent_address` are then
    /// `None`.
    pub started_by: Option<MachineStarter>,
    /// By the agent the daemon's list says it runs as; a plain session's
    /// when it doesn't say.
    pub kind: Kind,
    /// What runs its turns, as the daemon's list says; `None` when it
    /// doesn't.
    pub runtime: Option<Runtime>,
    /// The agent it runs as, by id, as the daemon's list says.
    pub agent: Option<String>,
}

/// What an open session knows that the saved list may not have yet.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveSession {
    /// Which session, on which machine.
    pub id: SessionKey,
    /// Its workspace.
    pub cwd: PathBuf,
    /// What the session's own header shows: the agent's title, or until it
    /// sends one, the first prompt.
    pub title: Option<Arc<str>>,
    /// What the header shows before either: [`NEW_SESSION`] or
    /// [`UNTITLED`]. The row shows the same.
    pub placeholder: &'static str,
    /// What it is doing, as its view says.
    pub activity: Activity,
    /// Whether it is a bot's that writes its person a reply.
    pub typing: bool,
    /// By the agent it runs as, which a new lead knows before the saved
    /// list has it; `None` until the view hears it, which leaves the
    /// saved list's word.
    pub kind: Option<Kind>,
    /// The directories its tools reach besides its workspace, as the
    /// session last said, which name a lead's projects before the saved
    /// list has them; `None` until the session says, as while it attaches,
    /// which leaves the saved list's word.
    pub added_dirs: Option<Vec<PathBuf>>,
    /// What runs its turns; `None` until the view hears it, which leaves
    /// the saved list's word.
    pub runtime: Option<Runtime>,
}

/// A session with work under way in the daemon, whichever client started
/// it. It gives a session that isn't open here its activity, and lists one
/// the saved list doesn't have.
#[derive(Clone, Debug)]
pub struct JobSession {
    /// Which session, on which machine.
    pub id: SessionKey,
    /// Its workspace.
    pub cwd: PathBuf,
    /// Its title, once the agent names it.
    pub title: Option<Arc<str>>,
    /// What its work is doing, as the daemon says.
    pub activity: JobActivity,
    /// How long its turn has run, when the daemon says.
    pub turn_elapsed: Option<Duration>,
    /// When its turn began to wait for the person, in Unix seconds on its
    /// daemon's clock ([`crate::Job::waits_since`]).
    pub waits_since: Option<i64>,
    /// Index into the app's workspaces.
    pub workspace: usize,
    /// The session that started it, as the daemon's jobs say.
    pub parent: Option<SessionKey>,
    /// The session of another machine that started it, as the daemon's
    /// jobs say; `parent` is then `None`.
    pub parent_address: Option<SessionAddress>,
    /// The linked machine that started it for an outside agent there, as
    /// the daemon's jobs say; `parent` and `parent_address` are then `None`.
    pub started_by: Option<MachineStarter>,
    /// Its kind, as its job says ([`crate::Job::kind`]).
    pub kind: Option<Kind>,
    /// What runs its turns, from a daemon that says (rho 3.10).
    pub runtime: Option<Runtime>,
    /// When its state last changed, in Unix seconds, which dates a row the
    /// saved list lacks.
    pub updated: i64,
    /// Its open requests that wait on the person, oldest first.
    pub asks: Vec<InputRequest>,
}

/// How far ahead of its turn a wait's age may read: the job list's dates
/// are whole seconds, and the clocks of two machines rarely agree better.
const CLOCK_SLACK: Duration = Duration::from_secs(60);

impl JobSession {
    /// How long its turn has waited for the person at `now_unix`. `None`
    /// where the daemon doesn't date it, and where its clock and this one
    /// disagree so much that the age can't be: a wait that begins later, or
    /// outlasts its turn.
    fn waited(&self, now_unix: i64) -> Option<Duration> {
        let waited = Duration::from_secs(u64::try_from(now_unix - self.waits_since?).ok()?);
        self.turn_elapsed
            .is_none_or(|turn| waited <= turn + CLOCK_SLACK)
            .then_some(waited)
    }
}

/// A new session's draft the user left with a message in its composer,
/// listed above every session until it is sent or discarded.
#[derive(Clone, Debug, PartialEq)]
pub struct DraftRow {
    /// The app's own ID for the draft, such as its view's, opaque here.
    pub id: u64,
    /// `draft-<id>`, made once: the row's element ID.
    pub element_id: Arc<str>,
    /// A session's draft, or a lead's, which is named by the projects it
    /// picked.
    pub kind: Kind,
    /// The directory its session opens in, on its machine.
    pub cwd: Place,
    /// The first line of its message; `None` while it has none, such as a
    /// message of attachments alone.
    pub title: Option<Arc<str>>,
    /// Index into the app's workspaces; `None` for a draft in
    /// no project until its session opens in its root.
    pub workspace: Option<usize>,
    /// The projects a lead's draft picked, by index into the workspaces.
    pub added: Vec<usize>,
    /// The runtime it picked other than rho's own; `None` for rho's.
    pub runtime: Option<Runtime>,
}

impl DraftRow {
    /// The row of draft `id`, the app's own ID for it.
    pub fn new(
        id: u64,
        kind: Kind,
        cwd: Place,
        title: Option<Arc<str>>,
        workspace: Option<usize>,
        added: Vec<usize>,
        runtime: Option<Runtime>,
    ) -> Self {
        Self {
            id,
            element_id: format!("draft-{id}").into(),
            kind,
            cwd,
            title,
            workspace,
            added,
            runtime,
        }
    }

    /// Its title: the first line of its message, else [`NEW_SESSION`] or
    /// [`NEW_LEAD`].
    pub fn title(&self) -> Arc<str> {
        self.title.clone().unwrap_or_else(|| {
            match self.kind {
                Kind::Session => NEW_SESSION,
                Kind::Lead => NEW_LEAD,
            }
            .into()
        })
    }
}

/// A [`JobSession`] as last listed, with the moment its activity began.
#[derive(Debug)]
struct JobClock {
    activity: Activity,
    waits_since: Option<i64>,
    parent: Option<SessionKey>,
    parent_address: Option<SessionAddress>,
    started_by: Option<MachineStarter>,
    runtime: Option<Runtime>,
    title: Option<Arc<str>>,
    kind: Option<Kind>,
    asks: Vec<InputRequest>,
}

/// Where a session put off says that it needs the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PutOff {
    /// The session whose row says so: its own, or for a subagent or a side
    /// chat, which have none, the one at the top of those it opened under.
    pub row: SessionKey,
    /// The title of the child to open, if not the row itself.
    pub child: Option<String>,
}

impl JobClock {
    fn of(job: &JobSession, activity: Activity) -> Self {
        Self {
            activity,
            waits_since: job.waits_since,
            parent: job.parent.clone(),
            parent_address: job.parent_address.clone(),
            started_by: job.started_by.clone(),
            runtime: job.runtime,
            title: job.title.clone(),
            kind: job.kind,
            asks: job.asks.clone(),
        }
    }

    /// Whether a turn of the session runs, waits or is in line, so rho has
    /// it open. Background work may be another session's that it started.
    fn is_under_way(&self) -> bool {
        matches!(
            self.activity,
            Activity::Working(_) | Activity::Waiting(_) | Activity::Asking | Activity::Queued(_)
        )
    }
}

/// The title of a saved session the agent hasn't named.
pub const UNTITLED: &str = "Untitled";
/// The title of a session the agent hasn't saved or named yet.
pub const NEW_SESSION: &str = "New session";
/// The title of a lead's draft before its message has a line.
pub const NEW_LEAD: &str = "New lead";

/// One listed session.
#[derive(Debug)]
pub struct Row {
    /// Which session, on which machine.
    pub id: SessionKey,
    /// `session-<machine>-<id>`, made once: the row's element ID.
    pub element_id: Arc<str>,
    /// The open session's title, else the one the agent lists.
    pub title: Option<Arc<str>>,
    /// Shown while `title` is `None`.
    placeholder: &'static str,
    /// Its workspace.
    pub cwd: PathBuf,
    /// Index into the app's workspaces.
    pub workspace: usize,
    /// Its added directories' indices into the workspaces: as its open
    /// view last said, else as the daemon's list did. None for a session
    /// known only from the daemon's jobs, which don't say.
    pub added: Vec<usize>,
    /// Last activity in Unix seconds; `None` when unknown, as for a bot
    /// nobody has talked to.
    pub updated: Option<i64>,
    /// What it is doing.
    pub activity: Activity,
    /// How the user marked it: as its daemon listed or last said, or as
    /// the user just did, until the daemon answers.
    pub mark: Option<SessionMark>,
    /// Where the user put it among the pinned rows, by the same word as
    /// `mark`; none while they never moved it.
    pub place: Option<RowPlace>,
    /// The shelf it is on, as of the last rebuild.
    pub shelf: Shelf,
    /// The daemon lists it as saved. Unsaved rows are sessions made in this run,
    /// and sessions the daemon runs, or just ran a turn of, that its list
    /// doesn't have.
    pub saved: bool,
    /// Its place among the pinned rows, if it is one: they come first among
    /// the active leads, and among the other active sessions, the latest
    /// place on top. As of the last rebuild.
    pub pinned: Option<RowPlace>,
    /// What its last turn's end leaves to say once no work runs, as its
    /// daemon says. As of the last rebuild.
    pub ended: Ended,
    /// Its last turn, or the one under way, as its daemon says. As of the
    /// last rebuild.
    pub last_turn: LastTurn,
    /// Its agent watches a pull request, which the row says instead of its
    /// age while no work runs, and instead of Done, unless a person waits on
    /// the turn that ended. An active row's only: nothing
    /// keeps what a shelved session watches current. As of the last
    /// rebuild.
    pub watching: bool,
    /// The session that started it and what it is to it, as the daemon's
    /// list or jobs say; the list may not hold that session.
    pub parent: Option<Parent>,
    /// Its place in its starter's family as of the last rebuild.
    pub family: Family,
    /// Under a starter, the shelf it would be on by itself when that is
    /// Settled or Snoozed and not where its family is at rest, as rho
    /// settles a session once its last linked pull request merges: a move
    /// of the family leaves its mark alone, and on the active shelf it is
    /// [away](Row::away). As of the last rebuild.
    apart: Option<Shelf>,
    /// A lead, as its open view, its job or the saved list says. A job
    /// names only a started session's agent; one none of them says is
    /// taken for a plain session until one does.
    pub kind: Kind,
    /// It answers in a Discord channel as the machine's bot. As of the last
    /// rebuild.
    pub in_channel: bool,
    /// The face of the machine's bot, on the row of its private chat, which
    /// heads the list. As of the last rebuild.
    pub bot: Option<BotFace>,
    /// Custom drawing of this private chat’s bot, when one is saved.
    pub bot_look: Option<crate::BotLook>,
    /// The private chat’s owner on a multi-bot machine.
    pub bot_id: Option<BotId>,
    source: Source,
    /// What runs its turns, as its open view, the saved list or its job
    /// says; `None` when none does.
    pub runtime: Option<Runtime>,
    /// Its open requests that wait on the person, oldest first, as its job
    /// says.
    pub asks: Vec<InputRequest>,
    /// The session of another machine that started it, as its own
    /// machine's daemon says, which [`Self::parent`] names on the machine
    /// rho-ui knows that daemon as.
    parent_address: Option<SessionAddress>,
    /// What the starting machine's daemon says of it, for a session another
    /// machine's started. As of the last rebuild.
    pub heard: Option<Heard>,
    /// The linked machine that started it for an outside agent there, with
    /// no session of its own, as its own machine's daemon says: it has no
    /// [`Self::parent`] then, unless rho-ui reaches that machine too, whose
    /// daemon lists it under its holder ([`Self::holder`]). Read through
    /// [`SessionList::origin`].
    started_by: Option<MachineStarter>,
    /// Set on the row of an outside agent of a machine's, such as an MCP
    /// client, that started sessions on linked machines: the name of the
    /// MCP server token it called with. Such a row is no session: [`SessionList::rows`] and
    /// [`SessionList::row`] pass it by, and nothing of it reaches a daemon.
    holder: Option<Arc<str>>,
}

/// What a row was made of.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    /// What a list, a job or a view told of its session.
    Session,
    /// What its machine says of the bot whose session it is, as nothing else
    /// tells of that ([`bot`]): made anew by each rebuild.
    Bot(BotSeat),
}

/// What the end of a row's last turn leaves to say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ended {
    /// Nothing: a person saw it, or the daemon doesn't list it yet.
    #[default]
    Nothing,
    /// It ended since a person last saw the session
    /// ([`crate::SessionSeen::ended_unseen`]).
    Done,
    /// It failed. A main session's clears as Done does, once a person sees
    /// it. One another session started keeps it until its next turn or
    /// until it is marked Done, as its starter's list needs it whoever
    /// looked.
    Failed {
        /// Whether a person has yet to see it.
        unseen: bool,
    },
}

/// Who started a row's session, and what it is to that starter:
/// as its job says, else a session that one started, as the saved list,
/// which lists no subagent, names its parent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parent {
    /// The starter's session key, or a holder's group key.
    pub id: SessionKey,
    /// What it is to that session.
    pub child: Child,
}

/// When a daemon says something last changed, in Unix seconds: it says 0
/// when it doesn't know.
fn known(updated: i64) -> Option<i64> {
    (updated != 0).then_some(updated)
}

impl Row {
    /// The row of a session only its `job` lists, under `parent`: idle
    /// until [`SessionList::set_jobs`] reads its activity.
    fn of_job(job: JobSession, parent: Option<Parent>) -> Self {
        Self {
            parent_address: job.parent_address,
            started_by: job.started_by,
            asks: job.asks,
            title: job.title,
            cwd: job.cwd,
            workspace: job.workspace,
            updated: known(job.updated),
            parent,
            kind: job.kind.unwrap_or(Kind::Session),
            runtime: job.runtime,
            ..Self::bare(job.id.clone(), format!("session-{}", job.id).into())
        }
    }

    /// Row `id`, `element_id`, of which nothing is known: idle, unsaved,
    /// untitled and under none.
    fn bare(id: SessionKey, element_id: Arc<str>) -> Self {
        Self {
            element_id,
            parent_address: None,
            started_by: None,
            holder: None,
            heard: None,
            asks: Vec::new(),
            id,
            title: None,
            placeholder: UNTITLED,
            cwd: PathBuf::new(),
            workspace: 0,
            added: Vec::new(),
            updated: None,
            activity: Activity::Idle,
            mark: None,
            place: None,
            shelf: Shelf::Active,
            saved: false,
            pinned: None,
            ended: Ended::Nothing,
            last_turn: LastTurn::default(),
            watching: false,
            parent: None,
            family: Family::Top(FamilyMarks::default()),
            apart: None,
            kind: Kind::Session,
            in_channel: false,
            bot: None,
            bot_look: None,
            bot_id: None,
            source: Source::Session,
            runtime: None,
        }
    }

    /// Dates it by its turn that just ended, at `now` on this machine's
    /// clock, before the daemon's list does: new activity, so a settled
    /// session stays settled only if nothing happened since. The list may
    /// have dated that end already, by a clock ahead of this one: the later
    /// date stands, or the row would drop until the next list.
    fn turn_ended(&mut self, now: i64) {
        self.updated = self.updated.max(Some(now));
    }

    /// Whether a saved list may have it: never a subagent's, nor a bot's in
    /// a channel, nor one whose own machine isn't connected.
    fn is_listable(&self, children: &HashMap<SessionKey, Child>) -> bool {
        let delegated = children.get(&self.id).is_some_and(Child::is_delegated);
        !delegated && !self.in_channel && self.bot.is_none() && !self.only_heard()
    }

    /// The name of the outside agent's MCP server token, for the row of a
    /// holder ([`Self::holder`]); `None` for a session's row.
    pub fn holder(&self) -> Option<&str> {
        self.holder.as_deref()
    }

    /// Whether only the daemon of the machine that started it lists it
    /// ([`Heard::only`]).
    pub fn only_heard(&self) -> bool {
        self.heard.as_ref().is_some_and(|heard| heard.only)
    }

    /// The session that started it, whose family it may not be in: see
    /// [`Self::folds_under`].
    pub fn parent_id(&self) -> Option<&SessionKey> {
        self.parent.as_ref().map(|parent| &parent.id)
    }

    /// The session it folds under, in that one's family: the one that
    /// started it. None for a lead another session started, which heads a
    /// family of its own.
    pub fn folds_under(&self) -> Option<&SessionKey> {
        let parent = self.parent.as_ref()?;
        parent.child.folds(self.kind).then_some(&parent.id)
    }

    /// Whether it is under another session and does nothing now, so its
    /// pull requests change only from elsewhere.
    pub fn is_idle_child(&self) -> bool {
        self.folds_under().is_some() && self.activity.is_idle()
    }

    /// The session it runs a subagent for, under which it opens: none for
    /// one that stands by itself ([`Self::lists_by_itself`]).
    pub fn subagent_of(&self) -> Option<&SessionKey> {
        let alone = self.lists_by_itself() && matches!(self.family, Family::Top(_));
        let parent = self.parent.as_ref().filter(|_| !alone)?;
        parent.child.is_delegated().then_some(&parent.id)
    }

    /// Whether it is a subagent.
    pub fn is_delegated(&self) -> bool {
        let parent = self.parent.as_ref();
        parent.is_some_and(|parent| parent.child.is_delegated())
    }

    /// Whether the list may give it a row of its own: anything but a
    /// subagent, and a subagent while a turn of its own runs
    /// ([`Child::runs_own_turn`]), so that what it asks stays in reach
    /// without its parent.
    fn lists_by_itself(&self) -> bool {
        let own_turn = |parent: &Parent| parent.child.runs_own_turn();
        !self.is_delegated() || self.parent.as_ref().is_some_and(own_turn)
    }

    /// Its title, else what shows until it has one.
    pub fn title(&self) -> Arc<str> {
        self.title
            .clone()
            .unwrap_or_else(|| self.placeholder.into())
    }

    /// Its title as an agent's row shows it: [`plain_title`].
    pub fn display_title(&self) -> Arc<str> {
        plain_title(self.title())
    }

    /// What the row says of its session at its right; `None` when it says
    /// only its age.
    pub fn status(&self) -> Option<Status> {
        match self.activity {
            Activity::Lost => Some(Status::CantRestore),
            Activity::Working(since) => Some(Status::Working(since)),
            Activity::Waiting(since) => Some(Status::NeedsYou(since)),
            Activity::Asking => Some(Status::Asking),
            Activity::Background => Some(Status::Background),
            Activity::Queued(place) => Some(Status::Queued(place)),
            Activity::Ended(end) => Some(Status::Ended(end)),
            Activity::Idle => match self.ended {
                Ended::Failed { .. } => Some(Status::Failed),
                Ended::Done if self.last_turn.is_persons() => Some(Status::Done),
                _ if self.watching => Some(Status::Watching),
                Ended::Done => Some(Status::Done),
                Ended::Nothing => None,
            },
        }
    }

    /// Its own workspace's index, for its projects: none for a bot's
    /// session, as its folder is no project.
    pub fn own_project(&self) -> Option<usize> {
        (!self.in_channel && self.bot.is_none()).then_some(self.workspace)
    }

    /// Whether it answered in a channel that another session answers in
    /// now, or none does: Rho lists the one a channel has only while pinned.
    /// It stays settled for good.
    pub fn left_channel(&self) -> bool {
        self.in_channel && self.saved && self.pinned.is_none()
    }

    fn attention(&self) -> Attention {
        match self.status() {
            Some(Status::NeedsYou(_) | Status::CantRestore) => Attention::Asks,
            Some(Status::Done) => Attention::Done,
            // Its starter's list goes on saying Failed once it is seen, but
            // it wants no more of the user.
            Some(Status::Failed) if self.ended == (Ended::Failed { unseen: true }) => {
                Attention::Failed
            }
            Some(
                Status::Working(_)
                | Status::Asking
                | Status::Background
                | Status::Watching
                | Status::Queued(_),
            ) => Attention::Runs,
            // A subagent's result went to its parent's turn, not the user.
            Some(Status::Failed | Status::Ended(_)) | None => Attention::Rests,
        }
    }
}

/// What a row says of its session, short of its age: its [`Activity`], and at
/// rest, whether its turn failed, its agent watches a PR or its turn is Done;
/// or that its runtime lost the conversation, whatever it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// A turn runs; it started at this moment, if known.
    Working(Option<TurnInstant>),
    /// It waits for the user; the first request arrived at this moment, if
    /// known.
    NeedsYou(Option<TurnInstant>),
    /// It asks the session that started it, which answers or asks the
    /// user itself.
    Asking,
    /// No turn runs, but background work a turn started does.
    Background,
    /// Its agent watches a pull request, which wakes it, and no person
    /// waits on the turn that ended.
    Watching,
    /// Its turn ended since a person last saw it.
    Done,
    /// Its last turn failed ([`Ended::Failed`]).
    Failed,
    /// Its runtime couldn't restore the conversation: it takes no more
    /// turns, and needs the user.
    CantRestore,
    /// It waits for a slot: where, once the daemon places it.
    Queued(Option<QueuePlace>),
    /// A subagent's run is over.
    Ended(RunEnd),
}

/// `title` as a child's row and card show it: without the Markdown
/// heading markers that open it, or the `**` of bold, unless that leaves
/// nothing. rho titles a session it hasn't named with its first prompt,
/// flattened and cut to 80 characters (`first_user_message`), which can
/// start "# " and end mid-bold, as "zoomed in **The use…". A `**` inside
/// a word, as in "2**10", isn't bold, and stays.
pub fn plain_title<S: AsRef<str> + From<String>>(title: S) -> S {
    let text = title.as_ref();
    let rest = text.trim_start_matches('#');
    let headed = rest.len() < text.len() && rest.starts_with(char::is_whitespace);
    let unheaded = if headed { rest.trim_start() } else { text };
    let mut pieces = unheaded.split("**");
    let mut plain = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        let solid = |c: Option<char>| c.is_some_and(|c| !c.is_whitespace());
        if solid(plain.chars().last()) && solid(piece.chars().next()) {
            plain.push_str("**");
        }
        plain.push_str(piece);
    }
    if plain == text || plain.trim().is_empty() {
        title
    } else {
        plain.into()
    }
}

/// A queued job's place in line, in words: "Queued · next up", "Queued ·
/// 2 ahead", or "Queued" before the daemon places it.
pub fn queued(place: Option<QueuePlace>) -> String {
    match place.map(|place| place.position) {
        Some(1) => "Queued · next up".to_owned(),
        Some(position) => format!("Queued · {} ahead", position.saturating_sub(1)),
        None => "Queued".to_owned(),
    }
}

impl Status {
    /// The word the sidebar's row says it with, and the Agents surface's.
    pub fn word(self) -> Arc<str> {
        match self {
            Status::Working(_) => "Working".into(),
            Status::NeedsYou(_) => "Needs you".into(),
            Status::Asking => "Asking".into(),
            Status::Background => "Waiting".into(),
            Status::Watching => "Watching".into(),
            Status::Done | Status::Ended(RunEnd::Done) => "Done".into(),
            Status::CantRestore => "Can't restore".into(),
            Status::Queued(place) => queued(place).into(),
            Status::Failed | Status::Ended(RunEnd::Failed) => "Failed".into(),
            Status::Ended(RunEnd::Stopped) => "Stopped".into(),
        }
    }
}

/// One entry in the sidebar's list. Each kind has its own height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    /// A draft, drawn as an active session is. An index into the drafts.
    Draft(usize),
    /// An active session, drawn in full. An index into the rows.
    Session(usize),
    /// A working, snoozed or settled session, drawn as one line.
    Shelved(usize),
    /// A part's header, with its count; it opens and folds the part.
    Header(Part),
    /// The header over a section of the active shelf; it folds and opens
    /// the section.
    Section(SectionLine),
    /// Under an open part that holds back sessions: shows
    /// [`SHELF_PAGE`] more.
    More(Part),
    /// The gap above the shelves. The sidebar stretches it to fill the
    /// space the list leaves, so folded shelves sit at the bottom and
    /// only rise as opened shelves fill it. Search results have none: they
    /// read from the top.
    Gap,
    /// An active lead representing its tree. An index into the rows.
    Lead(usize),
}

/// Where a session's row is drawn: its shelf, which says what rho and the
/// user made of the session, but for an active one that works and needs
/// nothing of the user, which has a part of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The active list, which shows each session in full.
    Active,
    /// At work without the user, or so when its machine's daemon went away.
    Working,
    /// Snoozed until a time.
    Snoozed,
    /// Settled.
    Settled,
}

impl Part {
    /// All of them, in the list's order.
    const ALL: [Self; 4] = [Self::Active, Self::Working, Self::Snoozed, Self::Settled];

    /// Its place in [`Self::ALL`], and in what the list keeps of each.
    fn slot(self) -> usize {
        match self {
            Part::Active => 0,
            Part::Working => 1,
            Part::Snoozed => 2,
            Part::Settled => 3,
        }
    }

    /// Its name, as its header says it.
    pub fn label(self) -> &'static str {
        match self {
            Part::Active => "Active",
            Part::Working => "Working",
            Part::Snoozed => "Snoozed",
            Part::Settled => "Settled",
        }
    }
}

impl From<Shelf> for Part {
    fn from(shelf: Shelf) -> Self {
        match shelf {
            Shelf::Active => Part::Active,
            Shelf::Snoozed => Part::Snoozed,
            Shelf::Settled => Part::Settled,
        }
    }
}

/// A part of the active shelf with a header of its own while there are
/// active leads. Without any, the sessions have no header, and always show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    /// The active leads, which come first.
    Leads,
    /// The other active sessions.
    Sessions,
}

impl Section {
    /// Both, in the list's order.
    pub const ALL: [Self; 2] = [Self::Leads, Self::Sessions];

    /// What its header calls it.
    pub fn label(self) -> &'static str {
        match self {
            Section::Leads => "Leads",
            Section::Sessions => "Sessions",
        }
    }
}

/// The header over a [`Section`]: how many rows it has, how many of those
/// want the user, and whether they show under it. The user's fold lasts
/// across runs; rho-ui keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SectionLine {
    /// Which section it heads.
    pub section: Section,
    /// The rows the search and the filter show, folded or not.
    pub count: usize,
    /// Those whose family waits for the user.
    pub waiting: usize,
    /// The others that failed since a person last saw them: a lead by its
    /// own turn, a session by its family's.
    pub failed: usize,
    /// The others that ended since a person last saw them, as `failed`
    /// counts them.
    pub done: usize,
    /// Whether its rows show: as the user left it, or held open
    /// ([`Fold::Showing`]) while a search runs, when a click can't close
    /// it.
    pub fold: Fold,
}

/// The sidebar's model: every listed session and the items it shows; see
/// the module's docs.
#[derive(Debug, Default)]
pub struct SessionList {
    /// Unsaved sessions first, then saved ones of every machine, newest
    /// first.
    rows: Vec<Row>,
    /// Listed above the rows, in this order.
    drafts: Vec<DraftRow>,
    /// Open sessions' live state, laid over the saved list.
    live: Vec<Open>,
    /// Sessions with work under way in the daemon. An open session's own
    /// view knows better, so `live` wins over these.
    jobs: HashMap<SessionKey, JobClock>,
    /// Sessions rho didn't open again off screen, until the person opens
    /// them: see [`Self::set_put_off`].
    put_off: HashMap<SessionKey, PutOff>,
    /// The machines whose jobs it heard since they connected: work new in
    /// their next listing began since the last one.
    heard: HashSet<MachineId>,
    /// The machines whose daemon went away and hasn't listed its jobs since:
    /// see [`Self::jobs_lost`].
    lost: HashSet<MachineId>,
    /// What each child session is to the session that started it, as the
    /// daemon's jobs say, at work or at rest.
    children: HashMap<SessionKey, Child>,
    /// The Discord channel each session of a machine's bot answers in, by
    /// id. It never changes, so what one listing said holds.
    bot_channels: HashMap<SessionKey, String>,
    /// Which sessions are Done, and which failed.
    seen: Seen,
    /// The sessions no list had as their turns ended: the next may have been
    /// asked for before they were saved.
    just_ended: HashSet<SessionKey>,
    /// What the list shows, filtered by the search.
    items: Vec<Item>,
    /// Matching session rows in each [`Part`].
    counts: [usize; 4],
    /// Which parts show their sessions under their header; all start folded.
    open: [bool; 4],
    /// The sections the user folded under their headers.
    folded: HashSet<Section>,
    /// The active leads under their header, by row, drawn or folded, as of
    /// the last rebuild.
    leads: Vec<usize>,
    /// See [`Self::lead_left_out`]; the lead by row.
    left_out: HashMap<SessionKey, usize>,
    /// How many times each part's Show more was pressed since it opened.
    more: [usize; 4],
    spots: working::Spots,
    /// The rows the user acts on: see [`Self::set_in_use`].
    in_use: HashSet<SessionKey>,
    query: String,
    filter: Filter,
    /// The actual open session and, when hidden, its visible starter.
    on_screen: Option<SessionKey>,
    representative: Option<SessionKey>,
    /// The same sessions as the Agents tab, as of the last rebuild.
    agents: HashMap<SessionKey, Agents>,
    /// What all the sessions under each do, however deep, as of the last
    /// rebuild.
    under: HashMap<SessionKey, Counts>,
    /// The whole tree behind each visible [`Item::Lead`], by row index.
    lead_trees: HashMap<usize, LeadTree>,
    /// The row the user moves, if one.
    lift: Option<order::Lift>,
    /// Started jobs missing from the session catalog, by their starter.
    unlisted_workers: HashMap<SessionKey, Vec<SessionKey>>,
    /// The daemon each machine rho-ui reaches is, by the id its hello named
    /// ([`Self::set_daemon`]), the latest named last: two may be one daemon.
    daemons: Vec<(MachineId, DaemonId)>,
    /// The sessions each machine's sessions started on other machines, as
    /// its daemon last listed them ([`Self::set_remote`]).
    remote: HashMap<MachineId, Vec<RemoteSession>>,
    /// The name each daemon rho-ui reaches gave itself
    /// ([`Self::name_daemon`]).
    names: HashMap<DaemonId, Arc<str>>,
    /// Logical groups for moves, never part of the session rows.
    holders: HashMap<SessionKey, Row>,
    /// Each machine's live bots ([`Self::set_bots`]).
    bots: BTreeMap<MachineId, BTreeMap<Option<BotId>, Bot>>,
    /// The machines that haven't said yet what bot they have
    /// ([`Self::await_bots`]).
    bots_awaited: HashSet<MachineId>,
    /// What each machine's daemon answered, asked for its saved sessions:
    /// until it did, a session only its job names may wait for its starter
    /// ([`Self::waiting_for_starters`]).
    listed: HashMap<MachineId, Listed>,
}

/// See [`SessionList::listed`]. A machine keeps its answer while its
/// connection is gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Listed {
    /// It listed them all ([`SessionList::set_saved`]), at least once: one
    /// that only its starter's daemon names is gone.
    Whole,
    /// It only ever refused to ([`SessionList::list_refused`]).
    Refused,
}

/// What an open session's view last said of it, and its added directories'
/// indices into the app's workspaces once it says them.
#[derive(Clone, Debug)]
struct Open {
    live: LiveSession,
    added: Option<Vec<usize>>,
}

/// The names and project folders of the workspaces a session of a kind
/// works in, given its own workspace and its added directories by index;
/// see rho-ui's `project_stack::session_workspaces`.
pub type Named<'a> = Vec<(&'a str, &'a Path)>;

/// See [`SessionList::family_counts`].
#[derive(Debug, Default)]
pub struct FamilyCounts {
    /// Matching rows by each project they work in.
    pub projects: HashMap<Place, usize>,
    /// Matching rows by the machine they run on.
    pub machines: HashMap<MachineId, usize>,
}

/// What the filter and the search read of a row or a draft.
struct Sifted<'r> {
    machine: &'r MachineId,
    kind: Kind,
    title: Option<&'r str>,
    client: Option<&'r str>,
    /// Its workspace's index; `None` for a draft in no project before it
    /// has one.
    own: Option<usize>,
    /// Its added directories' indices.
    added: &'r [usize],
}

/// How many rows an opened shelf shows, and how many each Show more adds,
pub const SHELF_PAGE: usize = 25;

/// Which of `rows`, one session's on each machine that lists it, a message on
/// `machine` means: see [`SessionList::mentioned`].
fn meant<'a>(machine: &MachineId, rows: impl Iterator<Item = &'a Row> + Clone) -> Option<&'a Row> {
    only(rows.clone(), |on| on == machine).or_else(|| only(rows, |on| on != machine))
}

/// The one of `rows` on the machines `on` takes, if there is just one.
fn only<'a>(
    rows: impl Iterator<Item = &'a Row>,
    on: impl Fn(&MachineId) -> bool,
) -> Option<&'a Row> {
    let mut found = rows.filter(|row| on(&row.id.machine));
    found.next().filter(|_| found.next().is_none())
}

impl SessionList {
    /// Replaces the saved sessions of `machine`, whose daemon listed
    /// `saved`. Unsaved sessions the daemon now lists become saved rows;
    /// live titles and activity carry over. One it doesn't list that is
    /// neither open nor running goes, Done or not, as one the daemon never
    /// lists, such as a fork. Not at the first list after its turn ended,
    /// which may have been asked for before.
    pub fn set_saved(&mut self, machine: &MachineId, saved: Vec<SavedSession>) {
        let is_open = |id: &SessionKey| self.live.iter().any(|open| open.live.id == *id);
        let has_job = |id: &SessionKey| self.jobs.contains_key(id);
        let just_ended = &mut self.just_ended;
        self.rows.retain(|row| {
            row.id.machine != *machine
                || !row.saved
                    && (just_ended.remove(&row.id) || is_open(&row.id) || has_job(&row.id))
        });
        self.add_saved(saved);
        self.listed.insert(machine.clone(), Listed::Whole);
    }

    /// Adds `saved`, part of the list a daemon is still answering, or puts
    /// them in place of their own rows. It says nothing of the sessions it
    /// lacks, so it drops none, and those waiting for their starters
    /// ([`Self::waiting_for_starters`]) go on waiting.
    pub fn add_saved(&mut self, saved: Vec<SavedSession>) {
        let listed: HashSet<_> = saved.iter().map(|session| &session.id).collect();
        self.rows.retain(|row| !listed.contains(&row.id));
        // Keep the unsaved rows on top.
        self.rows.sort_by_key(|row| row.saved);
        let unsaved = self.rows.iter().take_while(|row| !row.saved).count();
        for session in saved {
            let open = self.live.iter().find(|open| open.live.id == session.id);
            let live = open.map(|open| &open.live);
            let parent = self.parent(
                &session.id,
                session.parent,
                session.parent_address.as_ref(),
                session.agent.as_deref(),
            );
            let asks = self.job_asks(&session.id);
            let kind = self.kind(&session.id, session.kind);
            let element_id = format!("session-{}", session.id).into();
            self.rows.push(Row {
                asks,
                parent_address: session.parent_address,
                started_by: session.started_by,
                kind,
                runtime: live.and_then(|live| live.runtime).or(session.runtime),
                title: live.and_then(|live| live.title.clone()).or(session.title),
                placeholder: live.map_or(UNTITLED, |live| live.placeholder),
                activity: self.activity(&session.id),
                parent,
                cwd: session.cwd,
                workspace: session.workspace,
                // An open session's own word is the newer.
                added: open
                    .and_then(|open| open.added.clone())
                    .unwrap_or(session.added),
                updated: known(session.updated),
                mark: session.mark,
                place: session.place,
                saved: true,
                ..Row::bare(session.id, element_id)
            });
        }
        // Break ties by machine, not by which daemon answered last.
        self.rows[unsaved..].sort_by(|a, b| {
            b.updated
                .cmp(&a.updated)
                .then_with(|| a.id.machine.cmp(&b.id.machine))
        });
    }

    /// Whether it has any session `machine`'s daemon listed.
    pub fn has_saved(&self, machine: &MachineId) -> bool {
        (self.rows.iter()).any(|row| row.saved && row.id.machine == *machine)
    }

    /// Whether `machine`'s daemon ever listed all its sessions.
    pub fn has_whole_list(&self, machine: &MachineId) -> bool {
        self.listed.get(machine) == Some(&Listed::Whole)
    }

    /// The sessions `machine`'s saved list lacks that are at work, or were:
    /// the next list has each, or its row goes. A fork, which no list ever
    /// has, is among them while it works or waits.
    pub fn missing(&self, machine: &MachineId) -> HashSet<SessionKey> {
        (self.rows.iter())
            .filter(|row| {
                row.id.machine == *machine
                    && !row.saved
                    && row.is_listable(&self.children)
                    && (self.jobs.contains_key(&row.id) || !self.is_live(&row.id))
            })
            .map(|row| row.id.clone())
            .collect()
    }

    /// Whether session `id` is a subagent's with a turn of its own under
    /// way ([`Child::runs_own_turn`]), whether or not its parent is known.
    pub fn runs_own_turn(&self, id: &SessionKey) -> bool {
        self.children.get(id).is_some_and(Child::runs_own_turn)
    }

    /// Has `saved`, a list its daemon may have made before the user renamed
    /// or marked the sessions in `changed` and deleted those in `deleted`,
    /// say of the first what their own rows do, and nothing of the second.
    /// The jobs name the others: a list being read as one was named lacks
    /// its name. One in `changed` may have no row of its own by now, as once its turn
    /// ended before any list had it.
    pub fn keep_changed(
        &self,
        changed: &HashSet<SessionKey>,
        deleted: &HashSet<SessionKey>,
        saved: &mut Vec<SavedSession>,
    ) {
        saved.retain(|session| !deleted.contains(&session.id));
        for session in saved {
            if !changed.contains(&session.id) {
                let job = self.jobs.get(&session.id);
                session.title = job
                    .and_then(|job| job.title.clone())
                    .or(session.title.take());
            } else if let Some(ix) = self.own_row(&session.id) {
                session.title.clone_from(&self.rows[ix].title);
                session.mark = self.rows[ix].mark;
                session.place.clone_from(&self.rows[ix].place);
            }
        }
    }

    /// `machine`'s daemon refused to list its saved sessions: the sessions
    /// only its jobs name show as they say, without waiting for their
    /// starters. Returns whether it hadn't listed them yet; the list needs
    /// a rebuild after.
    pub fn list_refused(&mut self, machine: &MachineId) -> bool {
        let unanswered = !self.listed.contains_key(machine);
        if unanswered {
            self.listed.insert(machine.clone(), Listed::Refused);
        }
        unanswered
    }

    /// Records an open session's title and activity; `workspace` is its
    /// workspace index, and `added` its added directories', once the
    /// session says them. A session the saved list doesn't have yet goes
    /// on top. Returns whether anything changed.
    pub fn set_live(
        &mut self,
        live: LiveSession,
        workspace: usize,
        added: Option<Vec<usize>>,
        now: i64,
    ) -> bool {
        self.put_off.remove(&live.id);
        let open = Open {
            live: live.clone(),
            added: added.clone(),
        };
        match self.live.iter_mut().find(|known| known.live.id == live.id) {
            Some(known) if known.live == live => return false,
            Some(known) => *known = open,
            None => self.live.push(open),
        }
        if let Some(ix) = self.own_row(&live.id) {
            let row = &mut self.rows[ix];
            if live.title.is_some() {
                row.title = live.title;
            }
            if let Some(added) = added {
                row.added = added;
            }
            row.placeholder = live.placeholder;
            row.kind = live.kind.unwrap_or(row.kind);
            row.runtime = live.runtime.or(row.runtime);
            if !row.activity.is_idle() && live.activity.is_idle() {
                row.turn_ended(now);
            }
            self.rows[ix].activity = self.activity(&live.id);
        } else {
            let activity = self.activity(&live.id);
            let kind = self.kind(&live.id, Kind::Session);
            let element_id = format!("session-{}", live.id).into();
            let row = Row {
                parent: self.parent(&live.id, None, None, None),
                asks: self.job_asks(&live.id),
                title: live.title,
                placeholder: live.placeholder,
                kind,
                runtime: live.runtime,
                cwd: live.cwd,
                workspace,
                added: added.unwrap_or_default(),
                updated: Some(now),
                activity,
                ..Row::bare(live.id, element_id)
            };
            self.rows.insert(0, row);
        }
        true
    }

    /// What session `id` is doing: as its open view says, else as the
    /// daemon's jobs do, which alone say where it waits for a slot.
    fn activity(&self, id: &SessionKey) -> Activity {
        let live = self.live.iter().find(|open| open.live.id == *id);
        let job = self.jobs.get(id).map(|job| job.activity);
        let own = match (live.map(|open| open.live.activity), job) {
            // Its view says it waits for a slot; only the jobs say where.
            (Some(Activity::Queued(None)), Some(Activity::Queued(place))) => {
                Activity::Queued(place)
            }
            // A question moves to the person once its holder's turn ends
            // without answering it. rho 3.12's stream says so
            // (`InputHolderChanged`); an earlier daemon's says it only in
            // the jobs. And of a wait its view found under way, the jobs may
            // know since when.
            (
                Some(Activity::Asking | Activity::Waiting(None)),
                Some(waiting @ Activity::Waiting(_)),
            ) => waiting,
            (Some(activity), _) => activity,
            (None, _) if self.put_off.get(id).is_some_and(|it| it.row == *id) => {
                Activity::Waiting(None)
            }
            (None, job) => job.unwrap_or_default(),
        };
        let rests = own.is_idle() || own == Activity::Background;
        if rests && self.put_off.values().any(|it| it.row == *id) {
            return Activity::Waiting(None);
        }
        own
    }

    /// The children put off whose sign session `id`'s row shows, each with
    /// its title, by title.
    pub fn children_put_off(&self, id: &SessionKey) -> Vec<(SessionId, String)> {
        let mut waiting: Vec<_> = (self.put_off.iter())
            .filter(|(_, put_off)| put_off.row == *id)
            .filter_map(|(child, put_off)| Some((child.id.clone(), put_off.child.clone()?)))
            .collect();
        waiting.sort_by(|a, b| (&a.1, a.0.as_str()).cmp(&(&b.1, b.0.as_str())));
        waiting
    }

    /// Whether session `id` is a lead: as its open view says, else as its
    /// job does, else `listed`: a list may land long after it was read.
    fn kind(&self, id: &SessionKey, listed: Kind) -> Kind {
        let live = self.live.iter().find(|open| open.live.id == *id);
        live.and_then(|open| open.live.kind)
            .or_else(|| self.jobs.get(id)?.kind)
            .or_else(|| self.children.get(id)?.kind())
            .unwrap_or(listed)
    }

    /// The requests of session `id` that wait on the person, as its job
    /// says.
    fn job_asks(&self, id: &SessionKey) -> Vec<InputRequest> {
        self.jobs.get(id).map_or_default(|job| job.asks.clone())
    }

    /// The session that started session `id`, `listed` by the saved list
    /// or else as its job says, else on another machine, as the saved list
    /// (`address`) or else its job says, and what `id` is to it: what its
    /// job says, else a session that one started, running as `agent` when
    /// the saved list says.
    fn parent(
        &self,
        id: &SessionKey,
        listed: Option<SessionKey>,
        address: Option<&SessionAddress>,
        agent: Option<&str>,
    ) -> Option<Parent> {
        let child = self
            .children
            .get(id)
            .cloned()
            .unwrap_or_else(|| Child::started(agent));
        let job = self.jobs.get(id);
        let address = address.or_else(|| job?.parent_address.as_ref());
        let id = listed
            .or_else(|| job?.parent.clone())
            .or_else(|| Some(self.key(address?)))?;
        Some(Parent { id, child })
    }

    /// Replaces what `machine`'s child sessions are to the sessions that
    /// started them, as its daemon's jobs say, at work or at rest; before
    /// [`Self::set_jobs`] with the same listing.
    pub fn set_children(&mut self, machine: &MachineId, children: HashMap<SessionKey, Child>) {
        self.children.retain(|id, _| id.machine != *machine);
        self.children.extend(children);
    }

    /// Replaces how the last turn of each of `machine`'s sessions stands, as
    /// its daemon's jobs say ([`crate::Jobs::last_turns`]); before
    /// [`Self::set_jobs`] with the same listing. A connection's end leaves
    /// them as they were. Returns whether they changed; the list needs a
    /// rebuild after one.
    pub fn set_last_turns(
        &mut self,
        machine: &MachineId,
        turns: HashMap<SessionKey, LastTurn>,
    ) -> bool {
        self.seen.set(machine, turns)
    }

    /// Adds what a list says of last turns, while its machine
    /// [`Self::is_new`]. The list needs a rebuild after it.
    pub fn add_last_turns(&mut self, turns: impl IntoIterator<Item = (SessionKey, LastTurn)>) {
        self.seen.add(turns);
    }

    /// Whether neither the jobs nor a whole list of `machine` came yet. Only
    /// then does a list say how last turns stand: the jobs say more.
    pub fn is_new(&self, machine: &MachineId) -> bool {
        !self.heard.contains(machine) && !self.has_whole_list(machine)
    }

    /// Whether `turns`, before [`Self::set_last_turns`] takes them, name a
    /// session begun on `machine` since the last ones, which no list has. It
    /// may be at rest already, so that no job at work tells of it.
    pub fn begins(&self, machine: &MachineId, turns: &HashMap<SessionKey, LastTurn>) -> bool {
        self.heard.contains(machine)
            && (turns.keys()).any(|id| !self.seen.knows(id) && self.own_row(id).is_none())
    }

    /// Notes the sessions that answer in a Discord channel as a machine's
    /// bot, each with the channel's id. The list needs a rebuild after it.
    pub fn note_bot_channels(&mut self, channels: impl IntoIterator<Item = (SessionKey, String)>) {
        self.bot_channels.extend(channels);
    }

    /// The Discord channel session `id` answers in, by id, if it is of a
    /// machine's bot.
    pub fn bot_channel(&self, id: &SessionKey) -> Option<&str> {
        self.bot_channels.get(id).map(String::as_str)
    }

    /// Replaces the jobs of `machine`'s daemon. A session that isn't open
    /// here takes its activity from them, and one the saved list doesn't
    /// have gets a row while its job lasts, and after while Done, until
    /// the daemon's next list. A job that goes on keeps the moment its
    /// activity began, so its clock doesn't jump between listings; work the
    /// first listing since the machine connected finds under way has one
    /// only if the daemon says. Returns the sessions whose turn ended that a
    /// saved list may have and none has yet.
    pub fn set_jobs(
        &mut self,
        machine: &MachineId,
        jobs: Vec<JobSession>,
        now: TurnInstant,
        now_unix: i64,
    ) -> Vec<SessionKey> {
        let mut ended = Vec::new();
        let heard = !self.heard.insert(machine.clone());
        self.lost.remove(machine);
        let (resting, jobs): (Vec<_>, Vec<_>) =
            (jobs.into_iter()).partition(|job| job.activity == JobActivity::Resting);
        let before: HashMap<_, _> = self
            .jobs
            .extract_if(|id, _| id.machine == *machine)
            .collect();
        let waits_since = |job: &JobSession, was: Option<&JobClock>| {
            let dated = || now.checked_sub(job.waited(now_unix)?);
            let Some((known, date)) = was.and_then(|was| match was.activity {
                Activity::Waiting(known) => Some((known, was.waits_since)),
                _ => None,
            }) else {
                return dated().or(heard.then_some(now));
            };
            match (date, job.waits_since) {
                // Another question than the last listing's.
                (Some(last), Some(date)) if last != date => dated().or(Some(now)),
                // Another's question went, which may have come first.
                (None, Some(_)) => known.or_else(dated),
                _ => known,
            }
        };
        let began = |job: &JobSession| {
            // What went on while nothing listened may have ended, and other
            // work begun: only a wait of the same date is the same.
            let was = before.get(&job.id).filter(|was| {
                heard || (was.waits_since.is_some() && was.waits_since == job.waits_since)
            });
            match (job.activity, was.map(|was| was.activity)) {
                (JobActivity::Working, Some(was @ Activity::Working(Some(_)))) => was,
                (JobActivity::Working, was) => {
                    let began = heard && !matches!(was, Some(Activity::Working(_)));
                    Activity::Working(
                        job.turn_elapsed
                            .and_then(|elapsed| now.checked_sub(elapsed))
                            .or(began.then_some(now)),
                    )
                }
                (JobActivity::Waiting, _) => Activity::Waiting(waits_since(job, was)),
                (JobActivity::Asking, _) => Activity::Asking,
                (JobActivity::Background, _) => Activity::Background,
                (JobActivity::Queued(place), _) => Activity::Queued(place),
                (JobActivity::Ended(end), _) => Activity::Ended(end),
                (JobActivity::Resting, _) => Activity::Idle,
            }
        };
        let clocks = (jobs.iter()).map(|job| (job.id.clone(), JobClock::of(job, began(job))));
        self.jobs.extend(clocks);
        // Someone opened it, here or elsewhere: once its turn is over, it
        // needs nobody.
        let jobs_now = &self.jobs;
        self.put_off.retain(|id, _| {
            id.machine != *machine || !jobs_now.get(id).is_some_and(JobClock::is_under_way)
        });
        self.show_jobs(jobs, &before);
        for ix in 0..self.rows.len() {
            let row = &self.rows[ix];
            let job = self.jobs.get(&row.id);
            let parent = match (&row.parent, job) {
                // The saved list of a rho from before parents, or one that
                // hasn't listed the session yet, may not say.
                (None, _) => self.parent(&row.id, None, row.parent_address.as_ref(), None),
                // Its job says more of it than the saved list does.
                (Some(parent), _) => Some(Parent {
                    id: parent.id.clone(),
                    child: self.children.get(&row.id).unwrap_or(&parent.child).clone(),
                }),
            };
            let asks = job.map_or_default(|job| job.asks.clone());
            let kind = self.kind(&row.id, row.kind);
            let row = &mut self.rows[ix];
            row.kind = kind;
            row.asks = asks;
            row.parent = parent;
            row.runtime = row.runtime.or_else(|| job?.runtime);
            row.started_by = (row.started_by.take()).or_else(|| job?.started_by.clone());
            let activity = self.activity(&self.rows[ix].id);
            if !self.rows[ix].activity.is_idle() && activity.is_idle() {
                self.rows[ix].turn_ended(now_unix);
                let row = &self.rows[ix];
                if !row.saved
                    && row.is_listable(&self.children)
                    && self.just_ended.insert(row.id.clone())
                {
                    ended.push(row.id.clone());
                }
            }
            self.rows[ix].activity = activity;
        }
        // A row whose turn just ended stays, though the daemon's list may not
        // have it yet: another is asked for while it lacks one.
        let is_open = |id: &SessionKey| self.live.iter().any(|open| open.live.id == *id);
        let has_job = |id: &SessionKey| self.jobs.contains_key(id);
        self.rows.retain(|row| {
            row.saved
                || is_open(&row.id)
                || has_job(&row.id)
                || self.seen.is_done(&row.id)
                || row.is_listable(&self.children)
        });
        // The list says whether one at rest still exists.
        if !self.has_whole_list(machine) {
            self.show_jobs(resting, &before);
        }
        ended
    }

    /// Adds a row for each of `jobs` that has none, and has the jobs say what
    /// they can of the others, given what they said `before`.
    fn show_jobs(&mut self, jobs: Vec<JobSession>, before: &HashMap<SessionKey, JobClock>) {
        for job in jobs {
            // Looked up each time: a row inserted below moves the rest.
            if let Some(ix) = self.own_row(&job.id) {
                // Only a new title: until the daemon has a rename made here,
                // each listing still says the old one.
                let was = before.get(&job.id).and_then(|was| was.title.as_ref());
                if job.title.is_some() && job.title.as_ref() != was && !self.is_live(&job.id) {
                    self.rows[ix].title = job.title;
                }
                continue;
            }
            // Its own starter, as `Self::jobs` lacks one at rest.
            let address = job.parent_address.as_ref();
            let parent = self.parent(&job.id, job.parent.clone(), address, None);
            self.rows.insert(0, Row::of_job(job, parent));
        }
    }

    /// `machine` connects anew: what the new connection's first listing
    /// finds under way may have begun while nothing listened.
    pub fn jobs_unheard(&mut self, machine: &MachineId) {
        self.heard.remove(machine);
    }

    /// `machine`'s daemon went away, and with it what says which sessions
    /// work there. Until it lists its jobs again, its rows stay where they
    /// are drawn.
    pub fn jobs_lost(&mut self, machine: &MachineId, now: TurnInstant, now_unix: i64) {
        self.put_off.retain(|id, _| id.machine != *machine);
        self.set_jobs(machine, Vec::new(), now, now_unix);
        self.lost.insert(machine.clone());
    }

    /// Replaces the listed drafts. Returns whether anything changed.
    pub fn set_drafts(&mut self, drafts: Vec<DraftRow>) -> bool {
        if self.drafts == drafts {
            return false;
        }
        self.drafts = drafts;
        true
    }

    /// Forgets what an open session's view said about it, once the app
    /// stops following the session: its row shows what the daemon's jobs
    /// say again, until the view follows it again and catches up. Returns
    /// whether its turn ended, as only the view may have seen, and a saved
    /// list may have it and none has yet, as [`Self::set_jobs`] does.
    pub fn forget_live(&mut self, id: &SessionKey) -> bool {
        self.opened_again(id);
        let settled = self
            .live
            .iter()
            .any(|open| open.live.id == *id && open.live.activity.is_idle());
        self.live.retain(|open| open.live.id != *id);
        // The view saw the session settle, perhaps after the last listing
        // of the jobs, which may still have it working: the next one says.
        let mut ended = false;
        if settled {
            self.jobs.remove(id);
            let row = self.own_row(id).map(|ix| &self.rows[ix]);
            if row.is_some_and(|row| !row.saved && row.is_listable(&self.children)) {
                ended = self.just_ended.insert(id.clone());
            }
        }
        if let Some(ix) = self.rows.iter().position(|row| row.id == *id) {
            self.rows[ix].activity = self.activity(id);
        }
        ended
    }

    /// Session `id` is put off no more, so the row that said so doesn't.
    fn opened_again(&mut self, id: &SessionKey) {
        let row = self.put_off.remove(id).map(|put_off| put_off.row);
        if let Some(ix) = row.as_ref().and_then(|row| self.own_row(row)) {
            self.rows[ix].activity = self.activity(&self.rows[ix].id);
        }
    }

    /// Session `id`, off screen and no longer followed, waits for the person
    /// to open it, as rho wouldn't without them: a hook that blocks tools
    /// may be missing. It needs them until its view says again what it does
    /// ([`Self::set_live`]), or its job says that it was opened elsewhere.
    /// The row `put_off` names says so.
    pub fn set_put_off(&mut self, id: &SessionKey, put_off: PutOff) {
        // Jobs heard before a restart don't say what it does now.
        let heard = self.heard.contains(&id.machine);
        if heard && self.jobs.get(id).is_some_and(JobClock::is_under_way) {
            return;
        }
        let row = put_off.row.clone();
        self.put_off.insert(id.clone(), put_off);
        if let Some(ix) = self.own_row(&row) {
            self.rows[ix].activity = self.activity(&row);
        }
    }

    /// Whether an open session's view, not the daemon's jobs, says what
    /// session `id` does.
    pub fn is_live(&self, id: &SessionKey) -> bool {
        self.live.iter().any(|open| open.live.id == *id)
    }

    /// Shows `title` for session `id` until the daemon's list or the open
    /// session says otherwise, as it will once it has the rename.
    pub fn rename(&mut self, id: &SessionKey, title: Arc<str>) {
        if let Some(open) = self.live.iter_mut().find(|open| open.live.id == *id) {
            open.live.title = Some(Arc::clone(&title));
        }
        if let Some(row) = self.rows.iter_mut().find(|row| row.id == *id) {
            row.title = Some(title);
        }
    }

    /// Gives session `id` `mark`, as the user just did, until the daemon's
    /// list says what it saved. A pin goes by when it was made: one on top of
    /// every other is [`Self::pin_at`] its [`Self::top_place`]. Returns
    /// whether its row changed; the list needs a rebuild after it.
    pub fn set_mark(&mut self, id: &SessionKey, mark: SessionMark) -> bool {
        match self.rows.iter_mut().find(|row| row.id == *id) {
            Some(row) if row.mark != Some(mark) => {
                row.mark = Some(mark);
                row.place = None;
                true
            }
            _ => false,
        }
    }

    /// Clears the Done of the session on screen ([`Self::set_on_screen`]),
    /// as the user sees it, and returns that session if it was Done, for
    /// the app to tell its daemon ([`crate::Daemon::see_session`]): once
    /// per turn's end, unless the daemon didn't hear
    /// ([`Self::unheard_seen`]). The list needs a rebuild after it.
    #[must_use = "the daemon keeps Done until it is told"]
    pub fn mark_on_screen_seen(&mut self) -> Option<SessionKey> {
        let id = self.on_screen.as_ref()?;
        self.seen.tell(id).then(|| id.clone())
    }

    /// Shows session `id` Done again, as its daemon still says, once
    /// telling the daemon the user saw it failed. The list needs a rebuild
    /// after it.
    pub fn unheard_seen(&mut self, id: &SessionKey) {
        self.seen.untell(id);
    }

    /// Drops a deleted session.
    pub fn remove(&mut self, id: &SessionKey) {
        self.seen.remove(id);
        self.bot_channels.remove(id);
        if self.on_screen() == Some(id) {
            self.set_on_screen(None);
        }
        self.rows.retain(|row| row.id != *id);
        self.live.retain(|open| open.live.id != *id);
        self.jobs.remove(id);
        self.put_off.remove(id);
        self.children.remove(id);
    }

    /// Forgets every open session and job of `machine`, once the
    /// connection that followed them is gone, and its session on screen.
    pub fn clear_live(&mut self, machine: &MachineId) {
        if self.on_screen().is_some_and(|id| id.machine == *machine) {
            self.set_on_screen(None);
        }
        self.live.retain(|open| open.live.id.machine != *machine);
        self.jobs.retain(|id, _| id.machine != *machine);
        self.put_off.retain(|id, _| id.machine != *machine);
        self.heard.remove(machine);
        self.children.retain(|id, _| id.machine != *machine);
        self.rows
            .retain(|row| row.saved || row.id.machine != *machine);
        for row in &mut self.rows {
            if row.id.machine == *machine {
                row.activity = Activity::Idle;
            }
        }
    }

    /// Drops every session of `machine`, gone from the settings.
    pub fn remove_machine(&mut self, machine: &MachineId) {
        self.clear_live(machine);
        self.remote.remove(machine);
        self.daemons.retain(|(known, _)| known != machine);
        self.seen.remove_machine(machine);
        self.bot_channels.retain(|id, _| id.machine != *machine);
        self.bots.remove(machine);
        self.rows.retain(|row| row.id.machine != *machine);
        self.listed.remove(machine);
    }

    /// Which machines and projects it keeps to.
    pub fn filter(&self) -> &Filter {
        &self.filter
    }

    /// Keeps to `filter` from the next rebuild.
    pub fn set_filter(&mut self, filter: Filter) {
        self.filter = filter;
    }

    /// Searches for `query` from the next rebuild; empty searches for
    /// nothing.
    pub fn set_query(&mut self, query: &str) {
        query.clone_into(&mut self.query);
    }

    /// Opens a folded shelf or folds an open one. Either way it shows its
    /// first [`SHELF_PAGE`] sessions next time.
    pub fn toggle(&mut self, which: Part) {
        self.open[which.slot()] ^= true;
        self.more[which.slot()] = 0;
    }

    /// Folds `section` under its header, or opens it.
    pub fn toggle_section(&mut self, section: Section) {
        if !self.folded.remove(&section) {
            self.folded.insert(section);
        }
    }

    /// Whether the user folded `section` under its header.
    pub fn is_folded(&self, section: Section) -> bool {
        self.folded.contains(&section)
    }

    /// The active leads under their header as of the last rebuild, folded
    /// or not.
    pub fn leads(&self) -> impl Iterator<Item = &Row> {
        self.leads.iter().map(|&ix| &self.rows[ix])
    }

    /// Shows [`SHELF_PAGE`] more of `which`'s sessions.
    pub fn show_more(&mut self, which: Part) {
        self.more[which.slot()] += 1;
    }

    /// How many session rows `which` shows at most.
    fn limit(&self, which: Part) -> usize {
        match which {
            Part::Active => usize::MAX,
            Part::Working | Part::Snoozed | Part::Settled => {
                SHELF_PAGE * (self.more[which.slot()] + 1)
            }
        }
    }

    /// How many matching rows `which` holds back.
    pub fn held_back(&self, which: Part) -> usize {
        self.count(which).saturating_sub(self.limit(which))
    }

    /// Whether `which` shows its sessions under its header. The active
    /// shelf has none, and always shows; its sections fold instead
    /// ([`SectionLine::fold`]).
    pub fn shelf_fold(&self, which: Part) -> Fold {
        match which {
            Part::Active => Fold::Showing,
            _ if self.open[which.slot()] => self.fold_from(Fold::Open),
            _ => self.fold_from(Fold::Closed),
        }
    }

    /// How a header the user left at `left` has its rows: a search holds
    /// every one open.
    fn fold_from(&self, left: Fold) -> Fold {
        if self.query.is_empty() {
            left
        } else {
            Fold::Showing
        }
    }

    /// Puts every row on its shelf and rebuilds the items and counts.
    /// `named` gives a session's workspaces' names, for the search, and
    /// project folders, for the filter: a session matches by any project
    /// it works in. `watching` holds the sessions whose agent watches a
    /// pull request. A busy session is always active.
    /// The bots come first ([`bot`]), then the active leads, then
    /// the other active sessions; in each, pinned sessions first, in the
    /// user's order ([`order`]), then the rest by `Attention`, newest first within each;
    /// a lead by its own, and by what under it wants the person ([`FamilyMarks`]). An open shelf
    /// shows its newest sessions up to its limit, then a Show more. A
    /// session stands for its family unless searching or filtering, when
    /// matching sessions appear separately. A session at work moves to its
    /// own part once its turn, by `clock`, has run a while ([`working`]).
    /// While the user moves a row, the items stay as they were
    /// ([`Self::lift`]).
    pub fn rebuild<'a>(
        &mut self,
        now: i64,
        clock: TurnInstant,
        watching: &HashSet<SessionKey>,
        named: impl Fn(Kind, Option<usize>, &[usize]) -> Named<'a>,
    ) {
        self.merge_remote();
        self.merge_bots();
        self.index_unlisted_workers();
        let families = Families::of(&self.rows);
        self.shelve(&families, now, watching);
        self.place(&families, clock);
        let waiting = self.waiting_for_starters(&families);
        let waits = |ix: usize| waiting.contains(&families.starter(ix).unwrap_or(ix));
        let mut items = Vec::with_capacity(self.drafts.len() + self.rows.len() + 2);
        // As `merge_bots` found or made them.
        let bots = (self.ordered_bots().into_iter())
            .filter_map(|chat| self.rows.iter().position(|row| row.id == chat));
        items.extend(
            bots.filter(|&ix| self.sift(&self.sifted(&self.rows[ix]), &named))
                .map(Item::Session),
        );
        items.extend(
            self.drafts
                .iter()
                .enumerate()
                .filter(|(_, draft)| {
                    let sifted = Sifted {
                        machine: &draft.cwd.machine,
                        kind: draft.kind,
                        title: draft.title.as_deref(),
                        client: None,
                        own: draft.workspace,
                        added: &draft.added,
                    };
                    self.sift(&sifted, &named)
                })
                .map(|(ix, _)| Item::Draft(ix)),
        );
        let mut counts = [0; 4];
        for part in Part::ALL {
            let mut shown: Vec<_> = self
                .rows
                .iter()
                .enumerate()
                .filter(|(_, row)| row.bot.is_none() && !self.awaits_bot(row))
                .filter_map(|(ix, row)| {
                    let rank = self.rank(row)?;
                    (self.part_of(&families, ix) == part
                        && !waits(ix)
                        && self.sift(&self.sifted(row), &named))
                    .then_some((ix, rank))
                })
                .collect();
            // The active by pin, then by what presses most; each part's
            // ties by the newest activity in the family, a lead's own.
            shown.sort_by_key(|&(ix, marks)| {
                let sorts = self.sorts_by(ix).unwrap_or(marks);
                let presses = (part == Part::Active)
                    .then_some((Reverse(self.rows[ix].pinned.as_ref()), sorts.attention));
                (presses, Reverse(sorts.updated))
            });
            if part == Part::Active {
                counts[part.slot()] = self.push_active(&mut items, &families, shown);
                continue;
            }
            let count = shown.len();
            counts[part.slot()] = count;
            // An emptied shelf folds, so it comes back folded. Working, which
            // empties many times a day, stays open.
            if count == 0 && self.query.is_empty() {
                self.open[part.slot()] &= part == Part::Working;
                self.more[part.slot()] = 0;
            }
            if count > 0 {
                items.push(Item::Header(part));
            }
            if self.shelf_fold(part) == Fold::Closed {
                // As a folded section, it keeps the row on screen, and one
                // the user acts on.
                let kept = |&ix: &usize| part == Part::Working && self.stays_shown(&families, ix);
                items.extend(
                    shown
                        .iter()
                        .map(|(ix, _)| *ix)
                        .filter(kept)
                        .map(Item::Shelved),
                );
                continue;
            }
            let limit = self.limit(part);
            items.extend(shown.iter().take(limit).map(|&(ix, _)| Item::Shelved(ix)));
            if count > limit {
                items.push(Item::More(part));
            }
        }
        let first_header = items
            .iter()
            .position(|item| matches!(item, Item::Header(_)));
        if let (Some(first), true) = (first_header, self.query.is_empty()) {
            items.insert(first, Item::Gap);
        }
        self.counts = counts;
        self.items = items;
        self.summarize(&families);
        self.hold();
    }

    /// The rows that wait for their starters, which the sidebar leaves out
    /// with the families they head: sessions only their jobs named, not
    /// open here nor heard of from another machine, started by a session
    /// no row holds, before their machine's first saved list landed. The
    /// jobs of a rho before 3.34 name a session's starter but not what one
    /// at rest runs as, such as a lead between turns: only the list has it,
    /// and a busy daemon's list comes late. Shown, a lead's worker would stand on its
    /// own among the plain sessions until the lead's row came. A family
    /// that asks something of the user never waits: the title counts it,
    /// so it needs a row.
    fn waiting_for_starters(&self, families: &Families) -> HashSet<usize> {
        let asks = |ix: usize| {
            let row = &self.rows[ix];
            row.attention() == Attention::Asks || !row.asks.is_empty()
        };
        let waits = |ix: usize, row: &Row| {
            !row.saved
                && row.heard.is_none()
                && !self.listed.contains_key(&row.id.machine)
                && row.folds_under().is_some()
                && families.parents[ix].is_none()
                && !self.is_live(&row.id)
                && !asks(ix)
                && !families.members(ix).iter().any(|&member| asks(member))
        };
        let rows = self.rows.iter().enumerate();
        rows.filter(|&(ix, row)| waits(ix, row))
            .map(|(ix, _)| ix)
            .collect()
    }

    /// Pushes the active rows in rank order, the leads and then the others,
    /// each section under its header when there are leads. A folded section
    /// keeps the row whose family is on screen. Returns how many the others
    /// are, folded or not: the active shelf counts only them.
    fn push_active(
        &mut self,
        items: &mut Vec<Item>,
        families: &Families,
        shown: Vec<(usize, Rank)>,
    ) -> usize {
        let (leads, sessions): (Vec<_>, Vec<_>) = shown.into_iter().partition(|&(ix, _)| {
            self.rows[ix].kind == Kind::Lead && matches!(self.rows[ix].family, Family::Top(_))
        });
        self.lead_trees.clear();
        self.leads = leads.iter().map(|&(ix, _)| ix).collect();
        self.left_out.clear();
        if !self.query.is_empty() {
            for &(ix, _) in &sessions {
                let top = families
                    .starter(ix)
                    .filter(|top| self.rows[*top].kind == Kind::Lead && !self.leads.contains(top));
                if let Some(top) = top {
                    self.left_out.insert(self.rows[ix].id.clone(), top);
                }
            }
        }
        let headed = !leads.is_empty();
        for (section, rows) in [(Section::Leads, &leads), (Section::Sessions, &sessions)] {
            let line = self.section_line(section, rows);
            if headed && !rows.is_empty() {
                items.push(Item::Section(line));
            }
            let folded = headed && line.fold == Fold::Closed;
            for &(ix, _) in rows {
                if folded && !self.has_on_screen(families, ix) {
                    continue;
                }
                match section {
                    Section::Leads => {
                        items.push(Item::Lead(ix));
                        let tree = self.tree_of(families, ix);
                        self.lead_trees.insert(ix, tree);
                    }
                    Section::Sessions => items.push(Item::Session(ix)),
                }
            }
        }
        sessions.len()
    }

    /// The header of `section`, whose rows are `rows`.
    fn section_line(&self, section: Section, rows: &[(usize, Rank)]) -> SectionLine {
        let pressing = |attention: Attention| {
            rows.iter()
                .filter(|(_, rank)| rank.attention == attention)
                .count()
        };
        SectionLine {
            section,
            count: rows.len(),
            waiting: pressing(Attention::Asks),
            failed: pressing(Attention::Failed),
            done: pressing(Attention::Done),
            fold: self.fold_from(if self.is_folded(section) {
                Fold::Closed
            } else {
                Fold::Open
            }),
        }
    }

    /// Whether row `ix` or one of the family it heads is on screen.
    fn has_on_screen(&self, families: &Families, ix: usize) -> bool {
        iter::once(&ix)
            .chain(families.members(ix))
            .any(|&ix| self.is_on_screen(ix))
    }

    /// Puts every row on its shelf as of `now`, with its pin, its Done or
    /// Failed, and whether its agent watches a pull request (`watching`). A family sits
    /// on its starter's shelf, under its starter's pin: active while any of
    /// it is busy, else placed by its starter's mark and its newest
    /// activity ([`FamilyMarks`]). A session in it may be settled or
    /// snoozed apart from it ([`Row::apart`]).
    fn shelve(&mut self, families: &Families, now: i64, watching: &HashSet<SessionKey>) {
        for (ix, row) in self.rows.iter_mut().enumerate() {
            row.watching = watching.contains(&row.id);
            row.apart = None;
            if row.in_channel {
                // Its turns end in Discord, not for the person.
                row.last_turn = LastTurn::default();
                row.ended = Ended::Nothing;
                continue;
            }
            // Done waits for the daemon's list, which drops a session it
            // never lists, as a fork, before it says Done or notifies.
            row.last_turn = self.seen.last_turn(&row.id);
            let unseen = row.saved && self.seen.is_unseen(&row.id, &row.last_turn);
            let stands = match families.starter(ix) {
                Some(_) => !row.finished(),
                None => unseen,
            };
            row.ended = if stands && row.last_turn.failed {
                Ended::Failed { unseen }
            } else if unseen {
                Ended::Done
            } else {
                Ended::Nothing
            };
        }
        for top in 0..self.rows.len() {
            if families.starter(top).is_some() {
                continue;
            }
            // A subagent is its parent's: one whose parent the list doesn't
            // hold hides with all under it.
            if !self.rows[top].lists_by_itself() {
                for ix in iter::once(top).chain(families.members(top).iter().copied()) {
                    let row = &mut self.rows[ix];
                    row.family = Family::Hidden;
                    row.pinned = None;
                    row.apart = None;
                    row.watching = false;
                }
                continue;
            }
            let mut marks = families.marks(&self.rows, top, now);
            let row = &mut self.rows[top];
            row.pinned = row.pinned_place();
            if row.bot.is_some() {
                marks.rest = Shelf::Active;
                row.pinned = None;
            } else if row.left_channel() {
                marks.rest = Shelf::Settled;
            }
            row.family = Family::Top(marks);
            row.shelf = if marks.busy {
                Shelf::Active
            } else {
                marks.rest
            };
            let placed = row.shelf;
            for &ix in families.members(top) {
                let member = &mut self.rows[ix];
                member.family = Family::Started { rest: marks.rest };
                member.pinned = None;
                member.shelf = placed;
                member.apart = member.apart_from(marks.rest, now);
            }
        }
        // Nothing keeps what a shelved session watches current.
        for row in &mut self.rows {
            row.watching &= row.shelf == Shelf::Active;
        }
    }

    fn sifted<'a>(&'a self, row: &'a Row) -> Sifted<'a> {
        Sifted {
            machine: &row.id.machine,
            kind: row.kind,
            title: row.title.as_deref(),
            client: self.client(row),
            own: row.own_project(),
            added: &row.added,
        }
    }

    /// Whether `item` passes the filter and the search; `named` is
    /// [`Self::rebuild`]'s.
    fn sift<'a>(
        &self,
        item: &Sifted<'_>,
        named: &impl Fn(Kind, Option<usize>, &[usize]) -> Named<'a>,
    ) -> bool {
        let named = named(item.kind, item.own, item.added);
        let matches = |text: &str| contains_ignore_case(text, &self.query);
        let roots = named.iter().map(|&(_, root)| root);
        self.filter.shows(item.machine, roots)
            && (self.query.is_empty()
                || item.title.is_some_and(matches)
                || named.iter().any(|&(name, _)| matches(name))
                || item.client.is_some_and(matches))
    }

    /// Sessions on the active shelf, including children, whether or not the
    /// filter shows them: what they watch ranks their family, and says when
    /// its main session's work is finished ([`Row::audience`]).
    pub fn on_active_shelf(&self) -> Vec<SessionKey> {
        self.rows()
            // A subagent links no pull request of its own.
            .filter(|row| row.shelf == Shelf::Active && !row.is_delegated())
            .map(|row| row.id.clone())
            .collect()
    }

    /// The session rows on `which`, including any held back by paging.
    /// The active shelf lists its leads apart and never holds those back.
    pub fn count(&self, which: Part) -> usize {
        self.counts[which.slot()]
    }

    /// What it searches for.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Whether it shows nothing.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// What the list shows, in order.
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// The draft an [`Item::Draft`] points at.
    pub fn draft_at(&self, ix: usize) -> &DraftRow {
        &self.drafts[ix]
    }

    /// The row an [`Item`] points at.
    pub fn row_at(&self, ix: usize) -> &Row {
        &self.rows[ix]
    }

    /// A session or holder for checking a move again as the user takes it.
    pub fn shelf_row(&self, id: &SessionKey) -> Option<&Row> {
        self.holders.get(id).or_else(|| self.row(id))
    }

    /// Session `id`'s row, if it is listed.
    pub fn row(&self, id: &SessionKey) -> Option<&Row> {
        self.rows.iter().find(|row| row.id == *id)
    }

    /// The title of the session that `control`, asked on `machine`, acts on,
    /// if one is listed with a title. One on another machine, whose name there
    /// needn't be this app's, is found by its ID alone, and only if no two
    /// other machines list it: a copied rho home has the same sessions, and
    /// the same daemon ID, so nothing tells which copy is meant.
    pub fn title_acted_on(&self, machine: &MachineId, control: &SessionControl) -> Option<String> {
        let (session, whereabouts) = control.acts_on()?;
        let rows = self.rows.iter().filter(|row| row.id.id.as_str() == session);
        let row = only(rows, |on| {
            (on == machine) == (whereabouts == Whereabouts::Here)
        })?;
        let title: &str = row.title.as_ref()?;
        Some(visible_line(&plain_title(title.to_owned())))
    }

    /// The session a message on `machine` mentions by its `id` alone, as an
    /// agent links one (`rho:session/ID`): that machine's own, else another's
    /// if no two list it, as for [`Self::title_acted_on`].
    pub fn mentioned(&self, machine: &MachineId, id: &str) -> Option<&Row> {
        meant(
            machine,
            self.rows.iter().filter(|row| row.id.id.as_str() == id),
        )
    }

    /// Each of `ids` that [`Self::mentioned`] finds, in one pass of the list.
    pub fn all_mentioned<'a>(
        &'a self,
        machine: &MachineId,
        ids: &HashSet<&str>,
    ) -> HashMap<&'a str, &'a Row> {
        let mut found: HashMap<&str, Vec<&Row>> = HashMap::new();
        for row in &self.rows {
            if ids.contains(row.id.id.as_str()) {
                found.entry(row.id.id.as_str()).or_default().push(row);
            }
        }
        (found.into_iter())
            .filter_map(|(id, rows)| Some((id, meant(machine, rows.into_iter())?)))
            .collect()
    }

    /// Where session `id`'s own row is, which its daemon's listings, live
    /// session and job update: not a row only another machine's daemon
    /// lists ([`Heard::only`]), or one of what the machine says of its bot
    /// ([`bot`]), which the next rebuild replaces.
    fn own_row(&self, id: &SessionKey) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| row.id == *id && !row.only_heard() && row.source == Source::Session)
    }

    /// Every listed session, whatever the search and the filter show: all
    /// but the subagents it hides ([`Family::Hidden`]), which nothing
    /// counts, notifies of or asks pull requests for, and the holders'
    /// rows and that of a bot whose chat was never opened, which are no
    /// sessions ([`Row::holder`], [`Row::is_session`]).
    pub fn rows(&self) -> impl Iterator<Item = &Row> {
        (self.rows.iter()).filter(|row| row.listed() && row.is_session())
    }

    /// The filter's counts by project and machine, across all shelves.
    /// Each session matches independently, but for the bot's channels, which
    /// no filter lists. `named` gives projects as in
    /// [`Self::rebuild`].
    pub fn family_counts<'a>(
        &self,
        named: impl Fn(Kind, Option<usize>, &[usize]) -> Named<'a>,
    ) -> FamilyCounts {
        let mut counts = FamilyCounts::default();
        let listed = |row: &&Row| row.lists_by_itself() && !row.is_channels();
        for row in self.rows().filter(listed) {
            let machine = &row.id.machine;
            *counts.machines.entry(machine.clone()).or_default() += 1;
            let projects = named(row.kind, row.own_project(), &row.added);
            let roots: HashSet<_> = projects.into_iter().map(|(_, root)| root).collect();
            for root in roots {
                let place = Place::new(machine.clone(), root);
                *counts.projects.entry(place).or_default() += 1;
            }
        }
        counts
    }

    /// The rows of `parent`'s children: the subagents it runs and the
    /// sessions it started itself, not those they started in turn, nor the
    /// leads it started ([`Self::leads_started_by`]), in the list's order,
    /// whatever the search and the filter show.
    pub fn children_of<'a>(&'a self, parent: &'a SessionKey) -> impl Iterator<Item = &'a Row> + 'a {
        self.rows()
            .filter(move |row| row.folds_under() == Some(parent))
    }

    /// The rows of the leads session `starter` started, which are main
    /// sessions and none of its children.
    pub fn leads_started_by<'a>(
        &'a self,
        starter: &'a SessionKey,
    ) -> impl Iterator<Item = &'a Row> + 'a {
        self.rows()
            .filter(move |row| row.parent_id() == Some(starter) && row.folds_under().is_none())
    }

    /// Whether `parent` has a child row ([`Self::children_of`]).
    pub fn has_children(&self, parent: &SessionKey) -> bool {
        self.children_of(parent).next().is_some()
    }

    /// How many sessions wait for a person, how many but a bot's failed or
    /// are Done since one last saw them, and how many are working, whatever
    /// the search shows.
    pub fn busy(&self) -> Busy {
        let mut busy = Busy::default();
        for row in self.rows() {
            busy.add(row);
        }
        busy
    }
}

/// Which sessions the sidebar lists: every machine's but the hidden ones,
/// and when any projects are chosen, only sessions in those.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    hidden: BTreeSet<MachineId>,
    projects: BTreeSet<Place>,
}

impl Filter {
    /// Whether a session on `machine` that works in the projects at
    /// `roots` is listed: one of them must be chosen, if any are. A session
    /// in no project and given none, such as a lead's or a scratch
    /// session's, has no roots, so only its machine counts.
    fn shows<'a>(&self, machine: &MachineId, roots: impl IntoIterator<Item = &'a Path>) -> bool {
        if self.hidden.contains(machine) {
            return false;
        }
        if self.projects.is_empty() {
            return true;
        }
        let mut roots = roots.into_iter().peekable();
        if roots.peek().is_none() {
            return true;
        }
        roots.any(|root| {
            self.projects
                .iter()
                .any(|project| project.machine == *machine && project.path == root)
        })
    }

    /// Whether it hides nothing and keeps to no project.
    pub fn is_empty(&self) -> bool {
        self.hidden.is_empty() && self.projects.is_empty()
    }

    /// Whether it hides `machine`'s sessions.
    pub fn hides(&self, machine: &MachineId) -> bool {
        self.hidden.contains(machine)
    }

    /// Whether it keeps to `project`, among others.
    pub fn chose(&self, project: &Place) -> bool {
        self.projects.contains(project)
    }

    /// Hides `machine`'s sessions, or shows them again.
    pub fn toggle_machine(&mut self, machine: &MachineId) {
        if !self.hidden.remove(machine) {
            self.hidden.insert(machine.clone());
        }
    }

    /// Adds `project` to the chosen projects, or takes it off.
    pub fn toggle_project(&mut self, project: &Place) {
        if !self.projects.remove(project) {
            self.projects.insert(project.clone());
        }
    }

    /// Hides nothing and keeps to no project.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Shows `machine`'s sessions, if they were hidden.
    pub fn show_machine(&mut self, machine: &MachineId) {
        self.hidden.remove(machine);
    }

    /// Takes `project` off the chosen projects, if it was on them.
    pub fn drop_project(&mut self, project: &Place) {
        self.projects.remove(project);
    }

    /// Keeps to `project` alone, showing its machine if it was hidden.
    pub fn only_project(&mut self, project: &Place) {
        self.hidden.remove(&project.machine);
        self.projects = BTreeSet::from([project.clone()]);
    }

    /// Shows `machine` alone of `machines`: hides the others, and drops the
    /// chosen projects on them, which would leave it nothing to keep to.
    pub fn only_machine<'a>(
        &mut self,
        machine: &MachineId,
        machines: impl IntoIterator<Item = &'a MachineId>,
    ) {
        self.hidden = machines
            .into_iter()
            .filter(|other| *other != machine)
            .cloned()
            .collect();
        self.projects.retain(|project| project.machine == *machine);
    }

    /// Forgets `machine`, gone from the settings, which the menu no longer
    /// offers: it isn't hidden, and none of its projects is chosen. Returns
    /// whether the filter changed.
    pub fn forget_machine(&mut self, machine: &MachineId) -> bool {
        let before = self.clone();
        self.hidden.remove(machine);
        self.projects.retain(|project| project.machine != *machine);
        *self != before
    }

    /// Keeps to the chosen projects that `listed` says the menu offers, or
    /// may yet. Returns whether the filter changed.
    pub fn keep_projects(&mut self, listed: impl Fn(&Place) -> bool) -> bool {
        let before = self.projects.len();
        self.projects.retain(listed);
        self.projects.len() != before
    }

    /// The filter that hides the machines `hidden` and keeps to the
    /// projects `projects`, as the state database gave them back.
    pub fn new(hidden: BTreeSet<MachineId>, projects: BTreeSet<Place>) -> Self {
        Self { hidden, projects }
    }

    /// The machines whose sessions it hides.
    pub fn hidden(&self) -> &BTreeSet<MachineId> {
        &self.hidden
    }

    /// The projects it keeps to; every one when empty.
    pub fn projects(&self) -> &BTreeSet<Place> {
        &self.projects
    }
}

/// How many sessions are busy, by what they do; see [`SessionList::busy`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Busy {
    /// Sessions that wait for a person.
    pub waiting: usize,
    /// Active sessions whose turn failed since a person last saw them.
    pub failed: usize,
    /// Active main sessions that are Done, as [`SectionLine::done`] counts
    /// them, whatever the search shows.
    pub done: usize,
    /// Sessions whose turn runs, or will once it can.
    pub working: usize,
}

impl Busy {
    /// Counts `row`'s session.
    fn add(&mut self, row: &Row) {
        // Of a bot's conversations only what needs the person counts.
        if row.shelf == Shelf::Active && row.bot.is_none() {
            let failed = row.attention() == Attention::Failed;
            self.failed += usize::from(failed && !row.away());
            let done = matches!(row.family, Family::Top(marks) if marks.done());
            self.done += usize::from(done);
        }
        match row.activity {
            Activity::Waiting(_) => self.waiting += 1,
            // One that waits for a slot works as soon as it has one, and
            // one that asks its starter works once it answers.
            Activity::Working(_) | Activity::Asking | Activity::Queued(_) => {
                self.working += 1;
            }
            // Nobody needs to look at work that runs by itself, and a
            // session that can't restore runs nothing.
            Activity::Background | Activity::Idle | Activity::Lost | Activity::Ended(_) => {}
        }
    }
}

/// Whether `haystack` contains `needle`, ignoring case in any script, so
/// `É` finds `é`: how every list's search matches. Compares lowercase
/// chars as it goes and allocates nothing, so filtering on every
/// keystroke stays cheap.
pub fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    fn lower(text: &str) -> impl Iterator<Item = char> + '_ {
        text.chars().flat_map(char::to_lowercase)
    }
    needle.is_empty()
        || haystack.char_indices().any(|(at, _)| {
            let mut rest = lower(&haystack[at..]);
            lower(needle).all(|c| rest.next() == Some(c))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SessionSeen;

    /// [`SessionList::rebuild`]'s `named` for workspaces `workspace`
    /// names: a lead's added ones, a plain session's own then its added
    /// ones, as if every added directory were the user's project.
    pub(super) fn named<'a>(
        workspace: impl Fn(usize) -> (&'a str, &'a Path),
    ) -> impl Fn(Kind, Option<usize>, &[usize]) -> Named<'a> {
        move |kind, own, added| {
            let own = own.filter(|_| kind == Kind::Session);
            own.into_iter()
                .chain(added.iter().copied())
                .map(&workspace)
                .collect()
        }
    }
    use super::shelf::QUIET_AFTER;

    pub(super) fn id(text: &str) -> SessionKey {
        SessionKey::local(text)
    }

    pub(super) fn here() -> MachineId {
        MachineId::local()
    }

    pub(super) fn saved(text: &str, title: Option<&str>, updated: i64) -> SavedSession {
        SavedSession {
            agent: None,
            id: id(text),
            cwd: PathBuf::from("/w"),
            title: title.map(Arc::from),
            updated,
            mark: None,
            place: None,
            workspace: 0,
            added: Vec::new(),
            parent: None,
            parent_address: None,
            started_by: None,
            kind: Kind::Session,
            runtime: None,
        }
    }

    pub(super) fn live(text: &str, title: Option<&str>, activity: Activity) -> LiveSession {
        LiveSession {
            id: id(text),
            cwd: PathBuf::from("/w"),
            title: title.map(Arc::from),
            placeholder: NEW_SESSION,
            activity,
            typing: false,
            kind: Some(Kind::Session),
            added_dirs: None,
            runtime: None,
        }
    }

    impl SessionList {
        /// The row of its first item, a session.
        pub(super) fn row_at_first(&self) -> &Row {
            match self.items()[0] {
                Item::Session(ix) => self.row_at(ix),
                other => panic!("{other:?} is first"),
            }
        }
    }

    /// Session titles in list order, with headers and gaps.
    pub(super) fn shown(list: &SessionList) -> Vec<String> {
        list.items()
            .iter()
            .map(|&item| match item {
                Item::Draft(ix) => format!("draft {}", list.draft_at(ix).title()),
                Item::Session(ix) | Item::Shelved(ix) | Item::Lead(ix) => {
                    list.row_at(ix).title().to_string()
                }
                Item::Header(shelf) => format!("[{} {}]", shelf.label(), list.count(shelf)),
                Item::Section(line) if line.fold == Fold::Open => {
                    format!("[{}]", line.section.label())
                }
                Item::Section(line) => {
                    let chevron = if line.fold == Fold::Closed {
                        "›"
                    } else {
                        "•"
                    };
                    let SectionLine {
                        section,
                        count,
                        waiting,
                        done,
                        ..
                    } = line;
                    let label = section.label();
                    format!("[{label} {chevron} {count}, {waiting} waiting, {done} done]")
                }
                Item::More(shelf) => format!("[{} more {}]", shelf.label(), list.held_back(shelf)),
                Item::Gap => "~".to_owned(),
            })
            .collect()
    }

    pub(super) fn rebuild(list: &mut SessionList, now: i64) {
        rebuild_watching(list, now, &[]);
    }

    /// [`rebuild`], with the agents of `watching` watching a pull request.
    pub(super) fn rebuild_watching(list: &mut SessionList, now: i64, watching: &[&str]) {
        let watching = watching.iter().map(|text| id(text)).collect();
        list.rebuild(
            now,
            TurnInstant::now(),
            &watching,
            named(|_| ("atlas", Path::new("/w"))),
        );
    }

    /// A request names the session it acts on where that is, on the asking
    /// machine or, with an `@` folder, on another.
    #[test]
    fn a_request_names_the_session_it_acts_on() {
        let mut list = SessionList::default();
        list.set_saved(
            &here(),
            vec![saved("near", Some("# Near"), 1), saved("new", None, 1)],
        );
        // Both have the session "copied", as after copying a rho home.
        for (name, ids) in [("box", &["far", "copied"][..]), ("attic", &["copied"])] {
            let far = MachineId::from(name);
            let there = ids.iter().map(|id| {
                let mut row = saved(id, Some("Far"), 1);
                row.id = SessionKey::new(far.clone(), (*id).into());
                row
            });
            list.set_saved(&far, there.collect());
        }
        rebuild(&mut list, 2);
        for (session, folder, title) in [
            ("near", "/w", Some("Near")),
            ("box:near", "@box:/w", None),
            ("box:far", "@box:/w", Some("Far")),
            ("box:copied", "@box:/w", None),
            ("far", "/w", None),
            ("new", "/w", None),
        ] {
            let operation = rho_protocol::Operation::ControlSession {
                action: rho_protocol::SessionControlAction::Prompt,
                session: Some(rho_protocol::SessionId::new(session)),
                workspace: folder.into(),
                text: None,
            };
            let control = SessionControl::of(&operation).expect("it acts on a session");
            assert_eq!(
                list.title_acted_on(&here(), &control).as_deref(),
                title,
                "{session} in {folder}"
            );
        }
        // A message mentions one by its ID alone: its own machine's first.
        let (this, attic, laptop) = (here(), MachineId::from("attic"), MachineId::from("box"));
        for (machine, session, on) in [
            (&this, "near", Some(&this)),
            (&laptop, "near", Some(&this)),
            (&this, "far", Some(&laptop)),
            (&this, "copied", None),
            (&attic, "copied", Some(&attic)),
            (&this, "gone", None),
        ] {
            let found = list.mentioned(machine, session);
            let all = list.all_mentioned(machine, &HashSet::from([session, "new"]));
            for found in [found, all.get(session).copied()] {
                let found = found.map(|row| &row.id.machine);
                assert_eq!(found, on, "{session} on {machine:?}");
            }
        }
    }

    pub(super) fn mark(list: &mut SessionList, text: &str, mark: SessionMark) {
        assert!(list.set_mark(&id(text), mark), "{text} is listed");
    }

    /// What a daemon says of sessions `texts`: each turn ended at 5 and
    /// unseen since.
    pub(super) fn ended(texts: &[&str]) -> HashMap<SessionKey, LastTurn> {
        let turn = LastTurn {
            seen: SessionSeen::new(Some(5), None),
            ..LastTurn::default()
        };
        texts.iter().map(|text| (id(text), turn)).collect()
    }

    pub(super) fn job(text: &str, activity: JobActivity, elapsed: Option<u64>) -> JobSession {
        JobSession {
            id: id(text),
            cwd: PathBuf::from("/w"),
            title: Some(Arc::from(format!("job {text}"))),
            activity,
            turn_elapsed: elapsed.map(Duration::from_secs),
            waits_since: None,
            workspace: 0,
            parent: None,
            parent_address: None,
            started_by: None,
            kind: None,
            runtime: None,
            updated: 0,
            asks: Vec::new(),
        }
    }

    /// A job new to the list takes a row ahead of the rest, and a job named
    /// later in the same listing still titles its own row, not the one
    /// that moved into its place.
    #[test]
    fn a_new_jobs_row_moves_no_title_onto_another() {
        let now = TurnInstant::now();
        let mut list = SessionList::default();
        let untitled = JobSession {
            title: None,
            ..job("b", JobActivity::Working, None)
        };
        list.set_jobs(&here(), vec![untitled], now, 0);
        list.set_jobs(
            &here(),
            vec![
                job("a", JobActivity::Working, None),
                job("b", JobActivity::Working, None),
            ],
            now,
            0,
        );
        let title = |text: &str| list.row(&id(text)).map(Row::title);
        assert_eq!(title("a").as_deref(), Some("job a"));
        assert_eq!(title("b").as_deref(), Some("job b"));
    }

    /// The first page of a list drops no session it lacks, and one whose
    /// starter it lacks goes on waiting: only the whole list says that
    /// either is gone.
    #[test]
    fn a_page_of_a_list_drops_and_places_nothing_it_lacks() {
        let now = TurnInstant::now();
        let waits = JobSession {
            parent: Some(id("later")),
            ..job("waits", JobActivity::Working, Some(0))
        };
        let done = job("done", JobActivity::Working, None);
        let mut list = SessionList::default();
        list.set_jobs(&here(), vec![done, waits.clone()], now, 0);
        list.set_last_turns(&here(), ended(&["done"]));
        list.set_jobs(&here(), vec![waits], now, 0);
        list.add_saved(vec![saved("a", Some("a"), 9)]);
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), ["a", "job done"]);
        for _ in 0..2 {
            list.set_saved(&here(), vec![saved("a", Some("a"), 9)]);
        }
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), ["a", "job waits"]);
    }

    /// A session stands where its job says it runs, and a list read before
    /// its agent changed doesn't put it back. An older rho's job doesn't
    /// say, which leaves it to the list.
    #[test]
    fn a_late_list_never_moves_what_a_job_places() {
        let runs_as = |list: &mut SessionList, kind| {
            let job = JobSession {
                kind,
                ..job("s", JobActivity::Working, Some(1))
            };
            list.set_jobs(&here(), vec![job], TurnInstant::now(), 10);
            rebuild(list, 10);
            shown(list).join(" ")
        };
        let listed_as = |list: &mut SessionList, kind| {
            let session = SavedSession {
                kind,
                ..saved("s", Some("job s"), 5)
            };
            list.set_saved(&here(), vec![session]);
            rebuild(list, 10);
            shown(list).join(" ")
        };
        let mut list = SessionList::default();
        assert_eq!(runs_as(&mut list, Some(Kind::Lead)), "[Leads] job s");
        assert_eq!(listed_as(&mut list, Kind::Session), "[Leads] job s");
        assert_eq!(runs_as(&mut list, Some(Kind::Session)), "job s");
        assert_eq!(listed_as(&mut list, Kind::Lead), "job s");
        assert_eq!(runs_as(&mut list, None), "job s");
        assert_eq!(listed_as(&mut list, Kind::Lead), "[Leads] job s");
    }

    /// A lead at rest shows at once, by its own job, over a worker that works
    /// and the orchestrator at rest between them. That job alone doesn't keep
    /// one the list then lacks, as a deleted one's.
    #[test]
    fn a_lead_at_rest_shows_with_its_worker_until_a_list_lacks_it() {
        let jobs = |list: &mut SessionList| {
            let lead = JobSession {
                kind: Some(Kind::Lead),
                ..job("lead", JobActivity::Resting, None)
            };
            let orchestrator = JobSession {
                parent: Some(id("lead")),
                ..job("orchestrator", JobActivity::Resting, None)
            };
            let worker = JobSession {
                parent: Some(id("orchestrator")),
                ..job("worker", JobActivity::Working, Some(1))
            };
            let jobs = vec![lead, orchestrator, worker];
            list.set_jobs(&here(), jobs, TurnInstant::now(), 10);
            rebuild(list, 10);
            shown(list).join(" ")
        };
        let mut list = SessionList::default();
        for _ in 0..2 {
            assert_eq!(jobs(&mut list), "[Leads] job lead", "before any list");
            assert!(list.row(&id("lead")).unwrap().activity.is_idle());
        }
        list.set_saved(&here(), Vec::new());
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), ["job worker"], "deleted");
        assert_eq!(jobs(&mut list), "job worker", "nor do the next jobs");
    }

    /// A rename made here stands over the name that the session's job and an
    /// older list still have. Any other session has its job's.
    #[test]
    fn a_rename_made_here_outlasts_the_name_its_job_has() {
        let mut list = SessionList::default();
        let works = |list: &mut SessionList| {
            let jobs = ["a", "b"].map(|name| job(name, JobActivity::Working, Some(0)));
            list.set_jobs(&here(), jobs.into(), TurnInstant::now(), 10);
        };
        works(&mut list);
        list.rename(&id("a"), "Mine".into());
        let mut late = vec![saved("a", Some("old"), 5), saved("b", Some("old"), 4)];
        list.keep_changed(&HashSet::from([id("a")]), &HashSet::new(), &mut late);
        list.set_saved(&here(), late);
        works(&mut list);
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), ["Mine", "job b"]);
    }

    /// A new session never leaves the list, though its turn ended, seen
    /// elsewhere or in its view here, before any list had it: a list asked for before
    /// it was saved may land after. One no list has goes with the next.
    #[test]
    fn a_session_saved_late_never_leaves_the_list() {
        for (ever_listed, on_screen) in [(true, false), (false, false), (true, true)] {
            let mut list = SessionList::default();
            let row = |list: &mut SessionList| {
                rebuild(list, 10);
                let title = list.row(&id("s")).and_then(|row| row.title.clone());
                (title, !list.missing(&here()).is_empty())
            };
            let lands = |list: &mut SessionList, saved| {
                list.set_saved(&here(), saved);
                row(list)
            };
            let works = |list: &mut SessionList, jobs| {
                list.set_jobs(&here(), jobs, TurnInstant::now(), 10);
                row(list)
            };
            let lacked = (Some("job s".into()), true);
            let queued = job("s", JobActivity::Queued(None), None);
            assert_eq!(works(&mut list, vec![queued]), lacked);
            assert_eq!(lands(&mut list, Vec::new()), lacked, "not saved yet");
            if on_screen {
                list.set_live(live("s", Some("job s"), Activity::Idle), 0, None, 10);
                assert!(list.forget_live(&id("s")), "its end, first seen here");
            }
            assert_eq!(works(&mut list, Vec::new()), lacked, "its end, seen");
            assert_eq!(lands(&mut list, Vec::new()), lacked, "asked for before");
            let next = ever_listed.then(|| saved("s", Some("job s"), 5));
            let then = lacked.0.filter(|_| ever_listed);
            assert_eq!(lands(&mut list, next.into_iter().collect()), (then, false));
        }
    }

    /// Pages add to what a list says of last turns until the jobs, or a whole
    /// list, came: the jobs' last word stands, also as they connect anew.
    #[test]
    fn a_list_says_how_turns_ended_until_the_jobs_do() {
        let mut list = SessionList::default();
        list.add_last_turns(ended(&["done"]));
        list.add_last_turns(ended(&["later"]));
        list.add_saved(
            ["rests", "done", "later"]
                .map(|it| saved(it, None, 9))
                .into(),
        );
        rebuild(&mut list, 10);
        assert!(list.is_new(&here()), "it has pages alone");
        let is_done = |list: &SessionList, text| list.row(&id(text)).unwrap().ended == Ended::Done;
        assert!(is_done(&list, "done") && is_done(&list, "later"));
        assert!(!is_done(&list, "rests"));

        list.set_jobs(&here(), Vec::new(), TurnInstant::now(), 10);
        assert!(!list.is_new(&here()), "the jobs say more");
        list.set_saved(&here(), vec![saved("rests", None, 9)]);
        list.jobs_unheard(&here());
        assert!(!list.is_new(&here()), "their last word stands");
    }

    /// A lead the list called Done, which its jobs say waits on work of its
    /// own, rises as a worker under it asks.
    #[test]
    fn a_waiting_lead_the_list_called_done_rises_as_its_worker_asks() {
        let mut list = SessionList::default();
        let lead = |text, updated| SavedSession {
            kind: Kind::Lead,
            ..saved(text, Some(text), updated)
        };
        let worker = SavedSession {
            parent: Some(id("waits")),
            ..saved("worker", None, 1)
        };
        list.add_last_turns(ended(&["done", "waits"]));
        list.set_saved(&here(), vec![lead("done", 8), lead("waits", 7), worker]);
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), ["[Leads]", "done", "waits"]);

        let waits = JobSession {
            title: None,
            ..job("waits", JobActivity::Background, None)
        };
        let asks = job("worker", JobActivity::Waiting, None);
        list.set_jobs(&here(), vec![waits, asks], TurnInstant::now(), 10);
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), ["[Leads]", "waits", "done"]);
    }

    /// A session only its job names, whose starter no row holds, waits
    /// for its machine's first saved list, and stands on its own once that
    /// list still lacks the starter, as when it was deleted, or at once
    /// when the daemon refuses to list. One that asks the user something
    /// never waits.
    #[test]
    fn a_session_whose_starter_never_lists_stands_on_its_own() {
        let now = TurnInstant::now();
        let started = |text: &str, activity| JobSession {
            parent: Some(id("gone")),
            ..job(text, activity, Some(0))
        };
        let mut list = SessionList::default();
        list.set_jobs(&here(), vec![started("lost", JobActivity::Working)], now, 0);
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), Vec::<String>::new(), "waits for its starter");
        list.set_jobs(
            &here(),
            vec![
                started("lost", JobActivity::Working),
                started("asks", JobActivity::Waiting),
            ],
            now,
            0,
        );
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), ["job asks"], "asks, so never waits");
        list.set_saved(&here(), Vec::new());
        rebuild(&mut list, 10);
        let mut all = shown(&list);
        all.sort();
        assert_eq!(all, ["job asks", "job lost"], "the first list lacks it");

        let mut list = SessionList::default();
        list.set_jobs(&here(), vec![started("late", JobActivity::Working)], now, 0);
        assert!(list.list_refused(&here()));
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), ["job late"]);
    }

    /// A session put off needs the person only until it is opened, here or
    /// anywhere: its job at work says what it does, and the sign stays away
    /// after. Nor does the sign outlive the connection to its machine.
    #[test]
    fn a_session_put_off_needs_the_person_until_it_is_opened_anywhere() {
        let now = TurnInstant::now();
        let itself = |text: &str| PutOff {
            row: id(text),
            child: None,
        };
        let needs_you = |list: &SessionList| {
            list.row(&id("old")).and_then(Row::status) == Some(Status::NeedsYou(None))
        };
        let put_off = || {
            let mut list = SessionList::default();
            list.set_saved(&here(), vec![saved("old", None, 1)]);
            list.set_jobs(&here(), Vec::new(), now, 0);
            list.set_put_off(&id("old"), itself("old"));
            assert!(needs_you(&list));
            list.set_jobs(&here(), Vec::new(), now, 0);
            assert!(needs_you(&list), "nothing opened it");
            list
        };
        for activity in [
            JobActivity::Working,
            JobActivity::Queued(None),
            JobActivity::Asking,
            JobActivity::Waiting,
        ] {
            let mut list = put_off();
            list.set_jobs(&here(), vec![job("old", activity, None)], now, 0);
            if activity == JobActivity::Working {
                let status = list.row(&id("old")).and_then(Row::status);
                assert!(matches!(status, Some(Status::Working(_))), "{status:?}");
            }
            list.set_jobs(&here(), Vec::new(), now, 0);
            assert!(!needs_you(&list), "after {activity:?}");
        }

        // The jobs had it at work before the refusal was known here.
        let mut list = SessionList::default();
        list.set_saved(&here(), vec![saved("old", None, 1)]);
        let works = || vec![job("old", JobActivity::Working, None)];
        list.set_jobs(&here(), works(), now, 0);
        list.set_put_off(&id("old"), itself("old"));
        list.set_jobs(&here(), Vec::new(), now, 0);
        assert!(!needs_you(&list), "opened elsewhere first");

        // They are from before a restart, which ended that work.
        list.set_jobs(&here(), works(), now, 0);
        list.jobs_unheard(&here());
        list.set_put_off(&id("old"), itself("old"));
        assert!(needs_you(&list), "before the new jobs");
        list.set_jobs(&MachineId::remote("workstation"), Vec::new(), now, 0);
        assert!(needs_you(&list), "another machine's jobs don't say");
        list.set_jobs(&here(), Vec::new(), now, 0);
        assert!(needs_you(&list), "after them");

        let mut list = put_off();
        list.jobs_lost(&here(), now, 0);
        assert!(!needs_you(&list), "the machine is gone");
    }

    /// The row of the session on top says it for a subagent or a side chat
    /// put off, unless a turn of its own is under way, and until the last of
    /// them is opened, here or anywhere, or the machine is gone. Its
    /// children are named so the parent can lead to them.
    #[test]
    fn a_child_put_off_needs_the_person_in_the_row_of_its_session() {
        let now = TurnInstant::now();
        let needs_you = |list: &SessionList| {
            list.row(&id("top")).and_then(Row::status) == Some(Status::NeedsYou(None))
        };
        let put_off = |children: &[(&str, Option<&str>)]| {
            let mut list = SessionList::default();
            list.set_saved(&here(), vec![saved("top", None, 1)]);
            list.set_jobs(&here(), Vec::new(), now, 0);
            for (child, title) in children {
                let put_off = PutOff {
                    row: id("top"),
                    child: title.map(str::to_owned),
                };
                list.set_put_off(&id(child), put_off);
            }
            assert!(needs_you(&list));
            list
        };
        let titles = |list: &SessionList| -> Vec<String> {
            let waiting = list.children_put_off(&id("top"));
            waiting.into_iter().map(|(_, title)| title).collect()
        };

        let mut list = put_off(&[
            ("b", Some("Write")),
            ("a", Some("Read")),
            ("side", Some("Side chat")),
        ]);
        assert_eq!(titles(&list), ["Read", "Side chat", "Write"]);
        list.set_live(live("top", None, Activity::Idle), 0, None, 2);
        assert!(needs_you(&list), "opening it opens no subagent");
        list.set_live(live("top", None, Activity::Working(None)), 0, None, 2);
        assert!(!needs_you(&list), "it works itself");
        list.set_live(live("top", None, Activity::Idle), 0, None, 2);
        list.forget_live(&id("side"));
        list.forget_live(&id("a"));
        assert!(needs_you(&list), "one still waits");
        assert_eq!(titles(&list), ["Write"]);
        list.forget_live(&id("b"));
        assert!(!needs_you(&list) && titles(&list).is_empty());

        let mut list = put_off(&[("a", Some("Read"))]);
        let works = vec![job("a", JobActivity::Working, None)];
        list.set_jobs(&here(), works, now, 0);
        list.set_jobs(&here(), Vec::new(), now, 0);
        assert!(!needs_you(&list), "opened elsewhere");

        let mut list = put_off(&[("a", Some("Read"))]);
        list.jobs_lost(&here(), now, 0);
        assert!(!needs_you(&list), "the machine is gone");
    }

    /// A turn another client runs makes its long quiet session active, and
    /// leaves it active when it ends. Its clock starts where the daemon says
    /// and keeps that start as the turn goes on.
    #[test]
    fn a_job_makes_its_session_active_and_keeps_its_clock() {
        let now = TurnInstant::now();
        let mut list = SessionList::default();
        list.set_saved(&here(), vec![saved("old", Some("older"), 1)]);
        let today = 1 + QUIET_AFTER + 1;
        rebuild(&mut list, today);
        assert_eq!(shown(&list), ["~", "[Settled 1]"]);

        list.set_jobs(
            &here(),
            vec![job("old", JobActivity::Working, Some(90))],
            now,
            today,
        );
        rebuild(&mut list, today);
        assert_eq!(shown(&list), ["~", "[Working 1]"]);
        let began = now
            .checked_sub(Duration::from_secs(90))
            .expect("uptime over 90 s");
        assert_eq!(
            list.row(&id("old")).map(|row| row.activity),
            Some(Activity::Working(Some(began)))
        );

        // A second later the daemon says 91 s; the row's clock doesn't move.
        let later = now
            .checked_add(Duration::from_secs(1))
            .expect("a second on");
        list.set_jobs(
            &here(),
            vec![job("old", JobActivity::Working, Some(91))],
            later,
            today,
        );
        assert_eq!(
            list.row(&id("old")).map(|row| row.activity),
            Some(Activity::Working(Some(began)))
        );

        // Waiting is another activity, with its own start.
        list.set_jobs(
            &here(),
            vec![job("old", JobActivity::Waiting, Some(92))],
            later,
            today,
        );
        assert_eq!(
            list.row(&id("old")).map(|row| row.activity),
            Some(Activity::Waiting(Some(later)))
        );

        list.set_jobs(&here(), Vec::new(), later, today);
        rebuild(&mut list, today);
        assert_eq!(shown(&list), ["job old"], "the turn was activity");
    }

    /// Work already under way when the app connects is as old as the daemon
    /// says, or of no known age: never as new as the connection. Work that
    /// begins while the app listens is as old as it saw.
    #[test]
    fn work_is_dated_by_the_daemon_or_by_the_app_that_saw_it_begin() {
        const UNIX: i64 = 1_000_000;
        let now = TurnInstant::now();
        let ago = |seconds| now.checked_sub(Duration::from_secs(seconds));
        let waits = |turn, since: Option<i64>| JobSession {
            waits_since: since.map(|ago| UNIX - ago),
            ..job("a", JobActivity::Waiting, turn)
        };
        let works = |turn| job("a", JobActivity::Working, turn);
        let cases = [
            (
                "dated wait",
                waits(Some(1500), Some(1440)),
                ago(1440),
                ago(1440),
            ),
            (
                "a subagent's question",
                waits(Some(1500), None),
                None,
                Some(now),
            ),
            (
                "a daemon's clock ahead",
                waits(Some(1500), Some(-5)),
                None,
                Some(now),
            ),
            (
                "one far behind",
                waits(Some(90), Some(1440)),
                None,
                Some(now),
            ),
            ("dated turn", works(Some(300)), ago(300), ago(300)),
            ("an older daemon's turn", works(None), None, Some(now)),
        ];
        for (case, job, found, begun) in cases {
            let since = |list: &SessionList| match list.row(&id("a")).map(|row| row.activity) {
                Some(Activity::Working(since) | Activity::Waiting(since)) => since,
                other => panic!("{case}: {other:?}"),
            };
            let mut list = SessionList::default();
            list.set_jobs(&here(), vec![job.clone()], now, UNIX);
            assert_eq!(since(&list), found, "{case}, found under way");
            // Rho sends no job again for its turn's time alone.
            let later = now.checked_add(Duration::from_secs(60));
            let later = later.expect("a minute on");
            list.set_jobs(&here(), vec![job.clone()], later, UNIX + 60);
            assert_eq!(since(&list), found, "{case}, listed again as it came");

            list.set_jobs(&here(), Vec::new(), now, UNIX);
            list.set_jobs(&here(), vec![job.clone()], now, UNIX);
            assert_eq!(since(&list), begun, "{case}, begun meanwhile");

            list.set_jobs(&here(), Vec::new(), now, UNIX);
            list.jobs_unheard(&here());
            list.set_jobs(&here(), vec![job.clone()], now, UNIX);
            assert_eq!(since(&list), found, "{case}, after a reconnect");

            // Other work ended and this began while the link was down, which
            // keeps the rows.
            let ended = JobSession {
                turn_elapsed: Some(Duration::from_secs(7200)),
                waits_since: None,
                ..job.clone()
            };
            list.set_jobs(&here(), Vec::new(), now, UNIX);
            list.set_jobs(&here(), vec![ended], now, UNIX);
            list.jobs_unheard(&here());
            list.set_jobs(&here(), vec![job.clone()], now, UNIX);
            assert_eq!(since(&list), found, "{case}, begun during an outage");

            // A subagent's question comes and goes, which leaves the wait
            // undated meanwhile.
            let joined = JobSession {
                waits_since: None,
                ..job.clone()
            };
            list.set_jobs(&here(), vec![joined], now, UNIX);
            list.set_jobs(&here(), vec![job], now, UNIX);
            assert_eq!(since(&list), found, "{case}, joined by another");
        }
    }

    /// A running session the saved list lacks, such as one that has saved
    /// nothing yet, is listed while its job lasts. An open session's own
    /// view outranks the job list. One the daemon never lists, as a fork, is
    /// never Done: it goes with the second list after its turn.
    #[test]
    fn a_job_without_a_saved_session_gets_a_row_while_it_runs() {
        let now = TurnInstant::now();
        let mut list = SessionList::default();
        list.set_jobs(
            &here(),
            vec![job("fresh", JobActivity::Working, Some(0))],
            now,
            3,
        );
        rebuild(&mut list, 3);
        assert_eq!(shown(&list), ["job fresh"]);
        assert_eq!(
            list.row(&id("fresh")).map(|row| row.activity),
            Some(Activity::Working(Some(now)))
        );

        list.set_live(live("fresh", None, Activity::Idle), 0, None, 3);
        assert_eq!(
            list.row(&id("fresh")).map(|row| row.activity),
            Some(Activity::Idle)
        );

        list.clear_live(&here());
        rebuild(&mut list, 3);
        assert!(shown(&list).is_empty(), "gone with the connection");

        list.set_jobs(
            &here(),
            vec![job("fork", JobActivity::Working, None)],
            now,
            4,
        );
        list.set_last_turns(&here(), ended(&["fork"]));
        list.set_jobs(&here(), Vec::new(), now, 5);
        rebuild(&mut list, 5);
        assert_eq!(
            list.row(&id("fork")).map(|row| row.ended == Ended::Done),
            Some(false),
            "not Done until the daemon lists it"
        );
        list.set_saved(&here(), Vec::new());
        rebuild(&mut list, 5);
        assert_eq!(shown(&list), ["job fork"], "asked for before its end");
        list.set_saved(&here(), Vec::new());
        rebuild(&mut list, 5);
        assert!(shown(&list).is_empty(), "the daemon doesn't list it");
    }

    #[test]
    fn live_and_saved_sessions_merge_into_one_row_each() {
        let mut list = SessionList::default();
        list.set_saved(
            &here(),
            vec![saved("old", None, 1), saved("new", Some("newer"), 2)],
        );
        list.set_live(live("fresh", None, Activity::Idle), 0, None, 3);
        rebuild(&mut list, 3);
        assert_eq!(shown(&list), ["New session", "newer", "Untitled"]);

        // The agent saves it with its title; the live title (none yet)
        // doesn't hide the saved one.
        list.set_saved(
            &here(),
            vec![saved("fresh", Some("named"), 3), saved("old", None, 1)],
        );
        rebuild(&mut list, 3);
        assert_eq!(shown(&list), ["named", "Untitled"]);

        // A live title beats the saved one, and a restart drops the rows
        // the agent never saved.
        list.set_live(live("old", Some("live title"), Activity::Idle), 0, None, 4);
        list.set_live(live("new", None, Activity::Idle), 0, None, 4);
        rebuild(&mut list, 4);
        assert_eq!(shown(&list), ["New session", "named", "live title"]);
        list.clear_live(&here());
        rebuild(&mut list, 4);
        assert_eq!(shown(&list), ["named", "live title"]);
    }

    #[test]
    fn busy_sessions_stay_active_and_a_finished_turn_unsettles() {
        let mut list = SessionList::default();
        list.set_saved(&here(), vec![saved("a", Some("a"), 10)]);
        mark(&mut list, "a", SessionMark::Done { at: 20 });
        rebuild(&mut list, 30);
        assert_eq!(list.count(Part::Settled), 1);

        let started = TurnInstant::now();
        list.set_live(
            live("a", None, Activity::Working(Some(started))),
            0,
            None,
            40,
        );
        rebuild(&mut list, 40);
        assert_eq!(list.count(Part::Active), 1, "busy shows as active");

        list.set_live(live("a", None, Activity::Idle), 0, None, 50);
        rebuild(&mut list, 50);
        assert_eq!(list.count(Part::Active), 1, "the turn is new activity");
    }

    /// A turn's end leaves a session above one the daemon dates earlier,
    /// though the daemon's clock is ahead of this one's, whether its jobs
    /// or its open view says the turn ended.
    #[test]
    fn a_turns_end_never_dates_a_session_earlier() {
        type Says = fn(&mut SessionList, bool);
        let by_job: Says = |list, works| {
            let job = works.then(|| JobSession {
                title: None,
                ..job("a", JobActivity::Working, None)
            });
            let jobs = job.into_iter().collect();
            list.set_jobs(&here(), jobs, TurnInstant::now(), 90);
        };
        let by_view: Says = |list, works| {
            let activity = if works {
                Activity::Working(None)
            } else {
                Activity::Idle
            };
            list.set_live(live("a", None, activity), 0, None, 90);
        };
        for (case, says) in [("its job", by_job), ("its view", by_view)] {
            let mut list = SessionList::default();
            says(&mut list, true);
            list.set_saved(
                &here(),
                vec![saved("a", Some("a"), 100), saved("b", Some("b"), 99)],
            );
            says(&mut list, false);
            rebuild(&mut list, 90);
            assert_eq!(shown(&list), ["a", "b"], "{case}");
        }
    }

    /// A turn of a bot's session in a channel that ends is never Done, which
    /// would notify. One Rho lists is an old one, on the Settled shelf, or
    /// pinned. See [`bot`] for the one that answers there now.
    #[test]
    fn a_bots_session_in_a_channel_is_never_done_and_settles_once_old() {
        let mut list = SessionList::default();
        list.set_saved(&here(), vec![saved("a", Some("a"), 2)]);
        list.note_bot_channels([(id("bot"), "c-1".to_owned())]);
        let ended = LastTurn {
            seen: SessionSeen::new(Some(5), None),
            ..LastTurn::default()
        };
        list.set_last_turns(&here(), HashMap::from([(id("bot"), ended)]));
        let working = job("bot", JobActivity::Working, None);
        list.set_jobs(&here(), vec![working], TurnInstant::now(), 0);
        rebuild(&mut list, 0);
        assert!(list.missing(&here()).is_empty(), "no list has it");
        assert_eq!(list.row(&id("bot")).expect("its row").ended, Ended::Nothing);

        list.set_jobs(&here(), Vec::new(), TurnInstant::now(), 0);
        for (mark, shows) in [
            (SessionMark::Done { at: 3 }, ["a", "[Settled 1]"]),
            (SessionMark::Pinned { at: 3 }, ["bot", "a"]),
        ] {
            let bot = SavedSession {
                mark: Some(mark),
                ..saved("bot", Some("bot"), 3)
            };
            // Newer than the mark.
            let work = SavedSession {
                parent: Some(id("bot")),
                ..saved("work", Some("work"), 9)
            };
            list.set_saved(&here(), vec![saved("a", Some("a"), 2), bot, work]);
            rebuild(&mut list, 0);
            let mut seen = shown(&list);
            seen.retain(|line| line != "~");
            assert_eq!(seen, shows);
        }
    }

    /// Drafts come first, then pinned sessions, the latest pinned first,
    /// whatever their age; the rest keep newest first.
    #[test]
    fn drafts_then_pinned_sessions_head_the_list() {
        let mut list = SessionList::default();
        list.set_saved(
            &here(),
            vec![
                saved("a", Some("a"), 3),
                saved("b", Some("b"), 2),
                saved("old", Some("old"), 1),
            ],
        );
        mark(&mut list, "old", SessionMark::Pinned { at: 10 });
        mark(&mut list, "b", SessionMark::Pinned { at: 20 });
        rebuild(&mut list, 30);
        assert_eq!(shown(&list), ["b", "old", "a"]);

        mark(&mut list, "b", SessionMark::Kept { at: 30 });
        rebuild(&mut list, 30);
        assert_eq!(shown(&list), ["old", "a", "b"]);

        let draft = DraftRow::new(
            1,
            Kind::Session,
            Place::new(here(), "/w"),
            Some("half a thought".into()),
            Some(0),
            Vec::new(),
            None,
        );
        assert!(list.set_drafts(vec![draft.clone()]));
        assert!(!list.set_drafts(vec![draft]), "unchanged");
        rebuild(&mut list, 30);
        assert_eq!(shown(&list), ["draft half a thought", "old", "a", "b"]);
    }

    /// The active list reads as an inbox: under the pins, a session that
    /// asks comes first, then the Done ones, then those at rest, a turn just
    /// begun among them, newest first within each, and the ones that run by
    /// themselves in their own part. A pin holds its row on top whatever the
    /// session does. A session whose agent watches a pull request runs by
    /// itself, Done or not, while it is active: a settled one's watch isn't
    /// kept current.
    #[test]
    fn the_active_list_ranks_sessions_as_an_inbox() {
        let now = TurnInstant::now();
        let names = ["working", "idle", "done", "background", "asking", "pinned"];
        let mut list = SessionList::default();
        list.set_saved(
            &here(),
            names
                .into_iter()
                .zip([6, 5, 4, 3, 2, 1])
                .map(|(name, updated)| saved(name, Some(name), updated))
                .collect(),
        );
        mark(&mut list, "pinned", SessionMark::Pinned { at: 10 });
        list.set_last_turns(&here(), ended(&["done"]));
        for (name, activity) in [
            ("working", Activity::Working(Some(now))),
            ("asking", Activity::Waiting(Some(now))),
            ("background", Activity::Background),
            ("pinned", Activity::Working(Some(now))),
        ] {
            list.set_live(live(name, None, activity), 0, None, 20);
        }
        rebuild(&mut list, 20);
        assert_eq!(
            shown(&list),
            [
                "pinned",
                "asking",
                "done",
                "working",
                "idle",
                "~",
                "[Working 1]"
            ]
        );

        // Its turn over, a session rises to the Done ones, newest first.
        list.set_live(live("working", None, Activity::Idle), 0, None, 21);
        list.set_last_turns(&here(), ended(&["done", "working"]));
        rebuild(&mut list, 21);
        assert_eq!(
            shown(&list),
            [
                "pinned",
                "asking",
                "working",
                "done",
                "idle",
                "~",
                "[Working 1]"
            ]
        );

        // Its agent watches a PR: it will wake by itself, so it isn't Done.
        rebuild_watching(&mut list, 21, &["working"]);
        assert_eq!(
            shown(&list),
            [
                "pinned",
                "asking",
                "done",
                "idle",
                "working",
                "~",
                "[Working 1]"
            ]
        );
        // Unless a person waits on the turn that ended.
        let mut turns = ended(&["done", "working"]);
        for turn in turns.values_mut() {
            turn.prompted_by = Some(crate::PromptedBy::Person);
        }
        list.set_last_turns(&here(), turns);
        rebuild_watching(&mut list, 21, &["working"]);
        assert_eq!(
            shown(&list),
            [
                "pinned",
                "asking",
                "working",
                "done",
                "idle",
                "~",
                "[Working 1]"
            ]
        );
        // Settled, nothing keeps its watch current: the row doesn't say.
        mark(&mut list, "working", SessionMark::Done { at: 21 });
        rebuild_watching(&mut list, 21, &["working"]);
        assert!(!list.row(&id("working")).expect("the row").watching);
    }

    /// A session its runtime couldn't restore says so,
    /// and asks for the user as a request does.
    #[test]
    fn a_lost_session_cant_restore_and_asks() {
        let now = TurnInstant::now();
        let mut list = SessionList::default();
        list.set_saved(
            &here(),
            vec![
                saved("idle", Some("idle"), 3),
                saved("asking", Some("asking"), 2),
                saved("lost", Some("lost"), 1),
            ],
        );
        list.set_live(
            live("asking", None, Activity::Waiting(Some(now))),
            0,
            None,
            4,
        );
        list.set_live(live("lost", None, Activity::Lost), 0, None, 4);
        rebuild(&mut list, 4);
        assert_eq!(
            list.row(&id("lost")).and_then(Row::status),
            Some(Status::CantRestore)
        );
        assert_eq!(shown(&list), ["asking", "lost", "idle"]);
    }

    /// An agent's row drops the heading marker a first prompt opens with,
    /// and its bold markers, closed or cut off; a title that only starts
    /// with "#", such as a PR number, or is nothing but markers, stays
    /// whole.
    #[test]
    fn a_title_drops_the_markdown_of_a_first_prompt() {
        let table = [
            ("# Probe: what ACP v2 adds", "Probe: what ACP v2 adds"),
            ("###  Plan", "Plan"),
            ("#243 follow-up", "#243 follow-up"),
            ("# ", "# "),
            ("Fix # 2", "Fix # 2"),
            (
                "# rho-ui: hides Submit when zoomed in **The use…",
                "rho-ui: hides Submit when zoomed in The use…",
            ),
            ("Port **the** lexer", "Port the lexer"),
            ("Benchmark 2**10 vs pow", "Benchmark 2**10 vs pow"),
            ("**", "**"),
        ];
        let mut list = SessionList::default();
        let sessions = (0..)
            .zip(table)
            .map(|(ix, (title, _))| saved(&ix.to_string(), Some(title), ix));
        list.set_saved(&here(), sessions.collect());
        for (ix, (title, shown)) in (0..).zip(table) {
            let row = list.row(&id(&ix.to_string())).expect("listed");
            assert_eq!(&*row.display_title(), shown, "{title:?}");
        }
    }

    /// Seeing the session on screen clears its Done at once and names it
    /// for the daemon once per turn's end, however often the app asks or
    /// other sessions' word moves, until the daemon answers or didn't hear.
    #[test]
    fn seeing_a_done_session_names_it_once_until_the_daemon_answers() {
        let done = |list: &mut SessionList| {
            rebuild(list, 0);
            list.row(&id("a"))
                .is_some_and(|row| row.ended == Ended::Done)
        };
        // What the daemon says of "a", and of "b", whose turn ended at
        // `b_ended`.
        let says_with = |list: &mut SessionList, ended, seen, b_ended| {
            let turn = |ended, seen| LastTurn {
                seen: SessionSeen::new(Some(ended), seen),
                ..LastTurn::default()
            };
            let a = (id("a"), turn(ended, seen));
            let b = (id("b"), turn(b_ended, None));
            list.set_last_turns(&here(), HashMap::from([a, b]));
        };
        let says = |list: &mut SessionList, ended, seen| says_with(list, ended, seen, 1);
        let mut list = SessionList::default();
        list.set_saved(&here(), vec![saved("a", Some("a"), 1)]);
        list.set_on_screen(Some(&id("a")));
        assert_eq!(list.mark_on_screen_seen(), None, "nothing to tell");
        says(&mut list, 5, None);
        assert!(done(&mut list));

        assert_eq!(list.mark_on_screen_seen(), Some(id("a")));
        assert!(!done(&mut list), "seen at once");
        assert_eq!(list.mark_on_screen_seen(), None, "told once");
        says_with(&mut list, 5, None, 2);
        assert!(!done(&mut list), "another session's word moved, not its");

        list.unheard_seen(&id("a"));
        assert!(done(&mut list), "the daemon didn't hear");
        assert_eq!(list.mark_on_screen_seen(), Some(id("a")));
        says(&mut list, 5, Some(6));
        assert!(!done(&mut list));
        assert_eq!(list.mark_on_screen_seen(), None);
        says(&mut list, 7, Some(6));
        assert_eq!(list.mark_on_screen_seen(), Some(id("a")), "a new end");
    }

    #[test]
    fn shelves_follow_the_active_sessions_and_open_on_click_or_search() {
        let mut list = SessionList::default();
        list.set_saved(
            &here(),
            vec![
                saved("a", Some("Design the UI"), 3),
                saved("b", Some("Fix boot"), 2),
                saved("old", Some("Old work"), 1),
            ],
        );
        mark(&mut list, "a", SessionMark::Done { at: 5 });
        mark(&mut list, "old", SessionMark::Snoozed { until: 100 });
        rebuild(&mut list, 5);
        assert_eq!(
            shown(&list),
            ["Fix boot", "~", "[Snoozed 1]", "[Settled 1]"]
        );

        list.toggle(Part::Settled);
        rebuild(&mut list, 5);
        assert_eq!(
            shown(&list),
            [
                "Fix boot",
                "~",
                "[Snoozed 1]",
                "[Settled 1]",
                "Design the UI"
            ]
        );

        // A search opens every shelf and counts only matches.
        // Emptied, it folds.
        mark(&mut list, "a", SessionMark::Kept { at: 5 });
        rebuild(&mut list, 5);
        mark(&mut list, "a", SessionMark::Done { at: 5 });
        rebuild(&mut list, 5);
        assert_eq!(
            shown(&list),
            ["Fix boot", "~", "[Snoozed 1]", "[Settled 1]"]
        );

        list.set_query("work");
        rebuild(&mut list, 5);
        assert_eq!(shown(&list), ["[Snoozed 1]", "Old work"]);
        assert_eq!(list.shelf_fold(Part::Snoozed), Fold::Showing);
        list.set_query("DESIGN");
        rebuild(&mut list, 5);
        assert_eq!(shown(&list), ["[Settled 1]", "Design the UI"]);
        list.set_query("design ui");
        rebuild(&mut list, 5);
        assert!(list.is_empty(), "words must appear together");
        // Case beyond ASCII, as every list's search matches.
        for (haystack, needle) in [("Café crème", "CRÈME"), ("ÉTÉ", "été")] {
            assert!(
                contains_ignore_case(haystack, needle),
                "{needle:?} in {haystack:?}"
            );
        }
        assert!(!contains_ignore_case("Café", "cafés"), "past the end");
        list.set_query("atl");
        rebuild(&mut list, 5);
        assert_eq!(list.items.len(), 5, "the workspace name matches too");

        // The rail's busy count ignores the search.
        let now = TurnInstant::now();
        list.set_live(live("a", None, Activity::Working(Some(now))), 0, None, 5);
        list.set_live(live("b", None, Activity::Waiting(Some(now))), 0, None, 5);
        list.set_query("matches nothing");
        rebuild(&mut list, 5);
        assert!(list.is_empty());
        assert_eq!(
            list.busy(),
            Busy {
                waiting: 1,
                working: 1,
                failed: 0,
                done: 0,
            }
        );
    }

    /// Under a project filter, a session shows for any project it works
    /// in, a lead for those it was given and not its own folder, and the
    /// search finds it by any of their names; one in no project and given
    /// none, as a lead can be, shows under any filter.
    #[test]
    fn a_session_in_several_projects_shows_for_each() {
        let in_projects =
            |text: &str, title: &str, kind: Kind, own: usize, added: Vec<usize>| SavedSession {
                kind,
                workspace: own,
                added,
                ..saved(text, Some(title), 5)
            };
        let mut list = SessionList::default();
        list.set_saved(
            &here(),
            vec![
                in_projects("plain", "Plain", Kind::Session, 0, vec![1]),
                in_projects("given", "Given", Kind::Lead, 2, vec![1]),
                in_projects("bare", "Bare", Kind::Lead, 2, vec![]),
                in_projects("away", "Away", Kind::Lead, 2, vec![0]),
            ],
        );
        let roots = |ix: usize| match ix {
            0 => ("atlas", Path::new("/w")),
            1 => ("srv", Path::new("/srv")),
            _ => ("fix-it", Path::new("/leads/fix-it")),
        };
        let mut filter = Filter::default();
        filter.toggle_project(&Place::new(here(), "/srv"));
        list.set_filter(filter);
        list.rebuild(5, TurnInstant::now(), &HashSet::new(), named(roots));
        let shows = |list: &SessionList| {
            let mut titles: Vec<String> = shown(list)
                .into_iter()
                .filter(|item| !item.starts_with('['))
                .collect();
            titles.sort();
            titles
        };
        assert_eq!(shows(&list), ["Bare", "Given", "Plain"]);

        list.set_filter(Filter::default());
        list.set_query("srv");
        list.rebuild(5, TurnInstant::now(), &HashSet::new(), named(roots));
        assert_eq!(shows(&list), ["Given", "Plain"]);
        list.set_query("fix-it");
        list.rebuild(5, TurnInstant::now(), &HashSet::new(), named(roots));
        assert_eq!(
            shows(&list),
            Vec::<String>::new(),
            "a lead's folder is no project"
        );
    }

    /// Folded, the Sessions header counts the families under it that the
    /// filter shows and want the person, and keeps only the one on screen,
    /// apart from the leads and their fold. With no lead listed there is no
    /// header to open it from, so every session shows.
    #[test]
    fn folded_sessions_never_hide_the_open_one_or_lack_a_header() {
        let there = MachineId::remote("workstation");
        let away = SavedSession {
            id: SessionKey::new(there.clone(), crate::SessionId::from("away")),
            ..saved("away", Some("away"), 1)
        };
        let lead = SavedSession {
            kind: Kind::Lead,
            ..saved("lead", Some("lead"), 5)
        };
        let child = SavedSession {
            parent: Some(id("quiet")),
            ..saved("child", Some("child"), 2)
        };
        let mut list = SessionList::default();
        list.set_saved(
            &here(),
            vec![
                lead,
                saved("asks", Some("asks"), 4),
                saved("ended", Some("ended"), 3),
                saved("quiet", Some("quiet"), 2),
                child,
            ],
        );
        list.set_saved(&there, vec![away]);
        list.set_last_turns(&here(), ended(&["ended"]));
        let asking = job("asks", JobActivity::Waiting, None);
        list.set_jobs(&here(), vec![asking], TurnInstant::now(), 10);
        list.toggle_section(Section::Sessions);
        rebuild(&mut list, 10);
        let above = ["[Leads]", "lead"];
        let folded = "[Sessions › 4, 1 waiting, 1 done]";
        assert_eq!(shown(&list), [&above[..], &[folded]].concat());

        list.set_on_screen(Some(&id("child")));
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), [&above[..], &[folded, "quiet"]].concat());
        list.set_on_screen(None);

        let mut filter = Filter::default();
        filter.toggle_machine(&there);
        list.set_filter(filter);
        list.set_last_turns(&here(), ended(&[]));
        rebuild(&mut list, 10);
        // A filter lists a family's sessions apart, the child too.
        let folded = "[Sessions › 4, 1 waiting, 0 done]";
        assert_eq!(shown(&list), [&above[..], &[folded]].concat());

        let mut filter = Filter::default();
        filter.toggle_machine(&here());
        list.set_filter(filter);
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), ["away"]);
    }

    /// A subagent's session a client prompted is under the session that ran
    /// it, and a search finds it. It stands by itself without that session,
    /// where one at rest hides, and opens so. The saved list never has it,
    /// so it is no reason to read that again.
    #[test]
    fn a_subagents_own_turn_is_never_out_of_reach() {
        let at_rest = Child::subagent("explorer");
        let mut own_turn = at_rest.clone();
        own_turn.own_turn = true;
        let cases = [
            // Whether its parent is known, and listed; then what shows
            // first, what a search finds, and what it opens under.
            (&own_turn, true, true, "top", "job sub", Some("top")),
            (&own_turn, true, false, "job sub", "job sub", None),
            (&own_turn, false, true, "job sub", "job sub", None),
            (&at_rest, true, true, "top", "", Some("top")),
            (&at_rest, true, false, "", "", Some("top")),
        ];
        for (child, known, listed, first, found, under) in cases {
            let own = child.runs_own_turn();
            let case = format!("own turn {own}, parent known {known}, listed {listed}");
            let mut list = SessionList::default();
            let top = listed.then(|| saved("top", Some("top"), 5));
            list.set_saved(&here(), top.into_iter().collect());
            list.set_children(&here(), HashMap::from([(id("sub"), child.clone())]));
            let asks = JobSession {
                parent: known.then(|| id("top")),
                ..job("sub", JobActivity::Waiting, None)
            };
            list.set_jobs(&here(), vec![asks], TurnInstant::now(), 10);
            rebuild(&mut list, 10);
            assert_eq!(shown(&list).first().map_or("", |row| row), first, "{case}");
            assert!(list.missing(&here()).is_empty(), "{case}");
            let row = list.row(&id("sub")).expect(&case);
            assert_eq!(row.is_delegated(), known, "{case}");
            assert_eq!(row.subagent_of(), under.map(id).as_ref(), "{case}");
            list.set_query("job sub");
            rebuild(&mut list, 10);
            assert_eq!(shown(&list).join(" "), found, "{case}");
        }
    }

    /// Two machines' sessions list together, newest first, whatever order
    /// their daemons answer in, even with the same session IDs; a filter
    /// hides a machine or keeps to chosen projects.
    #[test]
    fn machines_list_together_by_recency_and_filter_apart() {
        let there = MachineId::remote("workstation");
        let theirs = |text: &str, updated| SavedSession {
            id: SessionKey::new(there.clone(), crate::SessionId::from(text)),
            cwd: PathBuf::from("/srv"),
            title: Some(Arc::from(format!("there {text}"))),
            updated,
            mark: None,
            place: None,
            workspace: 1,
            added: Vec::new(),
            parent: None,
            parent_address: None,
            started_by: None,
            kind: Kind::Session,
            runtime: None,
            agent: None,
        };
        let mut list = SessionList::default();
        let ours = || vec![saved("a", Some("here a"), 3), saved("b", Some("here b"), 1)];
        list.set_saved(&here(), ours());
        list.set_saved(&there, vec![theirs("a", 2)]);
        let roots = |ix: usize| match ix {
            0 => ("atlas", Path::new("/w")),
            _ => ("srv", Path::new("/srv")),
        };
        list.rebuild(4, TurnInstant::now(), &HashSet::new(), named(roots));
        assert_eq!(shown(&list), ["here a", "there a", "here b"]);

        // Unchanged answers mustn't move tied sessions under the pointer.
        let tied = || vec![theirs("b", 3), theirs("a", 3)];
        for (machine, sessions) in [(&there, tied()), (&here(), ours()), (&there, tied())] {
            list.set_saved(machine, sessions);
            list.rebuild(4, TurnInstant::now(), &HashSet::new(), named(roots));
            assert_eq!(shown(&list), ["here a", "there b", "there a", "here b"]);
        }

        // A newer answer from one machine replaces only its rows.
        list.set_saved(&there, vec![theirs("a", 5)]);
        list.rebuild(6, TurnInstant::now(), &HashSet::new(), named(roots));
        assert_eq!(shown(&list), ["there a", "here a", "here b"]);

        let mut filter = Filter::default();
        filter.toggle_machine(&there);
        list.set_filter(filter.clone());
        list.rebuild(6, TurnInstant::now(), &HashSet::new(), named(roots));
        assert_eq!(shown(&list), ["here a", "here b"]);

        filter.toggle_machine(&there);
        filter.toggle_project(&Place::new(there.clone(), "/srv"));
        list.set_filter(filter.clone());
        list.rebuild(6, TurnInstant::now(), &HashSet::new(), named(roots));
        assert_eq!(shown(&list), ["there a"]);

        // What the menu no longer offers stops filtering, so nothing stays
        // hidden with no item left to undo it.
        let srv = Place::new(there.clone(), "/srv");
        assert!(!filter.keep_projects(|root| *root == srv));
        assert!(
            filter.keep_projects(|_| false),
            "the chosen project was removed"
        );
        assert!(filter.is_empty());
        filter.toggle_machine(&there);
        filter.toggle_project(&Place::new(there.clone(), "/srv"));
        assert!(filter.forget_machine(&there));
        assert!(filter.is_empty(), "the removed machine's project went too");
    }
}
