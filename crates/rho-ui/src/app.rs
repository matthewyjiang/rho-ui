//! The root view: owns a connection to each machine's daemon, their event
//! pumps, and the open sessions. Everything a daemon pushes enters here and
//! is routed to the [`SessionView`] of its session. The open sessions
//! include subagents' sessions opened from their parent, which the sidebar
//! does not list: they show nested under the parent, and go when it goes.
//! It also keeps the drafts of new sessions the user left with a message,
//! which the sidebar lists until they are sent or discarded.
//!
//! An open session keeps its view while its machine's connection comes and
//! goes: when the daemon stops sending its events, or the machine connects
//! again, the app follows it again on the same view, from where its events
//! left off ([`RhoApp::reattach`]). rho-ui connects again by itself only
//! when it expects the daemon back. A daemon from rho 3.8 on says how it
//! ends before it closes the connection ([`DaemonEvent::Stopping`]): after
//! a restart or an upgrade rho-ui connects again without starting one,
//! after a replacement it waits [`REPLACE_WAIT`] for the replacement
//! first, and a stop, or a close without a word, as from a crash, waits
//! for the user. An earlier daemon says nothing, so rho-ui expects a
//! restart only when a followed session heard of one, an upgrade waits,
//! or rho-ui is updating rho there (see [`RhoApp::expect_restart`]), and
//! otherwise waits for the user's Reconnect.
//!
//! A link over the network that stalls or drops by itself is dialed again,
//! and so is a machine the network kept rho-ui from reaching to begin with,
//! with no Reconnect (see [`link`]).
//!
//! The view stays, too, while the session is off screen with nothing under
//! way and the app stops following it, so the daemon can unload it; showing
//! it follows it again ([`RhoApp::sync_following`]).
//!
//! The sidebar, the session view and the right panel are drawn as cached
//! views: each redraws only when it changes, so a hover in one never
//! rebuilds the others.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use web_time::Instant;

use futures::{channel::oneshot, future::RemoteHandle};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyContent},
    h_flex,
    input::Search,
    ActiveTheme as _, IconName, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, prelude::FluentBuilder as _, rems, AnyElement, App, AppContext as _, AsyncWindowContext,
    Context, Div, DragMoveEvent, Entity, EntityId, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StyleRefinement, Styled as _,
    Subscription, Task, WeakEntity, Window, WindowVisibility,
};
use rho_ui_core::{
    server, session_list, Attached, BotState, Child, Circumstances, ConnectionFailure, Daemon,
    DaemonEnding, DaemonError, DaemonEvent, DaemonEvents, DaemonIdentity, DaemonStatus,
    DaemonTarget, Detached, Job, Jobs, Kind, PendingUpgrade, Prompt, Runs, Runtime, ServiceState,
    Session, SessionId, SessionListing, Start, DAEMON_RESTART_TIMEOUT, LEAD_AGENT,
    RESTART_DEADLINE,
};

mod attention;
mod back;
mod channel_model;
mod commands;
mod daemon_control;
pub(crate) use daemon_control::restart_consequence;
mod discarded;
pub(crate) mod export;
mod jobs;
mod limits;
mod link;
#[cfg(test)]
pub(crate) use link::SERVICE_WAIT;
mod links;
#[cfg(test)]
pub(crate) use links::LINKS_POLL;
mod opening;
mod over;
mod page;
pub(crate) use channel_model::{ChannelSessions, Followed};
pub(crate) use page::Kept;
pub(crate) use page::Tab;
mod relist;
mod restore;
mod server_notice;
mod side_chat;
mod unsaved;
mod unsent;
pub(crate) mod views;

use attention::Attention;
use relist::{relist_after, rest_after, Missing};
#[cfg(test)]
pub(crate) use relist::{RELIST, REREAD};

use self::link::Redialing;
use crate::machines::{token::GoneBy, RemoteMachine};
use crate::{
    app_update::AppUpdate,
    attention::Notifier,
    auths::Auths,
    bot::{BotKey, Bots},
    cloning,
    composer::ComposerState,
    configured::Configured,
    copy_image,
    draft::{self, Continued, DraftEvent, DraftSettings, DraftView, OpenFailed, SavedDraft},
    failure,
    forge::Forges,
    kinetic::Kinetic,
    machines::{
        local_label, DaemonAction, Fit, JoinToast, KnownDaemons, Listing, Machine, MachineId,
        MachineStatus, Machines, Place, ServerName, Serves, SessionKey, Targets,
    },
    missing_hooks::{self, OpenHooksFile},
    motion::{self, Anchor, Pace},
    no_project::Root,
    onboarding::{self, Onboarding, OnboardingEvent, SetupAgents, Stuck},
    project_picker::Pick,
    projects::Projects,
    pull_requests::{Focus, PullRequests},
    rho_install::{Installs, InstallsEvent},
    rho_settings::RhoSettings,
    right_panel::{
        OpenPanel, OpenSurface, PanelLayout, PanelRequest, ResizeRightPanel, RightPanel, Surface,
        TerminalShortcut, MIN_PANE_REMS,
    },
    session_list::{BotSeat, DraftRow, LiveSession},
    session_search::{self, OpenHit},
    session_view::{under_live, By, Initial, Link, SessionEvent, SessionView},
    settings::{Appearance, Settings},
    settings_sync::SettingsSync,
    settings_view::{self, AddForge},
    shared_setup::SharedSetup,
    sidebar::{
        Extent, Marking, ResizeSidebar, Retry, SidebarEvent, SidebarModels, SidebarState,
        SidebarView, Sight,
    },
    title_bar::top_row_height,
    transcript::Beside,
    triggers::Triggers,
    unsaved_files::UnsavedFiles,
    unsent::DraftId,
    updates::{AppUpdates, Updates},
    window_chrome,
    window_fit::{self, Push, Room},
    workspaces::{self, WorkspaceRef, Workspaces},
    worktrees::Worktrees,
    FindInTranscript, NewSession, NextNeedsYou, NextTurn, OpenSettings, PreviousTurn, SaveFile,
    SearchSessions, ShowProject, ToggleRightPanel, ToggleSidebar,
};

/// How often to ask a daemon for the upgrade it waits to run when its jobs
/// stay the same. `rho/daemon/status` reads the daemon's settings and its
/// credential store each time, a D-Bus call on Linux, so it isn't asked
/// with every job listing. An upgrade appears when rho is replaced, which
/// rho-ui hears of or asks after at once when it updates rho itself; one
/// replaced from a terminal shows within this.
pub(crate) const UPGRADE_POLL: Duration = Duration::from_secs(30);

/// How long after an update a daemon's status surely names the upgrade it
/// waits to run: rho looks at its program once a second
/// (`UPGRADE_CHECK_INTERVAL` in its `daemon_host/upgrade.rs`), and runs the
/// new one for its version.
const UPGRADE_NOTICED: Duration = Duration::from_secs(2);

/// How long rho-ui waits between its tries to reach a daemon it expects
/// back from a restart, until [`RESTART_DEADLINE`]. On Unix a connection made
/// while the daemon restarts waits in its socket's backlog, so the first
/// try usually lands; the retries are for a daemon that isn't listening
/// yet, as on Windows or over ssh. Below the slowest restart rho measured
/// with no session open (306 ms), so one lands soon after it's back.
pub(crate) const RESTART_RETRY: Duration = Duration::from_millis(250);

/// How long rho-ui waits before it reads a session list the daemon refused
/// once more: as long as a refused job list waits. It needn't outlast a
/// locked database itself, as rho waits up to 5 s for the lock at each read
/// (`BUSY_TIMEOUT` in rho's `crates/rho/src/sqlite_support.rs`).
const SESSIONS_RETRY: Duration = rho_ui_core::JobFeed::POLL;

/// How long rho-ui connects again, without starting a daemon, to one that
/// another client replaces ([`DaemonEnding::Replace`]) before it starts
/// one itself: rho's bound for a replacement to answer, which its protocol
/// docs name for this wait. A daemon that ended some way
/// this rho-ui doesn't know is waited for as long, then taken as stopped.
pub(crate) const REPLACE_WAIT: Duration = DAEMON_RESTART_TIMEOUT;

/// Why a direct connection to a daemon that says how it ends closed
/// without a word: as when it crashes, or something killed it.
pub(crate) const EXITED: &str = "Rho exited unexpectedly";

/// Why a pin, which moves a session, a move or another mark failed.
pub(crate) const CANT_MOVE: &str = "Couldn't move the session";

/// How the app reaches a remote machine.
pub(crate) type RemoteTargets = Rc<dyn Fn(&RemoteMachine) -> Targets>;

/// Add machine probes the same target that the saved entry would use.
pub(crate) struct ProbeRemote(pub(crate) RemoteTargets);

impl gpui_kit::Global for ProbeRemote {}

/// Where new sessions start on this machine when nothing on screen says.
/// Resumed sessions keep their own directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LaunchDir {
    /// `rho-ui DIR`: DIR, which New session makes the first project when
    /// there is none yet ([`RhoApp::first_project`]).
    #[cfg_attr(
        target_family = "wasm",
        expect(dead_code, reason = "a browser has no command line to name DIR")
    )]
    Given(PathBuf),
    /// No DIR: the folder rho-ui was launched from, or `None` for this
    /// machine's home, as in a browser, and on the desktop when the app was
    /// opened from it (`default_workspace` in `main.rs`). With no project
    /// yet, new sessions start in no project instead.
    Default(Option<PathBuf>),
}

/// What the command line asked for.
pub(crate) struct LaunchConfig {
    /// No arguments, not even an explicit `--rho`.
    pub(crate) plain: bool,
    /// The tab a page is in, with its own state database ([`RhoApp::own`]);
    /// `None` on the desktop.
    pub(crate) tab: Option<Tab>,
    pub(crate) dir: LaunchDir,
    /// How to reach this machine's daemon and rho.
    pub(crate) local: Targets,
    /// The connect to `local`'s daemon, where it began before the app did, as
    /// a page's does. The first dial takes it.
    pub(crate) connecting: Option<RemoteHandle<link::Connected>>,
    /// How to reach a remote machine's: [`RemoteMachine::targets`],
    /// except in tests, which reach fake daemons, and in a browser, which
    /// reaches it through the server ([`RemoteMachine::server_targets`]).
    pub(crate) remote: RemoteTargets,
    /// Where the bridge machines' tokens are kept: the OS keychain, except
    /// in tests.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) keychain: rho_ui_core::Keychain,
    /// Where notifications go: the desktop's, except in tests.
    pub(crate) notifier: Notifier,
}

impl LaunchConfig {
    /// Every machine the settings ask for, this one first.
    fn machines(&self, cx: &App) -> Vec<Machine> {
        let settings = cx.global::<Settings>();
        let local = Machine {
            id: MachineId::local(),
            label: local_label(cx),
            icon: settings.icon(&MachineId::local()),
            target: self.local.daemon.clone(),
            rho: self.local.rho.clone(),
            clone_folder: settings.local_clone_folder.clone().into(),
        };
        let remote = settings.machines.iter().map(|remote| {
            let Targets { daemon, rho } = (self.remote)(remote);
            Machine {
                id: remote.id(),
                label: remote.shown_label().into(),
                icon: settings.icon(&remote.id()),
                target: daemon,
                rho,
                clone_folder: remote.clone_folder.clone().into(),
            }
        });
        std::iter::once(local).chain(remote).collect()
    }
}

/// The connection to one machine's daemon. How it is doing, as the views
/// show it, is in [`Machines`].
struct Connection {
    machine: MachineId,
    /// While connected.
    daemon: Option<Daemon>,
    /// Which connection this is, out of every one this run made. Replies
    /// to requests made on an earlier one belong to sessions that are no
    /// longer open, and are dropped.
    epoch: u64,
    /// How rho-ui expects the connection to end.
    ending: Ending,
    /// A terminal event ends exports immediately. A planned upgrade alone
    /// can set `ending` to Restart while the connection is still usable.
    export_ended: bool,
    /// While rho-ui connects again to a daemon it expects back. Outlives
    /// [`RhoApp::connect`]; a connection clears it.
    awaited: Option<Awaited>,
    /// rho-ui restarted a daemon that refused it for its older protocol;
    /// a refusal on the connection after says the Rho installed there is
    /// older too. Outlives [`RhoApp::connect`], which that restart calls.
    restarted_older: bool,
    /// Connects to the daemon, then pumps its events. Dropping or replacing
    /// it stops both.
    task: Task<()>,
    /// Dials the machine again while its link stalled or dropped, or while
    /// rho-ui can't reach it and goes on trying, for the connection that
    /// gets through to take over ([`link`]).
    redial: Option<Redialing>,
    /// Follows the daemon's jobs while connected; see [`jobs`].
    jobs_task: Task<()>,
    /// Reads what the daemon says of the machines linked with it while
    /// connected; see [`links`].
    links_task: Task<()>,
    /// The jobs as last listed, to tell when they change; `None` until
    /// the connection's first listing, which always reaches the sidebar.
    jobs: Option<Vec<Job>>,
    /// What its child sessions are to their parents, as last listed.
    children: HashMap<SessionId, Child>,
    /// The runs each session started, as last listed, for a view that opens
    /// before the next listing.
    runs: Runs,
    /// Reads the saved sessions; see [`RhoApp::refresh_sessions`].
    sessions_task: Task<()>,
    /// Where that read stands.
    sessions_read: SessionsRead,
    /// Until when only what the user does has them read again
    /// ([`rest_after`]).
    rests_until: Option<Instant>,
    /// What the last read lacked.
    missed: Missing,
    /// Reads them again a little later, as the daemon said they changed;
    /// `None` once a read has begun since ([`RhoApp::sessions_changed`]).
    reread: Option<Task<()>>,
    /// The sessions the user renamed or marked since that read's list was
    /// asked for, which it may show as they were.
    changed: HashSet<SessionKey>,
    /// Those deleted since, which it may still have.
    deleted: HashSet<SessionKey>,
    /// How many renames and marks made here its daemon hasn't answered.
    /// The sidebar shows them already, and a list asked for meanwhile may
    /// not: none is until the last is answered.
    saving: usize,
    /// Ends once the daemon answered the last marks made here, for the next
    /// to follow them: the daemon runs what it is asked at once in any
    /// order.
    marked: Option<oneshot::Receiver<()>>,
    /// The sessions a draft's first message starts in a new worktree or
    /// folder, held from their attach until a view takes them or they are
    /// let go, so the replay that may come first reaches them (see
    /// [`RhoApp::start_in`]).
    starting: Vec<Session>,
}

/// Where a connection's read of its saved sessions stands. The daemon pages
/// them, so with many saved, or over a slow link, a read outlasts the time
/// between two changes of its jobs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SessionsRead {
    /// None is under way.
    #[default]
    Idle,
    /// One is under way.
    Reading,
    /// One is under way, and the daemon said since it began that sessions
    /// changed: another follows it, after a rest.
    Stale,
    /// One is under way, and sessions changed since it began: another
    /// follows it at once.
    Outdated,
}

/// How rho-ui expects a machine's connection to end, which decides what its
/// end does ([`RhoApp::disconnected`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Ending {
    /// Nothing said it would: from a daemon that says how it ends, a crash;
    /// from an earlier one, a failure, unless rho-ui is updating rho there
    /// ([`Installs::updating`]).
    #[default]
    Unexpected,
    /// The daemon may restart in place: it said it restarts or upgrades,
    /// the user asked it to, or it waits to upgrade. Answered by connecting
    /// again.
    Restart,
    /// Another client has another daemon take its place: answered by
    /// connecting again, starting one only after [`REPLACE_WAIT`].
    Replace,
    /// It ended some way this rho-ui doesn't know, which something may
    /// follow: answered by connecting again for [`REPLACE_WAIT`], never
    /// starting one, then taken as stopped.
    Unknown,
    /// The daemon stopped, as the user asked here or it said: no failure,
    /// and nothing connects again until the user asks, or Rho's service
    /// there has started it.
    Stop,
}

/// A daemon rho-ui connects to again by itself, after it ended
/// ([`RhoApp::disconnected`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Awaited {
    /// Until when it tries.
    until: Instant,
    /// Whether a try may start the daemon: not while one it said restarts
    /// or another client replaces may answer yet.
    start: Start,
    /// What follows once nothing answered by then.
    then: Unanswered,
}

/// What follows when an [`Awaited`] daemon didn't answer in time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unanswered {
    /// It says it didn't come back ([`MachineStatus::NotBack`]).
    NotBack,
    /// One more try, which may start it.
    Start,
    /// It's taken as stopped ([`MachineStatus::Stopped`]).
    Stopped,
}

/// What follows a machine's connection closing ([`after_close`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AfterClose {
    /// Connect again for `wait`, as [`Awaited`] says.
    Await {
        wait: Duration,
        start: Start,
        then: Unanswered,
    },
    /// The link dropped: dial again ([`RhoApp::link_dropped`]).
    Redial,
    /// The daemon exited without a word: [`EXITED`], with Reconnect.
    Exited,
    /// The connection closed, with Reconnect, or Start if it stopped.
    Closed,
}

/// How a machine's connection closed, which decides what follows
/// ([`after_close`]).
#[derive(Clone, Copy, Debug)]
struct Closing {
    /// How rho-ui expected it to.
    ending: Ending,
    /// Whether the daemon says how it ends
    /// ([`rho_ui_core::DaemonInfo::says_how_it_ends`]).
    says: bool,
    /// Whether rho-ui is updating rho there ([`Installs::updating`]).
    updating: bool,
    /// What the connection went over.
    route: Route,
}

/// What a machine's connection goes over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    /// This machine's own socket or pipe
    /// ([`rho_ui_core::DaemonTarget::is_direct`]).
    Direct,
    /// An ssh link, or the WebSocket of a bridge or `rho-ui serve`, which
    /// drops by itself, as when a laptop sleeps or a plane's wifi goes.
    Network,
}

/// What follows a connection `closing`. Never starts a daemon that may be
/// coming back, or that the user stopped.
fn after_close(closing: Closing) -> AfterClose {
    let Closing {
        ending,
        says,
        updating,
        route,
    } = closing;
    let wait = |wait, start, then| AfterClose::Await { wait, start, then };
    let earlier = if says { Start::Never } else { Start::IfNone };
    match ending {
        // An earlier daemon's restart starts one, as its socket may be
        // gone: rho-ui updating rho with mise has the next client start
        // the new program.
        Ending::Restart => wait(RESTART_DEADLINE, earlier, Unanswered::NotBack),
        Ending::Replace => wait(REPLACE_WAIT, Start::Never, Unanswered::Start),
        Ending::Unknown => wait(REPLACE_WAIT, Start::Never, Unanswered::Stopped),
        Ending::Unexpected if !says && updating => {
            wait(RESTART_DEADLINE, Start::IfNone, Unanswered::NotBack)
        }
        Ending::Unexpected if route == Route::Network => AfterClose::Redial,
        Ending::Unexpected if says => AfterClose::Exited,
        Ending::Unexpected | Ending::Stop => AfterClose::Closed,
    }
}

/// Why `daemon`'s connection, which ended, did, if rho-ui ended it for
/// something in it that rho-ui can't read, as a newer Rho may send: a
/// request on it fails at once with why.
fn unread(daemon: &Daemon) -> Option<DaemonError> {
    match futures::FutureExt::now_or_never(daemon.status()) {
        Some(Err(error @ DaemonError::Unreachable(_))) => Some(error),
        _ => None,
    }
}

impl Connection {
    fn new(machine: MachineId) -> Self {
        Self {
            machine,
            daemon: None,
            epoch: 0,
            ending: Ending::Unexpected,
            export_ended: false,
            awaited: None,
            restarted_older: false,
            task: Task::ready(()),
            redial: None,
            jobs_task: Task::ready(()),
            links_task: Task::ready(()),
            jobs: None,
            children: HashMap::new(),
            runs: Runs::default(),
            sessions_task: Task::ready(()),
            sessions_read: SessionsRead::Idle,
            rests_until: None,
            missed: Missing::default(),
            reread: None,
            changed: HashSet::new(),
            deleted: HashSet::new(),
            saving: 0,
            marked: None,
            starting: Vec::new(),
        }
    }

    /// Session `id` in [`Self::starting`], if held there.
    fn starting_mut(&mut self, id: &SessionId) -> Option<&mut Session> {
        self.starting.iter_mut().find(|held| held.id() == id)
    }

    /// Takes session `id` from [`Self::starting`], if held there.
    fn take_starting(&mut self, id: &SessionId) -> Option<Session> {
        let at = self.starting.iter().position(|held| held.id() == id)?;
        Some(self.starting.swap_remove(at))
    }
}

/// The event pump of `machine`'s connection `epoch`: every push from its
/// daemon is routed from here, until the connection ends.
async fn pump(
    this: &WeakEntity<RhoApp>,
    machine: &MachineId,
    epoch: u64,
    mut events: DaemonEvents,
    cx: &mut AsyncWindowContext,
) {
    while let Some(event) = events.recv().await {
        let routed = this.update_in(cx, |this, window, cx| match event {
            // Of this connection's link, which another may have replaced.
            DaemonEvent::Stalled { quiet } => this.stalled(machine, epoch, quiet, window, cx),
            DaemonEvent::Flowing => this.flowing(machine, epoch, window, cx),
            event => this.route_event(machine, event, window, cx),
        });
        if routed.is_err() {
            return;
        }
    }
    let _ = this.update_in(cx, |this, window, cx| {
        this.disconnected(machine, epoch, window, cx);
    });
}

/// What the main pane shows.
enum Pane {
    Empty,
    /// One of [`RhoApp::drafts`].
    Draft(Entity<DraftView>),
    /// One of [`RhoApp::sessions`].
    Session(Entity<SessionView>),
}

/// A new session before its first message, with the subscriptions that
/// answer its requests and keep its sidebar row in step.
struct OpenDraft {
    /// Names it across runs.
    id: DraftId,
    view: Entity<DraftView>,
    standing: Standing,
    _subscriptions: [Subscription; 2],
}

/// What becomes of a draft off screen.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// It hasn't been left yet, and goes once it is, if empty.
    New,
    /// The user left it with a message, so the sidebar lists it.
    Listed,
    /// The user discarded it, and may still undo that ([`discarded`]). It
    /// follows its session and its machine's connection meanwhile, so it
    /// comes back as it was.
    Discarded,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Selection {
    /// Takes part in it, which loads it in the daemon.
    Join,
    /// Joins it unasked, as its page reloaded: see
    /// [`RhoApp::reopen_unlisted`].
    Rejoin,
    /// Shows its history, and starts nothing.
    Replay,
    /// Joins it off screen, where it stays ([`channel_model`]).
    Unseen,
}

/// A session the user opened in this run, with the subscription that keeps
/// the sidebar in step with it.
struct OpenSession {
    id: SessionKey,
    /// Only this attempt can finish following this particular view. A lag
    /// notification can cause a second observe within one connection.
    follow: Rc<()>,
    /// A pending deletion outlives even a concurrent follow attempt.
    deletion: Rc<()>,
    /// A restored conversation stays on the same daemon even after the
    /// user joins: a lost prompt acknowledgement can lead to a retry.
    restored_from: Option<rho_ui_core::DaemonId>,
    /// The draft it started from, which its first message is kept as until
    /// the daemon takes it: a session without one isn't saved.
    draft: Option<(DraftId, SavedDraft)>,
    view: Entity<SessionView>,
    /// The detach of a session the app let go (see
    /// [`RhoApp::sync_following`]). Following it again waits for it, so the
    /// daemon can't take the attach first and then end it.
    let_go: Option<Task<()>>,
    /// Rho wouldn't open it again off screen ([`RhoApp::put_off`]), so it was
    /// let go though it may have work to carry on.
    put_off: bool,
    /// Followed off screen too while anything holds this
    /// ([`channel_model::Followed`]).
    kept: std::rc::Weak<()>,
    /// Higher the later it was last shown ([`RhoApp::drop_views`]).
    last_shown: u64,
    _subscriptions: [Subscription; 2],
}

struct FollowAttempt {
    id: SessionKey,
    epoch: u64,
    /// The app opened it by itself ([`Selection::Rejoin`]).
    unasked: bool,
    /// It follows the session off screen, where nobody sees its notices.
    unattended: bool,
    token: Rc<()>,
}

impl OpenSession {
    fn accepts(&self, daemon: &Daemon) -> bool {
        self.restored_from
            .as_ref()
            .is_none_or(|saved| daemon.info().identity().is_some_and(|now| &now.id == saved))
    }
}

/// A bot's session that is still to open.
struct OpeningBot {
    _task: Task<()>,
    /// The custom panel that asked for it, to come along.
    panel: Option<String>,
}

pub(crate) struct RhoApp {
    launch: LaunchConfig,
    /// What only this rho-ui takes up again: the messages not sent, and
    /// what was on screen. The desktop's state database, or a page's own,
    /// as the one it shares is the desktop's and other tabs' too.
    own: crate::store::StateDb,
    /// A page's part in its server's update; `None` on the desktop.
    page: Option<page::Page>,
    /// The page's last export, to say whether it goes on.
    export: Option<WeakEntity<export::Export>>,
    restore: restore::Waits,
    /// The machines the settings ask for, shared with the views that label
    /// things with them.
    machines: Entity<Machines>,
    /// One per machine, in the machines' order.
    connections: Vec<Connection>,
    /// rho's own settings on each connected machine, for Settings.
    rho_settings: Entity<RhoSettings>,
    /// Why rho-ui's settings aren't saved, as last told the user.
    told_unsaved: Option<SharedString>,
    /// The auth profiles of each connected machine, for Settings and the
    /// sessions that need a sign-in.
    auths: Entity<Auths>,
    /// The session worktrees of each connected machine, for Settings.
    worktrees: Entity<Worktrees>,
    /// Each connected machine's triggers, for the sessions they run in and
    /// Settings.
    triggers: Entity<Triggers>,
    /// Each connected machine's bot, for Settings and the sessions that
    /// answer in its channels.
    bots: Entity<Bots>,
    /// Asks a daemon for the last bot session clicked, to open it, unless
    /// the user opens something else first.
    opening_bot: Option<OpeningBot>,
    option_reads: channel_model::OptionReads,
    /// The MCP servers and hooks each connected machine's rho
    /// configures, for Settings.
    configured: Entity<Configured>,
    /// Each machine's rho, apart from its daemon: installing and updating.
    installs: Entity<Installs>,
    /// The first-run setup of each machine whose rho has no model yet.
    onboarding: Entity<Onboarding>,
    /// rho-ui's and every Rho's updates, which the footer and About offer.
    updates: Entity<Updates>,
    /// Each machine's forges, for Settings and pull requests.
    forges: Entity<Forges>,
    /// The pull requests the right panel shows, and the sidebar and the
    /// title bar mark.
    prs: Entity<PullRequests>,
    /// The epoch the next connection gets; see [`Connection::epoch`].
    next_epoch: u64,
    workspaces: Entity<Workspaces>,
    /// The projects a new session can start in.
    projects: Entity<Projects>,
    /// Where the last new session started, for the next one.
    last_project: Option<Place>,
    sidebar: Entity<SidebarView>,
    /// The panel at the right, laid out while [`PanelLayout`].
    panel: Entity<RightPanel>,
    /// How wide the window's row was at the last frame, in rems: narrower
    /// now, as a smaller window or a larger UI scale makes it, it lets go of
    /// the sides the user held open ([`window_fit`]).
    row: Option<f32>,
    /// Sessions opened in this run, with the subagents' opened under them.
    /// Those shown last keep their view, so switching back to one shows it
    /// at once ([`views`]); its deletion, a reread, or the end of its
    /// connection drops it too. Once one is off screen with nothing under
    /// way, the app stops following it in its daemon (see
    /// [`Self::sync_following`]). Lookups by ID scan: the list grows only
    /// as the user opens sessions by hand.
    sessions: Vec<OpenSession>,
    views: views::Views,
    /// The draft on screen, if any, those left with a message, the one
    /// left last at the end, and those whose discard can be undone. An
    /// empty draft goes once it is left.
    drafts: Vec<OpenDraft>,
    /// What is typed in the drafts and sessions, kept across runs.
    unsent: unsent::Saving,
    unsaved_files: Entity<UnsavedFiles>,
    pane: Pane,
    limits: Option<limits::Limits>,
    /// A Restart or Stop waits for the daemon's status before it asks;
    /// another click meanwhile is ignored, so it never asks twice.
    asking: bool,
    /// Smooth wheel scrolling and touchpad flings for the whole window.
    kinetic: Rc<Kinetic>,
    /// The count in the title, and the notifications of sessions that
    /// want the user while the window is in the background.
    attention: Attention,
    /// Whether the window can be seen ([`Self::set_visibility`]).
    visibility: WindowVisibility,
    focus_handle: FocusHandle,
    /// The keyboard's place in the side over the page; see [`over`].
    over_focus: FocusHandle,
    _subscriptions: [Subscription; 6],
    _onboarding: [Subscription; 2],
    _window: [Subscription; 8],
}

/// Acts on what `machines` asks of a daemon, returning that subscription
/// to keep, and shows what each join round does, for as long as the app
/// lives.
fn follow_machines(
    machines: &Entity<Machines>,
    window: &mut Window,
    cx: &mut Context<'_, RhoApp>,
) -> Subscription {
    cx.subscribe_in(machines, window, |_, _, toast: &JoinToast, window, cx| {
        toast.tell(window, cx);
    })
    .detach();
    // The empty pane says how this machine's connection is doing.
    cx.observe(machines, |app, _, cx| {
        if matches!(app.pane, Pane::Empty) {
            cx.notify();
        }
    })
    .detach();
    cx.subscribe_in(
        machines,
        window,
        |this, _, action: &DaemonAction, window, cx| this.daemon_action(action, window, cx),
    )
}

impl RhoApp {
    /// `sidebar` holds what the sidebar remembers, and `projects` the
    /// user's projects; see [`SidebarState::load`] and [`Projects::load`].
    /// The machines come from the [`Settings`], and follow them as they
    /// change.
    pub(crate) fn new(
        launch: LaunchConfig,
        sidebar: SidebarState,
        projects: Projects,
        db: &crate::store::StateDb,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        Self::share_launch(&launch, cx);
        let workspaces = cx.new(Workspaces::new);
        let projects = cx.new(|_| projects);
        // Empty until `sync_machines` connects to each.
        let machines = cx.new(|_| Machines::default());
        let installs = cx.new(|_| Installs::new(machines.clone()));
        let (app_update, updates) = Self::follow_updates(&launch, &installs, &machines, cx);
        let (rho_settings, settings_subscription) = Self::follow_rho_settings(window, cx);
        let forges = cx.new(|cx| Forges::new(workspaces.clone(), rho_settings.clone(), cx));
        let prs = cx.new(|cx| PullRequests::new(forges.clone(), workspaces.clone(), cx));
        let own = launch.tab.as_ref().map_or(db.clone(), |tab| tab.db.clone());
        let unsaved_files =
            cx.new(|cx| UnsavedFiles::load(own.clone(), &workspaces, &app_update, cx));
        let bots = cx.new(|_| Bots::new(db.clone()));
        let sidebar = cx.new(|cx| {
            let models = SidebarModels {
                workspaces: workspaces.clone(),
                machines: machines.clone(),
                installs: installs.clone(),
                updates: updates.clone(),
                projects: projects.clone(),
                prs: prs.clone(),
                bots: bots.clone(),
                unsaved_files: unsaved_files.clone(),
            };
            SidebarView::new(models, sidebar, window, cx)
        });
        let [sidebar_subscription, attention_subscription] =
            Self::follow_sidebar(&sidebar, window, cx);
        let installs_subscription = Self::follow_installs(&installs, window, cx);
        let machines_subscription = follow_machines(&machines, window, cx);
        let auths = cx.new(Auths::new);
        crate::machines::Setups::start_with_app(&machines, &rho_settings, &auths, db, cx);
        let (onboarding, onboarding_subscriptions) =
            Self::follow_onboarding(&rho_settings, &auths, &installs, &machines, window, cx);
        let notifier = launch.notifier.clone();
        let (spaces, unsaved) = (workspaces.clone(), unsaved_files.clone());
        let panel = cx.new(|cx| {
            let (prs, sidebar, own) = (prs.clone(), sidebar.clone(), own.clone());
            RightPanel::new(spaces, unsaved, prs, sidebar, rho_settings.clone(), own, cx)
        });
        let panel_subscription = cx.observe_in(&panel, window, |this, _, window, cx| {
            this.resume_side_chat(window, cx);
        });
        let mut app = Self {
            page: (launch.tab.clone()).map(|tab| page::Page::new(tab, app_update.clone())),
            launch,
            own,
            export: None,
            restore: restore::Waits::default(),
            machines,
            connections: Vec::new(),
            rho_settings,
            told_unsaved: None,
            auths,
            worktrees: cx.new(|_| Worktrees::default()),
            triggers: cx.new(|_| Triggers::default()),
            bots,
            opening_bot: None,
            option_reads: channel_model::OptionReads::default(),
            configured: cx.new(|_| Configured::default()),
            installs,
            onboarding,
            updates,
            forges,
            prs,
            next_epoch: 0,
            workspaces,
            projects,
            last_project: None,
            sidebar,
            panel,
            row: None,
            sessions: Vec::new(),
            views: views::Views::default(),
            drafts: Vec::new(),
            unsent: unsent::Saving::default(),
            unsaved_files,
            pane: Pane::Empty,
            limits: None,
            asking: false,
            kinetic: Rc::default(),
            attention: Attention::new(notifier),
            visibility: window.visibility(),
            focus_handle,
            over_focus: cx.focus_handle(),
            _subscriptions: [
                sidebar_subscription,
                installs_subscription,
                machines_subscription,
                attention_subscription,
                settings_subscription,
                panel_subscription,
            ],
            _window: Self::window_subscriptions(window, cx),
            _onboarding: onboarding_subscriptions,
        };
        app.start(window, cx);
        app
    }

    /// Begins its work, once it is all there.
    fn start(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.answer_notifications(window, cx);
        Self::keep_save_key(cx);
        // A page can open behind another, and nothing says so later.
        #[cfg(target_family = "wasm")]
        self.focus_changed(Focus::of(window), cx);
        self.sync_machines(window, cx);
        self.resume(window, cx);
    }

    /// Makes what other views use of `launch` global.
    fn share_launch(launch: &LaunchConfig, cx: &mut App) {
        #[cfg(not(target_family = "wasm"))]
        cx.set_global(crate::machines::AppKeychain::new(launch.keychain.clone()));
        cx.set_global(ProbeRemote(Rc::clone(&launch.remote)));
        crate::machines::PageServer::note(&launch.local.daemon, cx);
    }

    /// Follows rho-ui's own update, and each machine's Rho's with it.
    fn follow_updates(
        launch: &LaunchConfig,
        installs: &Entity<Installs>,
        machines: &Entity<Machines>,
        cx: &mut App,
    ) -> (Entity<AppUpdate>, Entity<Updates>) {
        let app_update = cx.new(|cx| AppUpdate::new(launch.local.daemon.server().cloned(), cx));
        let updates =
            cx.new(|cx| Updates::new(app_update.clone(), installs.clone(), machines.clone(), cx));
        cx.set_global(AppUpdates(updates.clone()));
        (app_update, updates)
    }

    /// Takes up what earlier runs left: the unsent messages, and the
    /// session last on screen.
    fn resume(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.keep_unsent(window, cx);
        self.follow_server(window, cx);
        let asked = self.launch.tab.as_mut().and_then(|tab| tab.asked.take());
        if asked.is_none() && self.reopen_draft(window, cx) {
            return;
        }
        self.restore.last = restore::Pending::load(self, window, cx);
        self.open_link(asked, cx);
    }

    /// Connects to a machine whose rho was installed or updated.
    fn follow_installs(
        installs: &Entity<Installs>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Subscription {
        cx.subscribe_in(
            installs,
            window,
            |this, _, event: &InstallsEvent, window, cx| match event {
                InstallsEvent::Installed(machine) => this.connect(machine, window, cx),
                InstallsEvent::Updated(machine, waits) => {
                    this.updated(machine, waits.clone(), window, cx);
                }
            },
        )
    }

    /// Follows the machines the settings ask for: connects to new ones and
    /// to ones whose address changed, and drops the sessions of ones that
    /// are gone.
    fn sync_machines(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let in_page = matches!(self.launch.local.daemon, DaemonTarget::Server(_));
        if in_page && !cx.has_global::<ServerName>() {
            ServerName::set(None, cx);
        }
        let removed = crate::machines::token::take_gone(cx);
        let wanted = self.launch.machines(cx);
        let known = self.machines.read(cx);
        if known.iter().eq(wanted.iter()) {
            return;
        }
        let stale: Vec<MachineId> = wanted
            .iter()
            .filter(|machine| {
                known
                    .get(&machine.id)
                    .is_none_or(|known| known.target != machine.target)
            })
            .map(|machine| machine.id.clone())
            .collect();
        // In the settings' order; what is left over is gone.
        let mut old = std::mem::take(&mut self.connections);
        for machine in &wanted {
            let kept = old
                .iter()
                .position(|connection| connection.machine == machine.id)
                .map(|ix| old.remove(ix));
            self.connections
                .push(kept.unwrap_or_else(|| Connection::new(machine.id.clone())));
        }
        for gone in old {
            let was = removed.iter().rfind(|(was, _)| was.id == gone.machine);
            self.let_go(&gone.machine, was, window, cx);
        }
        // The daemons of machines gone from the settings, this run or
        // before it, are no longer theirs.
        for (machine, _) in KnownDaemons::all(cx) {
            if !wanted.iter().any(|wanted| wanted.id == machine) {
                self.set_daemon(&machine, None, cx);
            }
        }
        self.machines.update(cx, |machines, cx| {
            machines.set(wanted);
            cx.notify();
        });
        // A machine at another address has another daemon, which doesn't
        // follow the sessions opened on this one, and another rho.
        for machine in stale {
            self.installs
                .update(cx, |installs, cx| installs.forget(&machine, cx));
            self.forget_sessions(&machine, window, cx);
            // Nor does it take what didn't save on this one.
            self.rho_settings
                .update(cx, |settings, cx| settings.forget(&machine, cx));
            // Nor have the worktrees listed on this one.
            self.worktrees
                .update(cx, |worktrees, cx| worktrees.moved(&machine, cx));
            // Nor lack its servers what they lacked on this one.
            self.configured
                .update(cx, |configured, _| configured.forget_lacking(&machine));
            self.connect(&machine, window, cx);
        }
        cx.notify();
    }

    /// Lets go of `machine`, which is gone from the settings, where it was as
    /// `was` says. What is unsent for it waits if nobody removed it here.
    fn let_go(
        &mut self,
        machine: &MachineId,
        was: Option<&(RemoteMachine, GoneBy)>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self
            .last_project
            .as_ref()
            .is_some_and(|project| project.machine == *machine)
        {
            self.last_project = None;
        }
        self.rho_settings
            .update(cx, |settings, cx| settings.forget(machine, cx));
        self.auths.update(cx, |auths, cx| auths.forget(machine, cx));
        self.worktrees
            .update(cx, |worktrees, cx| worktrees.removed(machine, cx));
        self.triggers
            .update(cx, |triggers, cx| triggers.forget(machine, cx));
        self.bots.update(cx, |bots, cx| bots.removed(machine, cx));
        self.configured.update(cx, |configured, cx| {
            configured.forget(machine, cx);
            configured.forget_lacking(machine);
        });
        self.prs.update(cx, |prs, cx| prs.forget(machine, cx));
        self.forges
            .update(cx, |forges, cx| forges.forget(machine, cx));
        self.installs
            .update(cx, |installs, cx| installs.forget(machine, cx));
        crate::machines::JoinStore::forget(machine, cx);
        crate::machines::Setups::forget(machine, cx);
        SetupAgents::set(machine, None, cx);
        self.workspaces
            .update(cx, |spaces, _| spaces.forget(machine));
        let projects = self.projects.update(cx, |projects, cx| {
            cx.notify();
            projects.forget(machine)
        });
        self.forget_sessions(machine, window, cx);
        self.drop_drafts(machine, window, cx);
        match was {
            Some((was, GoneBy::Other)) => self.set_unsent_aside(was, projects, cx),
            Some((was, GoneBy::User)) => {
                self.forget_unsent_on(machine, cx);
                self.forget_aside(was, cx);
            }
            None => self.forget_unsent_on(machine, cx),
        }
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.remove_machine(machine, cx));
        settings_view::Places::forget(machine, cx);
    }

    /// Records that `machine` runs `daemon`, as its hello named it, or
    /// (`None`) that it names none or is gone: kept across runs for the
    /// machine's presence, and in the sidebar's list, which folds the
    /// sessions other machines' sessions started under them by address
    /// and names the daemon as it named itself.
    fn set_daemon(
        &self,
        machine: &MachineId,
        daemon: Option<&DaemonIdentity>,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(identity) = daemon {
            self.machines
                .update(cx, |machines, cx| machines.retire_joins(&identity.id, cx));
        }
        KnownDaemons::set(machine, daemon.map(|daemon| &daemon.id), cx);
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_daemon(machine, daemon, cx));
    }

    fn connection(&self, machine: &MachineId) -> Option<&Connection> {
        self.connections
            .iter()
            .find(|connection| connection.machine == *machine)
    }

    fn connection_mut(&mut self, machine: &MachineId) -> Option<&mut Connection> {
        self.connections
            .iter_mut()
            .find(|connection| connection.machine == *machine)
    }

    /// Whether `epoch` is still `machine`'s connection.
    fn is_current(&self, machine: &MachineId, epoch: u64) -> bool {
        self.connection(machine)
            .is_some_and(|connection| connection.epoch == epoch)
    }

    /// The daemon of `machine`, while connected.
    fn daemon(&self, machine: &MachineId) -> Option<&Daemon> {
        self.connection(machine)
            .and_then(|connection| connection.daemon.as_ref())
    }

    /// The daemon of `machine` and its connection's epoch, while connected.
    fn ready(&self, machine: &MachineId) -> Option<(Daemon, u64)> {
        let connection = self.connection(machine)?;
        Some((connection.daemon.clone()?, connection.epoch))
    }

    /// Reads `machine`'s clone folder for the projects in it (see
    /// [`Projects`]). A machine that isn't connected, or a folder that
    /// can't be read, keeps what was last found there, until the next
    /// draft or connection reads it again.
    fn find_projects(&self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(connection) = self.connection(machine) else {
            return;
        };
        let epoch = connection.epoch;
        let host = self.workspaces.read(cx).host(machine);
        let folder = self.machines.read(cx).clone_folder(machine).to_string();
        let style = self.workspaces.read(cx).path_style(machine);
        let machine = machine.clone();
        cx.spawn(async move |this, cx| {
            let Some(found) = cloning::find_projects(host, folder, style).await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.is_current(&machine, epoch) {
                    this.projects.update(cx, |projects, cx| {
                        if projects.set_found(&machine, found) {
                            cx.notify();
                        }
                    });
                }
            });
        })
        .detach();
    }

    /// Records how `machine`'s connection is doing, for the views.
    fn set_status(&self, machine: &MachineId, status: MachineStatus, cx: &mut App) {
        self.machines.update(cx, |machines, cx| {
            if machines.set_status(machine, status) {
                cx.notify();
            }
        });
    }

    /// Connects to `machine`'s daemon, starting it if none runs, as the
    /// user or an install asks: whatever daemon rho-ui waited for is no
    /// longer awaited. Its open sessions keep their views, which follow
    /// them again once it connects ([`Self::connected`]).
    fn connect(&mut self, machine: &MachineId, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(connection) = self.connection_mut(machine) {
            connection.awaited = None;
        }
        self.dial(machine, Start::IfNone, window, cx);
    }

    /// Connects to `machine`'s daemon again while rho-ui awaits it, as its
    /// [`Awaited::start`] says.
    fn reconnect(&mut self, machine: &MachineId, window: &mut Window, cx: &mut Context<'_, Self>) {
        let start = self
            .connection(machine)
            .and_then(|connection| connection.awaited)
            .map_or(Start::IfNone, |awaited| awaited.start);
        self.dial(machine, start, window, cx);
    }

    /// Connects to `machine`'s daemon, starting one if none runs as
    /// `start` says.
    fn dial(
        &mut self,
        machine: &MachineId,
        start: Start,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(target) = self.target(machine, cx) else {
            return;
        };
        self.set_link(machine, &Link::Reconnecting, window, cx);
        let Some(epoch) = self.renew(machine, cx) else {
            return;
        };
        let begun = if machine.is_local() {
            self.launch.connecting.take()
        } else {
            None
        };
        let id = machine.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let connected = match begun {
                Some(begun) => begun.await,
                None => link::connect(target, start).await,
            };
            let events = match connected {
                Ok((daemon, events)) => {
                    let stored = this.update_in(cx, |this, window, cx| {
                        this.connected(&id, &daemon, window, cx);
                    });
                    if stored.is_err() {
                        return;
                    }
                    events
                }
                Err(error) => {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.connect_failed(&id, &error, window, cx);
                    });
                    return;
                }
            };
            pump(&this, &id, epoch, events, cx).await;
        });
        if let Some(connection) = self.connection_mut(machine) {
            connection.task = task;
        }
        self.set_status(machine, MachineStatus::Connecting, cx);
        self.restart_drafts(machine, window, cx);
        cx.notify();
    }

    /// How `machine` is reached, while the settings name it.
    fn target(&self, machine: &MachineId, cx: &App) -> Option<DaemonTarget> {
        self.machines
            .read(cx)
            .get(machine)
            .map(|known| known.target.clone())
    }

    /// Forgets what `machine`'s connection told rho-ui, for the next one,
    /// and numbers that one: its epoch, or `None` for a machine gone from
    /// the settings.
    fn renew(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) -> Option<u64> {
        self.rho_settings
            .update(cx, |settings, cx| settings.disconnected(machine, cx));
        self.auths.update(cx, |auths, cx| auths.forget(machine, cx));
        self.worktrees
            .update(cx, |worktrees, cx| worktrees.forget(machine, cx));
        self.triggers
            .update(cx, |triggers, cx| triggers.forget(machine, cx));
        self.bots.update(cx, |bots, cx| bots.forget(machine, cx));
        self.configured
            .update(cx, |configured, cx| configured.forget(machine, cx));
        self.prs.update(cx, |prs, cx| prs.forget(machine, cx));
        self.installs
            .update(cx, |installs, cx| installs.set_upgrade(machine, None, cx));
        self.unprime_attention(machine);
        self.sidebar
            .update(cx, |sidebar, _| sidebar.jobs_unheard(machine));
        self.next_epoch += 1;
        let epoch = self.next_epoch;
        let connection = self.connection_mut(machine)?;
        connection.epoch = epoch;
        connection.ending = Ending::Unexpected;
        connection.export_ended = false;
        connection.redial = None;
        connection.jobs_task = Task::ready(());
        connection.links_task = Task::ready(());
        // It goes on reading from the daemon it began with.
        connection.sessions_task = Task::ready(());
        connection.sessions_read = SessionsRead::Idle;
        connection.rests_until = None;
        connection.missed = Missing::default();
        connection.reread = None;
        connection.jobs = None;
        connection.saving = 0;
        connection.daemon = None;
        Some(epoch)
    }

    fn connected(
        &mut self,
        machine: &MachineId,
        daemon: &Daemon,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let info = daemon.info();
        // Its open sessions follow first: reattach's tasks are spawned
        // first, and the foreground executor runs them, sending their
        // attaches, before the requests below. Asked after those, an
        // attach's reply came a round trip later, behind theirs: 1.77 s
        // rather than 0.88 s from the attach to the session's first new
        // text after a 20 s blackout on emulated GEO wifi (760 ms round
        // trips; medians of 8 runs each).
        let Some(connection) = self.connection_mut(machine) else {
            return;
        };
        connection.daemon = Some(daemon.clone());
        connection.restarted_older = false;
        connection.awaited = None;
        let epoch = connection.epoch;
        #[cfg(not(target_family = "wasm"))]
        if machine.is_local() {
            crate::panels::set_path(daemon.session_path(), cx);
        }
        let identity = info.identity().map(|daemon| &daemon.id);
        self.bring_unsent_back(machine, identity, window, cx);
        self.reattach_all(machine, window, cx);
        // Its forges may have changed while it was away; list them afresh
        // when next asked.
        self.forges
            .update(cx, |forges, cx| forges.forget(machine, cx));
        if machine.is_local() && self.machines.read(cx).in_page() {
            ServerName::set(daemon.info().identity(), cx);
            self.sync_machines(window, cx);
        }
        let label = self.machines.read(cx).label(machine);
        self.workspaces.update(cx, |workspaces, cx| {
            workspaces.set_host(machine, &label, epoch, daemon, cx);
            if !workspaces::reads_here(machine) {
                workspaces.connected(machine, daemon, cx);
            }
        });
        // Early, as those above.
        self.reopen_unlisted(machine, window, cx);
        self.find_projects(machine, cx);
        self.find_scratch_root(machine, cx);
        self.onboarding.update(cx, |onboarding, cx| {
            onboarding.connected(machine, daemon.clone(), window, cx);
        });
        let status = MachineStatus::Ready {
            version: info.version().to_owned().into(),
            fit: Fit::of(info),
            serves: Serves::of(info),
            updates_rho: info.updates_rho(),
            keeps_order: info.keeps_order(),
        };
        self.set_status(machine, status, cx);
        self.rho_settings.update(cx, |settings, cx| {
            settings.connected(machine, daemon.clone(), cx);
        });
        self.auths
            .update(cx, |auths, cx| auths.connected(machine, daemon.clone(), cx));
        self.worktrees.update(cx, |worktrees, cx| {
            worktrees.connected(machine, daemon.clone(), cx);
        });
        self.triggers.update(cx, |triggers, cx| {
            triggers.connected(machine, daemon.clone(), cx);
        });
        self.bots
            .update(cx, |bots, cx| bots.connected(machine, daemon.clone(), cx));
        self.configured.update(cx, |configured, cx| {
            configured.connected(machine, daemon.clone(), cx);
        });
        self.prs
            .update(cx, |prs, cx| prs.connected(machine, daemon.clone(), cx));
        self.installs.update(cx, |installs, cx| {
            installs.check(machine, Some(info.version()), cx);
        });
        // Which daemon it is, so the sessions other machines name by
        // address are this machine's.
        self.set_daemon(machine, info.identity(), cx);
        let jobs_task = Self::follow_jobs(machine, daemon, cx);
        let links_task = Self::follow_links(machine, daemon, cx);
        if let Some(connection) = self.connection_mut(machine) {
            connection.jobs_task = jobs_task;
            connection.links_task = links_task;
        }
        self.refresh_sessions(machine, cx);
        // Drafts asked for a session while this machine connected.
        for draft in self.drafts_on(machine, cx) {
            let waits = {
                let draft = draft.read(cx);
                draft.awaits(draft.request().1)
            };
            if waits {
                self.open_draft_session(&draft, window, cx);
            }
        }
        cx.notify();
    }

    /// Connecting to `machine` failed with `error`. A daemon rho-ui
    /// expects back may not answer yet: until its [`Awaited::until`] that is
    /// tried again, quietly, and then once more starting it, if it said
    /// another daemon replaces it. A refusal for its protocol is final, and so
    /// is one of this page.
    fn connect_failed(
        &mut self,
        machine: &MachineId,
        error: &DaemonError,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let now = cx.background_executor().now();
        let awaited = self
            .connection(machine)
            .and_then(|connection| connection.awaited);
        match awaited {
            _ if matches!(error, DaemonError::Incompatible(_))
                || matches!(error, DaemonError::Unreachable(why) if server::refused_page(why)) =>
            {
                self.failed(machine, error, window, cx);
            }
            Some(awaited) if now < awaited.until => self.connect_again_soon(machine, window, cx),
            Some(Awaited {
                then: Unanswered::Start,
                ..
            }) => self.connect(machine, window, cx),
            _ => self.failed(machine, error, window, cx),
        }
    }

    /// `machine`'s daemon couldn't be reached, because of `error`, didn't
    /// come back from a restart in time, or stopped. Its open sessions say
    /// so, and wait for the user's Reconnect or Start, or for a try that gets
    /// through where rho-ui goes on trying ([`Self::keep_trying`]).
    fn failed(
        &mut self,
        machine: &MachineId,
        error: &DaemonError,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let mut circumstances = Circumstances::default();
        self.unprime_attention(machine);
        if let Some(connection) = self.connection_mut(machine) {
            connection.daemon = None;
            connection.jobs = None;
            // They stop by themselves only at a connection that closed, not
            // at one that ended on what rho-ui can't read.
            connection.jobs_task = Task::ready(());
            connection.links_task = Task::ready(());
            connection.sessions_task = Task::ready(());
            connection.sessions_read = SessionsRead::Idle;
            connection.rests_until = None;
            connection.missed = Missing::default();
            connection.reread = None;
            let then = connection.awaited.take().map(|awaited| awaited.then);
            if then == Some(Unanswered::Stopped) {
                connection.ending = Ending::Stop;
            }
            circumstances = Circumstances {
                stopped: connection.ending == Ending::Stop,
                restarted_older: std::mem::take(&mut connection.restarted_older),
                restart_overdue: then == Some(Unanswered::NotBack),
            };
        }
        // Nothing says what runs there until it connects again.
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.jobs_lost(machine, cx));
        self.set_link(machine, &Link::Lost, window, cx);
        self.rho_settings
            .update(cx, |settings, cx| settings.disconnected(machine, cx));
        self.auths.update(cx, |auths, cx| auths.forget(machine, cx));
        self.worktrees
            .update(cx, |worktrees, cx| worktrees.forget(machine, cx));
        self.triggers
            .update(cx, |triggers, cx| triggers.forget(machine, cx));
        self.bots.update(cx, |bots, cx| bots.forget(machine, cx));
        self.configured
            .update(cx, |configured, cx| configured.forget(machine, cx));
        self.prs.update(cx, |prs, cx| prs.forget(machine, cx));
        self.workspaces
            .update(cx, |workspaces, _| workspaces.disconnected(machine));
        self.installs
            .update(cx, |installs, cx| installs.set_upgrade(machine, None, cx));
        let failure = ConnectionFailure::of(error, circumstances);
        let tried_on = self.keep_trying(machine, &failure, error, window, cx);
        let status = match (failure, error) {
            (ConnectionFailure::Failed(why), _) if tried_on => MachineStatus::Offline(why.into()),
            (ConnectionFailure::Failed(why), DaemonError::Ssh(failure)) => {
                MachineStatus::Failed(crate::machines::Failure {
                    why: why.into(),
                    ssh: Some(failure.clone()),
                })
            }
            (failure, _) => failure.into(),
        };
        self.set_status(machine, status, cx);
        self.open_asked(cx);
        // A machine without rho can't connect: say so, and offer it. After
        // `set_status`: `Installs` checks a bridge machine through its
        // daemon only once the status says it refused rho-ui as older.
        self.installs
            .update(cx, |installs, cx| installs.check(machine, None, cx));
        self.restart_drafts(machine, window, cx);
        cx.notify();
    }

    /// Shows which sessions have work under way in `machine`'s daemon, and
    /// gives each of its open sessions the runs it started. A listing also
    /// clears why the last one was refused, and says which sessions are Done
    /// or failed.
    fn set_jobs(&mut self, machine: &MachineId, jobs: Jobs, cx: &mut Context<'_, Self>) {
        self.set_listing_error(machine, Listing::Jobs, None, cx);
        for open in self
            .sessions
            .iter()
            .filter(|open| open.id.machine == *machine)
        {
            let runs = jobs.runs.of(&open.id.id);
            open.view.update(cx, |view, cx| view.set_runs(runs, cx));
        }
        // A side chat's job shows in its tab, not as a row of its own.
        let active: Vec<Job> = jobs
            .active
            .iter()
            .filter(|job| {
                !self.sessions.iter().any(|open| {
                    open.id.machine == *machine
                        && open.id.id == *job.session()
                        && open.view.read(cx).is_side()
                })
            })
            .cloned()
            .collect();
        let active = active.as_slice();
        // Before the jobs: a session whose turn ended keeps its row while
        // Done.
        let begins = self.sidebar.update(cx, |sidebar, cx| {
            sidebar.note_bot_channels(machine, &jobs.bot_channels, cx);
            sidebar.set_last_turns(machine, &jobs.last_turns, cx)
        });
        // A session no list has says Done, and notifies, only once listed: it
        // waits for no rest as it begins and as its turn ends.
        if begins {
            self.refresh_sessions(machine, cx);
        }
        let Some(connection) = self.connection_mut(machine) else {
            return;
        };
        connection.runs = jobs.runs;
        let same = connection.jobs.as_ref().is_some_and(|jobs| {
            jobs.len() == active.len()
                && jobs
                    .iter()
                    .zip(active)
                    .all(|(was, now)| was.is_same_work(now))
        }) && connection.children == jobs.children;
        if same {
            return;
        }
        connection.jobs = Some(active.to_vec());
        connection.children.clone_from(&jobs.children);
        let shown = match &self.pane {
            Pane::Session(view) if !self.runs_own_turn(view, cx) => Some(view.clone()),
            _ => None,
        };
        let ended = self.sidebar.update(cx, |sidebar, cx| {
            sidebar.set_jobs(machine, active, &jobs.children, cx)
        });
        // Only as the turn begins: the list may change many times during
        // it, and a refused attach would be sent again each time.
        if let Some(view) = shown.filter(|view| self.runs_own_turn(view, cx)) {
            view.update(cx, |view, cx| {
                if view.join() {
                    cx.emit(SessionEvent::FollowAgain);
                }
            });
        }
        self.prs.update(cx, |prs, cx| prs.work_changed(machine, cx));
        if !ended.is_empty() && !begins {
            self.refresh_sessions(machine, cx);
        }
        let missing = self.missing(machine, cx);
        let Some(connection) = self.connection_mut(machine) else {
            return;
        };
        connection.missed.forget(&ended);
        // A read under way may list what the last one lacks.
        let reads = connection.sessions_read != SessionsRead::Idle;
        if !reads && !connection.missed.has(&missing) {
            self.sessions_changed(machine, cx);
        }
    }

    /// Records what `machine`'s daemon said of itself in its status.
    fn told_status(
        &mut self,
        machine: &MachineId,
        status: DaemonStatus,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_service(machine, status.service, cx);
        self.set_upgrade(machine, status.upgrade, cx);
    }

    /// Records whether a service keeps `machine`'s daemon running, for the
    /// views, and for what follows a stop ([`Self::keep_trying`]).
    fn set_service(
        &self,
        machine: &MachineId,
        service: Option<ServiceState>,
        cx: &mut Context<'_, Self>,
    ) {
        self.machines.update(cx, |machines, cx| {
            if machines.set_service(machine, service) {
                cx.notify();
            }
        });
    }

    /// Records the upgrade `machine`'s daemon waits to run, from its
    /// status. While one waits, the daemon may restart at any moment.
    fn set_upgrade(
        &mut self,
        machine: &MachineId,
        upgrade: Option<PendingUpgrade>,
        cx: &mut Context<'_, Self>,
    ) {
        if upgrade.is_some() {
            self.expect_restart(machine);
        }
        self.installs.update(cx, |installs, cx| {
            installs.set_upgrade(machine, upgrade, cx);
        });
    }

    /// Asks `machine`'s daemon, `after` that long, for the upgrade it waits
    /// to run, as after rho was updated under it.
    fn ask_upgrade(&self, machine: &MachineId, after: Duration, cx: &mut Context<'_, Self>) {
        let Some(daemon) = self.daemon(machine).cloned() else {
            return;
        };
        let machine = machine.clone();
        cx.spawn(async move |this, cx| {
            if !after.is_zero() {
                cx.background_executor().timer(after).await;
            }
            if let Ok(status) = daemon.status().await {
                let _ = this.update(cx, |this, cx| {
                    this.told_status(&machine, status, cx);
                });
            }
        })
        .detach();
    }

    /// `machine`'s daemon refused to list its jobs, because of `error`. The
    /// sidebar says so, as its rows' activity is stale until a listing
    /// succeeds. Repeats of the same refusal change nothing.
    fn jobs_failed(
        &mut self,
        machine: &MachineId,
        error: &DaemonError,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_listing_error(machine, Listing::Jobs, Some(error.to_string().into()), cx);
    }

    /// Records why `machine`'s daemon refused `listing`, or with `None`
    /// that it listed it, for the sidebar.
    fn set_listing_error(
        &self,
        machine: &MachineId,
        listing: Listing,
        error: Option<SharedString>,
        cx: &mut App,
    ) {
        self.machines.update(cx, |machines, cx| {
            if machines.set_error(machine, listing, error) {
                cx.notify();
            }
        });
    }

    /// Drops the views of `machine`'s open sessions, as it is gone from the
    /// settings or reached at another address. Its drafts stay; see
    /// [`Self::restart_drafts`].
    fn forget_sessions(
        &mut self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.save_unsent(cx);
        let untaken = self.untaken_on(machine, cx);
        self.retire_restored(machine, None, window, cx);
        let shown = match &self.pane {
            Pane::Session(view) => view.read(cx).key().machine == *machine,
            Pane::Draft(_) | Pane::Empty => false,
        };
        if shown {
            self.replace_pane(Pane::Empty, window, cx);
        }
        let moved = self.move_uploads(machine, window, cx);
        self.drop_sessions(|open, _| open.id.machine == *machine, cx);
        // Once dropped: a save while a session is open keeps its message.
        for id in &moved {
            self.unsent.kept.remove_message(id);
        }
        for (_, kept) in untaken.into_iter().filter(|(id, _)| !moved.contains(id)) {
            self.list_kept(kept, window, cx);
        }
        self.sync_drafts(cx);
        if let Some(connection) = self.connection_mut(machine) {
            connection.jobs = None;
        }
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.clear_live(machine, cx));
    }

    /// Moves each message with files here, unsent in a session on
    /// `machine`, to a draft on this one. Returns the sessions it left.
    fn move_uploads(
        &mut self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Vec<SessionKey> {
        let affected: Vec<_> = self
            .sessions
            .iter()
            .filter(|open| &open.id.machine == machine)
            .map(|open| open.view.clone())
            .collect();
        // Interrupt forks first: an unsent opening question goes back
        // to its parent, which must still be there to receive it.
        self.set_link(machine, &Link::Lost, window, cx);
        let mut moved = Vec::new();
        for view in affected {
            if let Some(prompt) = view.update(cx, |view, cx| view.recover_upload(window, cx)) {
                moved.push(view.read(cx).key());
                self.recover_upload(prompt, Pick::NoProject(MachineId::local()), window, cx);
            }
        }
        moved
    }

    /// The session `id`, if it was opened in this run.
    fn opened(&self, id: &SessionKey) -> Option<&OpenSession> {
        self.sessions.iter().find(|open| open.id == *id)
    }

    /// `session`'s daemon stopped sending its updates, for `reason`.
    fn session_detached(
        &mut self,
        session: &SessionKey,
        reason: Detached,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if reason == Detached::Unloaded && self.option_reads.is_on(session) {
            return;
        }
        if let Some(open) = self.opened(session) {
            open.view.update(cx, SessionView::detached);
        } else if let Some(draft) = self.draft_with(session, cx) {
            draft.update(cx, |draft, _| draft.detached());
        } else if let Some(held) = self
            .connection_mut(&session.machine)
            .and_then(|connection| connection.starting_mut(&session.id))
        {
            held.detached();
        }
        match reason {
            // Unless the app let it go meanwhile.
            Detached::Behind
                if self
                    .opened(session)
                    .is_some_and(|open| open.let_go.is_none()) =>
            {
                self.reattach(session, window, cx);
            }
            Detached::Behind | Detached::Unknown => {}
            Detached::Deleted => self.session_deleted(session, window, cx),
            // A daemon that says how it ends says so next.
            Detached::Restarting => self.expect_restart(&session.machine),
            Detached::Stopping => self.daemon_stopping(&session.machine, cx),
            Detached::Unloaded => {
                if let Some(open) = self.opened(session) {
                    open.view.update(cx, SessionView::unload);
                }
            }
        }
    }

    fn route_event(
        &mut self,
        machine: &MachineId,
        event: DaemonEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if matches!(
            &event,
            DaemonEvent::Stopping(_)
                | DaemonEvent::Detached {
                    reason: Detached::Restarting | Detached::Stopping,
                    ..
                }
        ) {
            if let Some(connection) = self.connection_mut(machine) {
                connection.export_ended = true;
                cx.notify();
            }
        }
        let key = |session: SessionId| SessionKey::new(machine.clone(), session);
        match event {
            DaemonEvent::Update { session, update } => {
                let session = key(session);
                // Its pull requests go to their one owner; the update still
                // goes on, so the session's cursor advances.
                if let Some(set) = update.pull_requests() {
                    self.prs
                        .update(cx, |prs, cx| prs.replaced(&session, set.clone(), cx));
                }
                // Its mark changed: the machine's sessions are listed
                // again, after a list being read as it changed, as
                // whoever marked this session may have marked the sessions
                // it started, which nothing here follows.
                if update.mark_changed().is_some() {
                    self.refresh_sessions(&session.machine, cx);
                }
                if self.option_reads.is_on(&session) {
                    return;
                }
                if let Some(open) = self.opened(&session) {
                    // One let go hears what came since once followed again.
                    if open.let_go.is_none() {
                        open.view
                            .update(cx, |view, cx| view.apply(update, window, cx));
                    }
                } else if let Some(draft) = self.draft_with(&session, cx) {
                    draft.update(cx, |draft, cx| draft.apply(update, window, cx));
                } else if let Some(held) = self
                    .connection_mut(machine)
                    .and_then(|connection| connection.starting_mut(&session.id))
                {
                    held.apply(update);
                }
            }
            DaemonEvent::Detached { session, reason } => {
                self.session_detached(&key(session), reason, window, cx);
            }
            DaemonEvent::AgentSettingsChanged(changed) => {
                self.invalidate_limits(machine, cx);
                SettingsSync::settings_changed(machine, &changed, cx);
                let switched = self.rho_settings.update(cx, |settings, cx| {
                    let before = settings.hook_switch(machine);
                    settings.changed(machine, changed, cx);
                    settings.hook_switch(machine) != before
                });
                if switched {
                    // Which of a project's hooks run goes by it.
                    self.configured
                        .update(cx, |configured, cx| configured.reread(machine, cx));
                }
            }
            DaemonEvent::SharedSetupChanged => SharedSetup::changed(machine, cx),
            DaemonEvent::SessionsChanged => self.sessions_changed(machine, cx),
            DaemonEvent::LoginPrompt { login, prompt } => {
                self.auths.update(cx, |auths, cx| {
                    auths.login_prompt(machine, login, prompt, cx);
                });
            }
            DaemonEvent::LoginFinished {
                login,
                outcome,
                refreshed,
            } => {
                self.auths.update(cx, |auths, cx| {
                    auths.login_finished(machine, login, outcome, &refreshed, cx);
                });
            }
            DaemonEvent::TriggersChanged(list) => self
                .triggers
                .update(cx, |triggers, cx| triggers.changed(machine, list, cx)),
            DaemonEvent::BotChanged(bot) => self.bot_changed(machine, bot, cx),
            DaemonEvent::Stopping(ending) => self.daemon_ending(machine, &ending),
            // The pump takes them, with its connection's epoch.
            DaemonEvent::Stalled { .. } | DaemonEvent::Flowing => {}
        }
    }

    fn bot_changed(&mut self, machine: &MachineId, bot: BotState, cx: &mut Context<'_, Self>) {
        self.bots
            .update(cx, |bots, cx| bots.changed(machine, bot, cx));
        // A channel's old session is listed from then on.
        self.refresh_sessions(machine, cx);
    }

    fn follow_sidebar(
        sidebar: &Entity<SidebarView>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> [Subscription; 2] {
        [
            cx.subscribe_in(sidebar, window, |this, _, event, window, cx| {
                this.sidebar_event(event, window, cx);
            }),
            cx.observe_in(sidebar, window, |this, _, window, cx| {
                this.attention_changed(window, cx);
            }),
        ]
    }

    /// Does what the sidebar asks.
    fn sidebar_event(
        &mut self,
        event: &SidebarEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match event {
            SidebarEvent::Open {
                id,
                cwd,
                title,
                kind,
            } => {
                self.open_from_screen(id, window, cx, |this, window, cx| {
                    let title = title.clone();
                    this.open_session(id.clone(), cwd.clone(), title, *kind, window, cx);
                });
            }
            SidebarEvent::OpenSubagent { id, parent, title } => {
                self.open_from_screen(id, window, cx, |this, window, cx| {
                    this.open_listed_subagent(id, parent, title.clone(), window, cx);
                });
            }
            SidebarEvent::OpenNamed {
                session,
                machine,
                panel,
            } => {
                self.open_named(session, machine.as_deref(), panel.clone(), window, cx);
            }
            SidebarEvent::PanelUsed => self.drop_restore(window, cx),
            SidebarEvent::OpenBot(machine, seat) => {
                self.open_bot_seat(machine, seat, |_, _, _, _| {}, window, cx);
            }
            SidebarEvent::BotSettings => {
                self.open_settings_at(settings_view::Start::Bot, window, cx);
            }
            SidebarEvent::EditBot(machine) => {
                settings_view::edit_bot(&self.bots, machine, window, cx);
            }
            SidebarEvent::Agents(id) => {
                let agents = PanelRequest::Surface(Surface::Agents);
                self.open_listed_showing(id, &agents, window, cx);
            }
            SidebarEvent::PullRequest { id, pr } => {
                self.open_listed_showing(
                    id,
                    &PanelRequest::PullRequest(pr.clone().into()),
                    window,
                    cx,
                );
            }
            SidebarEvent::NewSession => self.new_session(window, cx),
            SidebarEvent::NewLead => self.new_lead(window, cx),
            SidebarEvent::OpenDraft(id) => self.open_draft(*id, window, cx),
            SidebarEvent::DiscardDraft(id) => self.discard_draft(*id, window, cx),
            SidebarEvent::OpenClone(picker) => self.open_clone(*picker, window, cx),
            SidebarEvent::Delete { id } => self.delete_session(id.clone(), window, cx),
            SidebarEvent::Rename { id, title } => {
                self.rename_session(id.clone(), title.clone(), window, cx);
            }
            SidebarEvent::Mark { marks } => self.mark_sessions(marks.clone(), window, cx),
            SidebarEvent::Seen(id, sight) => self.see_session(id, *sight, cx),
            SidebarEvent::OpenLimits => self.open_limits(window, cx),
            SidebarEvent::OpenSettings => self.open_settings(window, cx),
            SidebarEvent::SearchSessions { query } => self.search_sessions(query, window, cx),
            SidebarEvent::ToggleCollapsed => self.toggle_sidebar(window, cx),
            SidebarEvent::Leave => {
                self.uncover(window, cx);
                self.focus_pane(window, cx);
            }
            // Back at its default width, but leaving the pane its room as a
            // drag does.
            SidebarEvent::Resized => {
                let rem = f32::from(window.rem_size());
                let row = f32::from(window.viewport_size().width) / rem;
                let width = self.sidebar.read(cx).width(cx).0;
                let room = self.sidebar_room(row, cx);
                self.sidebar.update(cx, |sidebar, _| {
                    sidebar.resize(width, room);
                    sidebar.save_width();
                });
                cx.notify();
            }
        }
    }

    /// Opens Settings over the window, with rho's own settings on each
    /// machine.
    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.open_settings_at(settings_view::Start::FirstPage, window, cx);
    }

    fn open_settings_at(
        &mut self,
        start: settings_view::Start,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.close_limits(window, cx);
        self.uncover(window, cx);
        let app = settings_view::AppState {
            machines: self.machines.clone(),
            rho_settings: self.rho_settings.clone(),
            auths: self.auths.clone(),
            worktrees: self.worktrees.clone(),
            triggers: self.triggers.clone(),
            bots: self.bots.clone(),
            configured: self.configured.clone(),
            machine: self.shown_machine(cx),
            project: self.shown_project(cx),
            session: match &self.pane {
                Pane::Session(view) => Some(view.clone()),
                Pane::Draft(_) | Pane::Empty => None,
            },
            projects: self.projects.clone(),
            sidebar: self.sidebar.clone(),
            workspaces: self.workspaces.clone(),
            forges: self.forges.clone(),
            installs: self.installs.clone(),
            updates: self.updates.clone(),
            new_session: {
                let this = cx.entity().downgrade();
                Rc::new(move |cwd, text, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.new_session_sending(cwd, &text, window, cx);
                    });
                })
            },
            open_session: {
                let this = cx.entity().downgrade();
                Rc::new(move |id, _, cx| {
                    let _ = this.update(cx, |this, cx| this.go_to_session(Some(id), cx));
                })
            },
            open_bot: {
                let this = cx.entity().downgrade();
                Rc::new(move |machine, channel, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.open_bot(machine, channel, |_, _, _, _| {}, window, cx);
                    });
                })
            },
            channel_sessions: self.channel_sessions(cx),
        };
        settings_view::open(app, start, window, cx);
    }

    /// The machine of the session or draft on screen, which Settings shows
    /// first.
    fn shown_machine(&self, cx: &App) -> Option<MachineId> {
        match &self.pane {
            Pane::Session(view) => Some(view.read(cx).key().machine),
            Pane::Draft(draft) => Some(draft.read(cx).cwd().machine.clone()),
            Pane::Empty => None,
        }
    }

    /// The folder of the session or draft on screen, as rho reads its
    /// project's hooks file from it (a worktree's own, not its main
    /// checkout's), which Settings → MCP & hooks shows first.
    fn shown_project(&self, cx: &App) -> Option<Place> {
        match &self.pane {
            Pane::Session(view) => view
                .read(cx)
                .projects(cx)
                .first()
                .map(|project| project.place().clone()),
            Pane::Draft(draft) => draft.read(cx).project(cx),
            Pane::Empty => None,
        }
    }

    /// Notes that `machine`'s daemon may restart in place, so its
    /// connection's end is answered by connecting again; see
    /// [`Self::disconnected`]. The next connection starts without it. A
    /// daemon that stopped stays stopped.
    fn expect_restart(&mut self, machine: &MachineId) {
        if let Some(connection) = self.connection_mut(machine) {
            if connection.ending != Ending::Stop {
                connection.ending = Ending::Restart;
            }
        }
    }

    /// `machine`'s daemon told a followed session it is stopping. While
    /// rho-ui updates rho there, that is the update stopping it for the
    /// next client to start the new program, as `rho update` does once it
    /// installed rho to another path (mise); else it stays stopped until
    /// the user starts it.
    fn daemon_stopping(&mut self, machine: &MachineId, cx: &App) {
        if self.installs.read(cx).updating(machine) {
            self.expect_restart(machine);
        } else if let Some(connection) = self.connection_mut(machine) {
            connection.ending = Ending::Stop;
        }
    }

    /// `machine`'s daemon said how it ends, which overrides what a detach
    /// before it, or rho-ui updating rho there, implied; but not a stop the
    /// user asked for here, which another client's replacement may have
    /// overtaken.
    fn daemon_ending(&mut self, machine: &MachineId, ending: &DaemonEnding) {
        if let Some(connection) = self
            .connection_mut(machine)
            .filter(|connection| connection.ending != Ending::Stop)
        {
            connection.ending = match ending {
                DaemonEnding::Stop => Ending::Stop,
                DaemonEnding::Restart | DaemonEnding::Upgrade { .. } => Ending::Restart,
                DaemonEnding::Replace => Ending::Replace,
                _ => Ending::Unknown,
            };
        }
    }

    /// `machine`'s connection `epoch` ended, as its [`Ending`] says. A
    /// daemon rho-ui expects back is connected to again, quietly, until
    /// its [`Awaited::until`]; else the machine says why it's gone. Either
    /// way the open sessions keep their views.
    fn disconnected(
        &mut self,
        machine: &MachineId,
        epoch: u64,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.is_current(machine, epoch) {
            return;
        }
        let Some(connection) = self.connection(machine) else {
            return;
        };
        let daemon = connection.daemon.as_ref();
        let says = daemon.is_some_and(|daemon| daemon.info().says_how_it_ends());
        let unread = daemon.and_then(unread);
        let updating = self.installs.read(cx).updating(machine);
        let route = match self.target(machine, cx) {
            Some(target) if target.is_direct() => Route::Direct,
            _ => Route::Network,
        };
        let closing = Closing {
            ending: connection.ending,
            says,
            updating,
            route,
        };
        // Another connection would get what rho-ui couldn't read again.
        if let Some(unread) = unread.filter(|_| closing.ending == Ending::Unexpected) {
            self.failed(machine, &unread, window, cx);
            return;
        }
        match after_close(closing) {
            AfterClose::Await { wait, start, then } => {
                self.await_back(machine, wait, start, then, window, cx);
            }
            AfterClose::Redial => self.link_dropped(machine, window, cx),
            AfterClose::Exited => {
                let exited = DaemonError::Unreachable(EXITED.to_owned());
                self.failed(machine, &exited, window, cx);
            }
            AfterClose::Closed => self.failed(machine, &DaemonError::Closed, window, cx),
        }
    }

    /// Connects to `machine` again after [`RESTART_RETRY`], as its daemon,
    /// which rho-ui expected to restart, may not listen yet. It stays
    /// connecting meanwhile, and its sessions wait to follow it again.
    fn connect_again_soon(
        &mut self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(connection) = self.connection_mut(machine) else {
            return;
        };
        let (id, epoch) = (machine.clone(), connection.epoch);
        connection.task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(RESTART_RETRY).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.is_current(&id, epoch) {
                    this.reconnect(&id, window, cx);
                }
            });
        });
    }

    /// rho-ui updated `machine`'s rho. A daemon still connected may restart
    /// into it once nothing would be cut short, so it is asked what waits,
    /// unless it ran the update and said so (`waits`), which has its restart
    /// expected if one does: one that already restarted while rho updated
    /// waits for nothing. One that went away
    /// meanwhile, or refused rho-ui for its protocol, is connected to
    /// again, quietly while it may still be restarting into the new rho;
    /// one that stopped stays stopped. One the update replaced, as
    /// `rho update` does once it installed rho to another path (mise),
    /// leaves the next client to start the new program: rho-ui is that
    /// client, so it starts it now rather than wait for another.
    fn updated(
        &mut self,
        machine: &MachineId,
        waits: Option<PendingUpgrade>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.daemon(machine).is_some() {
            if waits.is_some() {
                self.set_upgrade(machine, waits, cx);
                // A status asked before the daemon noticed names no upgrade,
                // and takes this one away: asked again, it brings it back.
                self.ask_upgrade(machine, UPGRADE_NOTICED, cx);
            } else {
                self.ask_upgrade(machine, Duration::ZERO, cx);
            }
            return;
        }
        let replaced = self
            .connection(machine)
            .and_then(|connection| connection.awaited)
            .is_some_and(|awaited| awaited.then == Unanswered::Start);
        if replaced {
            self.connect(machine, window, cx);
            return;
        }
        let stopped = self
            .connection(machine)
            .is_some_and(|connection| connection.ending == Ending::Stop);
        let connecting = matches!(
            self.machines.read(cx).status(machine),
            Some(MachineStatus::Connecting)
        );
        if !stopped && !connecting {
            let (start, then) = (Start::IfNone, Unanswered::NotBack);
            self.await_back(machine, RESTART_DEADLINE, start, then, window, cx);
        }
    }

    /// Connects to `machine` again, expecting its daemon back within
    /// `wait`: until then a try that fails is tried again quietly, starting
    /// it as `start` says, and then `then` follows.
    fn await_back(
        &mut self,
        machine: &MachineId,
        wait: Duration,
        start: Start,
        then: Unanswered,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let until = cx.background_executor().now() + wait;
        if let Some(connection) = self.connection_mut(machine) {
            connection.awaited = Some(Awaited { until, start, then });
        }
        self.reconnect(machine, window, cx);
    }

    /// Tells each of `machine`'s open sessions how its connection is doing.
    /// The views of `machine`'s open sessions.
    fn sessions_on(&self, machine: &MachineId) -> Vec<Entity<SessionView>> {
        self.sessions
            .iter()
            .filter(|open| open.id.machine == *machine)
            .map(|open| open.view.clone())
            .collect()
    }

    fn set_link(&self, machine: &MachineId, link: &Link, window: &mut Window, cx: &mut App) {
        for open in self
            .sessions
            .iter()
            .filter(|open| open.id.machine == *machine)
        {
            open.view
                .update(cx, |view, cx| view.set_link(link.clone(), window, cx));
        }
    }

    /// Follows each of `machine`'s open sessions again, now it connected:
    /// attaching to a session carries on a turn the daemon's restart cut
    /// short, in a rho that resumes them.
    fn reattach_all(
        &mut self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(daemon) = self.daemon(machine).cloned() {
            self.retire_restored(machine, Some(&daemon), window, cx);
        }
        for view in self.sessions_on(machine) {
            view.update(cx, |view, _| view.leave_own_join());
        }
        // The connection that one let go was followed in is gone, and with
        // it what its detach waited on.
        for open in &mut self.sessions {
            if open.id.machine == *machine && open.let_go.is_some() {
                open.let_go = Some(Task::ready(()));
            }
        }
        // One put off is tried again: its hooks may be right by now.
        let open: Vec<SessionKey> = self
            .sessions
            .iter()
            .filter(|open| open.id.machine == *machine)
            .filter(|open| open.let_go.is_none() || open.put_off)
            .map(|open| open.id.clone())
            .collect();
        for id in open {
            self.reattach(&id, window, cx);
        }
        // One let go is followed again if it was shown while the machine
        // was away.
        self.sync_following(window, cx);
    }

    /// Follows open session `id` again on the same view, on its machine's
    /// daemon now, from where its events left off: the daemon stopped
    /// sending them, the machine connected again, or the app let it go
    /// and shows it again. A daemon that still
    /// has the events after that sends only those, so the view keeps its
    /// scroll position and what is unfolded. A subagent's session is
    /// observed again; a view with nothing to follow is left as it is.
    fn reattach(&mut self, id: &SessionKey, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some((daemon, epoch)) = self.ready(&id.machine) else {
            return;
        };
        // Its link stalled: the connection that takes over follows it.
        if self
            .connection(&id.machine)
            .is_some_and(|connection| connection.redial.is_some())
        {
            return;
        }
        let Some(open) = self.sessions.iter_mut().find(|open| open.id == *id) else {
            return;
        };
        if !open.accepts(&daemon) {
            open.view
                .update(cx, |view, cx| view.set_link(Link::Lost, window, cx));
            return;
        }
        let detach = open.let_go.take();
        // One listed says itself what it does, once it is followed.
        if std::mem::take(&mut open.put_off) && !open.view.read(cx).is_listed() {
            self.sidebar
                .update(cx, |sidebar, cx| sidebar.forget_live(id, cx));
        }
        if open.restored_from.is_some() {
            let shown = self.limits.is_none()
                && matches!(&self.pane, Pane::Session(view) if *view == open.view);
            self.sidebar.update(cx, |sidebar, cx| {
                if shown {
                    sidebar.set_active(None, cx);
                }
                sidebar.follow_again(id);
            });
        }
        let leave_observer = detach.is_none() && open.view.read(cx).joining_live_observer();
        open.follow = Rc::new(());
        open.view.update(cx, SessionView::detached);
        let mut attempt = FollowAttempt {
            id: id.clone(),
            epoch,
            unasked: false,
            unattended: false,
            token: Rc::clone(&open.follow),
        };
        let id = id.clone();
        let read = self.option_reads.done(&id);
        cx.spawn_in(window, async move |this, cx| {
            if let Some(read) = read {
                let _ = read.await;
            }
            // Where its events left off is known once the detach ended
            // their old subscription.
            if let Some(detach) = detach {
                detach.await;
            } else if leave_observer {
                // End the live observer's stream before taking a cursor.
                // Otherwise the attach can replay chunks also arriving live.
                if let Err(error) = daemon.detach(&id.id).await {
                    let _ = this.update_in(cx, |this, window, cx| {
                        if let Some(open) = this.following(&attempt) {
                            open.view
                                .update(cx, |view, cx| view.join_failed(&error, window, cx));
                        }
                    });
                    return;
                }
            }
            let follow = this.update_in(cx, |this, window, cx| {
                let view = this.following(&attempt)?.view.clone();
                let unattended = !this.attended(&view, cx);
                let follow =
                    view.update(cx, |view, cx| view.reattach(daemon.clone(), window, cx))?;
                Some((follow, unattended))
            });
            let Ok(Some((follow, unattended))) = follow else {
                return;
            };
            attempt.unattended = unattended && !follow.observe;
            let cursor = follow.cursor.as_ref();
            let attached = if follow.observe {
                daemon.observe(&id.id, cursor).await
            } else if attempt.unattended {
                daemon.attach_unattended(&id.id, cursor).await
            } else {
                daemon.attach(&id.id, cursor).await
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish_follow(&attempt, &daemon, attached, window, cx);
            });
        })
        .detach();
    }

    fn following(&self, attempt: &FollowAttempt) -> Option<&OpenSession> {
        self.opened(&attempt.id).filter(|open| {
            open.let_go.is_none()
                && self.is_current(&attempt.id.machine, attempt.epoch)
                && Rc::ptr_eq(&open.follow, &attempt.token)
        })
    }

    fn finish_follow(
        &mut self,
        attempt: &FollowAttempt,
        daemon: &Daemon,
        attached: Result<Attached, DaemonError>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(open) = self.following(attempt) else {
            return;
        };
        let id = &attempt.id;
        if attempt.unattended && matches!(attached, Err(DaemonError::Refused(_))) {
            self.put_off(attempt, daemon, window, cx);
            return;
        }
        if let Err(error @ (DaemonError::SessionMissing(_) | DaemonError::Refused(_))) = &attached {
            if attempt.unasked && open.view.read(cx).unsent(cx).is_none() {
                self.reopen_refused(attempt, daemon, error, window, cx);
                return;
            }
        }
        if attached.is_err()
            && open.view.read(cx).untouched_replay(cx)
            && !self
                .sessions
                .iter()
                .any(|other| other.view.read(cx).descends_from(&open.view, cx))
        {
            self.forget_session(id, window, cx);
            self.sidebar
                .update(cx, |sidebar, cx| sidebar.forget_live(id, cx));
            return;
        }
        self.attached(daemon, attempt.epoch, id, attached, window, cx);
    }

    /// Rho refused to open a session again off screen, as it does where
    /// nobody would see that a hook that blocks tools may be missing: lets
    /// it go, so showing it attaches again, with the notice, and carries on
    /// the turn a restart cut short. Until then the sidebar says it needs
    /// the person, if such a hook is why: the refusal's code is that of any
    /// session that doesn't open, so the hooks files say.
    fn put_off(
        &mut self,
        attempt: &FollowAttempt,
        daemon: &Daemon,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let id = attempt.id.clone();
        let Some(open) = self.sessions.iter_mut().find(|open| open.id == id) else {
            return;
        };
        open.let_go = Some(Task::ready(()));
        open.put_off = true;
        let view = open.view.clone();
        view.update(cx, |view, _| view.put_off());
        let is_listed = view.read(cx).is_listed();
        if is_listed {
            self.sidebar
                .update(cx, |sidebar, cx| sidebar.forget_live(&id, cx));
        }
        // It may be on screen by now.
        self.sync_following(window, cx);
        if !daemon.says_missing_hooks() {
            return;
        }
        let (daemon, cwd) = (daemon.clone(), view.read(cx).cwd().path.clone());
        let token = Rc::clone(&attempt.token);
        cx.spawn(async move |this, cx| {
            let Ok(Some(list)) = daemon.configured_hooks(Some(&cwd)).await else {
                return;
            };
            if !(missing_hooks::listed(list).iter()).any(|hook| hook.may_block) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let waits = |open: &&OpenSession| open.put_off && Rc::ptr_eq(&open.follow, &token);
                if let Some(open) = this.opened(&id).filter(waits) {
                    let put_off = open.view.read(cx).waits_in(cx);
                    this.sidebar
                        .update(cx, |sidebar, cx| sidebar.put_off(&id, put_off, cx));
                }
            });
        })
        .detach();
    }

    /// Drops a session that is gone from its daemon.
    fn session_deleted(
        &mut self,
        id: &SessionKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.forget_session(id, window, cx);
        self.forget_unsent(id);
        self.views.forget(id);
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.remove(id, cx));
        self.prs.update(cx, |prs, cx| prs.deleted(id, cx));
        if let Some(connection) = self.connection_mut(&id.machine) {
            connection.deleted.insert(id.clone());
        }
        self.refresh_sessions(&id.machine, cx);
    }

    /// Reads `machine`'s saved sessions again in the background, as they
    /// changed. A read under way goes on, and another follows it
    /// ([`Self::sessions_read`]): starting over at each change, a busy
    /// daemon's list would never land, and the sessions its leads started
    /// would each stand on their own. While changes made here are being
    /// saved, the read waits for the last ([`Self::saved`]).
    fn refresh_sessions(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(connection) = self.connection_mut(machine) else {
            return;
        };
        if connection.sessions_read != SessionsRead::Idle {
            connection.sessions_read = SessionsRead::Outdated;
        } else if connection.saving == 0 {
            self.read_sessions(machine, cx);
        }
    }

    /// `machine`'s saved sessions are asked for now: the list has what
    /// changed until now, but for changes still being saved.
    fn sessions_asked(&mut self, machine: &MachineId) {
        if let Some(connection) = self.connection_mut(machine) {
            connection.sessions_read = SessionsRead::Reading;
            connection.reread = None;
            if connection.saving == 0 {
                connection.changed.clear();
                connection.deleted.clear();
            }
        }
    }

    /// Reads `machine`'s saved sessions, and again [`relist_after`] each
    /// read while the window can be seen, until another read takes over.
    ///
    /// A list the daemon refuses is read once more after [`SESSIONS_RETRY`],
    /// and only a second refusal counts: until then the sidebar, and a
    /// session waiting to reopen, stay as they are.
    fn read_sessions(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(daemon) = self.daemon(machine).cloned() else {
            return;
        };
        let id = machine.clone();
        let task = cx.spawn(async move |this, cx| loop {
            if this.update(cx, |this, _| this.sessions_asked(&id)).is_err() {
                return;
            }
            // On the executor's clock, which tests move.
            let mut began = cx.background_executor().now();
            let mut result = daemon
                .list_sessions_by_page(|page| {
                    let _ = this.update(cx, |this, cx| this.show_page(&id, page, cx));
                })
                .await;
            if !matches!(result, Ok(_) | Err(DaemonError::Closed)) {
                cx.background_executor().timer(SESSIONS_RETRY).await;
                if this.update(cx, |this, _| this.sessions_asked(&id)).is_err() {
                    return;
                }
                began = cx.background_executor().now();
                result = daemon
                    .list_sessions_by_page(|page| {
                        let _ = this.update(cx, |this, cx| this.show_page(&id, page, cx));
                    })
                    .await;
            }
            let took = cx.background_executor().now() - began;
            let pending = this.update(cx, |this, _| {
                this.listed_for_restore(&id, result.as_ref().ok())
            });
            let wait = this.update(cx, |this, cx| {
                let (error, sessions) = match result {
                    Ok(listing) => {
                        let sessions = listing.sessions.len();
                        this.show_sessions(&id, listing, cx);
                        (None, sessions)
                    }
                    // The event pump reports the connection's end.
                    Err(DaemonError::Closed) => return None,
                    Err(error) => {
                        this.sidebar
                            .update(cx, |sidebar, cx| sidebar.list_refused(&id, cx));
                        (Some(error.to_string().into()), 0)
                    }
                };
                this.set_listing_error(&id, Listing::Sessions, error, cx);
                this.sessions_read(&id, took, cx);
                this.open_asked(cx);
                Some(relist_after(sessions, took))
            });
            if let Ok(Some(pending)) = pending {
                let _ = pending.window.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| this.reopen(pending, window, cx));
                });
            }
            let Ok(Some(wait)) = wait else {
                return;
            };
            cx.background_executor().timer(wait).await;
            // A change being saved has the list read once it is.
            let reads = this.update(cx, |this, _| {
                let saving = this.connection_mut(&id).is_none_or(|it| it.saving > 0);
                this.visibility.is_visible() && !saving
            });
            if !matches!(reads, Ok(true)) {
                return;
            }
        });
        if let Some(connection) = self.connection_mut(machine) {
            connection.sessions_task = task;
            connection.sessions_read = SessionsRead::Reading;
        }
    }

    /// Shows a page of `machine`'s list while the rest is read, unless it had
    /// a whole list already: sessions the pages so far lack would stay as they
    /// were beside them, and the whole list says it all at once. Nothing else
    /// learns of it, as a session they lack isn't gone.
    fn show_page(
        &mut self,
        machine: &MachineId,
        page: &SessionListing,
        cx: &mut Context<'_, Self>,
    ) {
        let list = self.sidebar.read(cx).list();
        if !list.has_whole_list(machine) {
            let extent = if list.has_saved(machine) {
                Extent::LaterPage
            } else {
                Extent::FirstPage
            };
            self.set_saved(machine, page.clone(), extent, cx);
            self.open_asked(cx);
        }
    }

    /// Shows `machine`'s sessions as its daemon listed them.
    fn show_sessions(
        &mut self,
        machine: &MachineId,
        listing: SessionListing,
        cx: &mut Context<'_, Self>,
    ) {
        self.listed_for_unsent(machine, &listing, cx);
        self.set_saved(machine, listing, Extent::Whole, cx);
    }

    /// Gives the sidebar `listing`, under what the user changed since it
    /// was asked for.
    fn set_saved(
        &mut self,
        machine: &MachineId,
        listing: SessionListing,
        extent: Extent,
        cx: &mut Context<'_, Self>,
    ) {
        let connection = self.connection_mut(machine);
        let (changed, deleted) =
            connection.map_or_default(|it| (it.changed.clone(), it.deleted.clone()));
        self.sidebar.update(cx, |sidebar, cx| {
            sidebar.set_saved(machine, listing, extent, &changed, &deleted, cx);
        });
    }

    /// A change the user made to `changed`, sessions of `machine`, is on its
    /// way to the daemon: the sidebar goes on showing it over the list of a
    /// read under way, and further reads wait until [`Self::saved`], given
    /// the connection's epoch, which this returns.
    fn saving(
        &mut self,
        machine: &MachineId,
        changed: impl IntoIterator<Item = SessionKey>,
    ) -> Option<u64> {
        let connection = self.connection_mut(machine)?;
        connection.changed.extend(changed);
        connection.saving += 1;
        Some(connection.epoch)
    }

    /// The daemon answered a change [`Self::saving`] began on connection
    /// `epoch`, or refused it: once none is left, its sessions are read
    /// again, which holds what it made of them.
    fn saved(&mut self, machine: &MachineId, epoch: Option<u64>, cx: &mut Context<'_, Self>) {
        if let Some(connection) = self.connection_mut(machine) {
            // A connection since then began its own count.
            if Some(connection.epoch) == epoch {
                connection.saving -= 1;
            }
        }
        self.refresh_sessions(machine, cx);
    }

    /// A read of `machine`'s saved sessions that `took` so long ended:
    /// another follows if they changed since it was asked for, or, once the
    /// daemon has rested, if it says they did or the list lacks what the
    /// one before didn't ([`Missing`]). After a connection's first list,
    /// which may take long, the daemon's word needs no rest.
    fn sessions_read(&mut self, machine: &MachineId, took: Duration, cx: &mut Context<'_, Self>) {
        let missing = self.missing(machine, cx);
        let Some(connection) = self.connection_mut(machine) else {
            return;
        };
        let read = std::mem::take(&mut connection.sessions_read);
        let first = connection.rests_until.is_none();
        connection.rests_until = Some(cx.background_executor().now() + rest_after(took));
        let lacks_more = !connection.missed.has(&missing);
        connection.missed = missing;
        if read == SessionsRead::Outdated || (first && read == SessionsRead::Stale) {
            self.refresh_sessions(machine, cx);
        } else if lacks_more || read == SessionsRead::Stale {
            self.sessions_changed(machine, cx);
        }
    }

    /// The project of the session or draft on screen, else where the last
    /// new session started. A session or draft in no project, a lead's, a
    /// scratch one or a bot's, counts as none.
    fn current_project(&self, cx: &App) -> Option<Place> {
        let on_screen = match &self.pane {
            Pane::Session(view) => {
                let view = view.read(cx);
                (!view.in_no_project(cx)).then(|| {
                    let live = view.live();
                    Place::new(live.id.machine, live.cwd)
                })
            }
            Pane::Draft(view) => {
                let draft = view.read(cx);
                (!draft.in_no_project(cx)).then(|| draft.cwd().clone())
            }
            Pane::Empty => None,
        };
        // A session whose bot its machine has yet to name, or a draft an
        // earlier run left, may be in a bot's folder.
        on_screen
            .filter(|place| !session_list::is_in_bot_folder(&place.path))
            .or_else(|| self.last_project.clone())
    }

    /// Where a new session starts: in [`Self::current_project`], else in
    /// the launch directory ([`LaunchDir`]), or in a browser this machine's
    /// home. With no project at all, in no project; a project found in a
    /// clone folder not read yet doesn't count.
    fn new_session_start(&self, cx: &App) -> Pick {
        if let Some(place) = self.current_project(cx) {
            return Pick::Folder(place);
        }
        let local = MachineId::local();
        if self.projects.read(cx).roots().next().is_none() {
            return Pick::NoProject(local);
        }
        let dir = match &self.launch.dir {
            LaunchDir::Given(dir) => Some(dir.clone()),
            LaunchDir::Default(dir) => dir.clone(),
        };
        match dir.or_else(|| self.workspaces.read(cx).home(&local)) {
            Some(dir) => Pick::Folder(Place::new(local, dir)),
            None => Pick::NoProject(local),
        }
    }

    /// Where a new session would start in no project
    /// ([`Self::new_session_start`]), `rho-ui DIR` makes DIR the first
    /// project instead, for New session to start in.
    fn first_project(&mut self, cx: &mut App) -> Option<Place> {
        let LaunchDir::Given(dir) = &self.launch.dir else {
            return None;
        };
        if !matches!(self.new_session_start(cx), Pick::NoProject(_)) {
            return None;
        }
        let root = Place::new(MachineId::local(), dir.clone());
        self.projects.update(cx, |projects, cx| {
            if projects.add(root.clone()) {
                cx.notify();
            }
        });
        Some(root)
    }

    /// The project the sidebar's filter keeps to, on a machine still there.
    fn filtered_project(&self, cx: &App) -> Option<Place> {
        self.sidebar
            .read(cx)
            .filtered_project()
            .cloned()
            .filter(|project| self.machines.read(cx).get(&project.machine).is_some())
    }

    /// Shows a draft for a new session and opens the session right away;
    /// see [`DraftView`]. The project window opens over it, its search on
    /// the project the draft is in, so Enter keeps it. Not with the sidebar
    /// filtered to one project, nor with the first project `rho-ui DIR`
    /// makes ([`Self::first_project`]), either of which the draft starts
    /// in; nor with no project yet to pick, nor while the draft's machine
    /// sets up, whose onboarding shows in the draft's place.
    pub(crate) fn new_session(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let start = self.filtered_project(cx).or_else(|| self.first_project(cx));
        let skip_window = start.is_some();
        self.new_draft(Kind::Session, None, start, window, cx);
        if !skip_window {
            self.choose_draft_project(window, cx);
        }
    }

    /// Opens the project window over the draft on screen, unless its
    /// machine sets up, whose onboarding shows in the draft's place.
    fn choose_draft_project(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Pane::Draft(view) = &self.pane else {
            return;
        };
        let machine = &view.read(cx).cwd().machine;
        if self.onboarding.read(cx).journey(machine).is_none() {
            view.update(cx, |draft, cx| draft.choose_project(window, cx));
        }
    }

    /// Shows a draft for a new session in the project of the session or
    /// draft on screen, with no project window: the session title bar's
    /// project does.
    fn new_session_here(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.new_draft(Kind::Session, None, None, window, cx);
    }

    /// Shows a draft for a new lead and opens its session right away, with
    /// the project window over it to pick the lead's projects, as for a new
    /// session.
    fn new_lead(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.new_draft(Kind::Lead, None, None, window, cx);
        self.choose_draft_project(window, cx);
    }

    /// Shows a draft of `kind` and opens its session right away, on
    /// `runtime`, or what the machine starts sessions on, in `start` if given, else where a new session starts
    /// ([`Self::new_session_start`]): a lead's on that machine. An empty
    /// draft reused moves to `start`.
    fn new_draft(
        &mut self,
        kind: Kind,
        runtime: Option<Runtime>,
        start: Option<Place>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // A clone or a folder made since the last New session is a project
        // now, for a session to start in or a lead to work in.
        for connection in &self.connections {
            self.find_projects(&connection.machine, cx);
        }
        let fresh = start
            .clone()
            .map_or_else(|| self.new_session_start(cx), Pick::Folder);
        // An empty draft of the kind on screen is reused, so its settings
        // survive, unless it is in no project and a new session starts
        // elsewhere: in a project, or on another machine; or it continues
        // another lead. One with a message is left for the sidebar,
        // in place of the new one.
        if let Pane::Draft(view) = &self.pane {
            let draft = view.read(cx);
            let replace_scratch = draft.no_project_root(cx) == Some(Root::Scratch)
                && fresh != Pick::NoProject(draft.cwd().machine.clone());
            let wanted = runtime.unwrap_or_else(|| {
                draft::starts_on(kind, fresh.machine(), self.rho_settings.read(cx), cx)
            });
            let same_runtime = draft.runtime() == wanted;
            if draft.kind() == kind
                && !draft.has_message(cx)
                && !replace_scratch
                && same_runtime
                && !draft.continues()
            {
                let view = view.clone();
                if let Some(start) = start {
                    view.update(cx, |draft, cx| draft.move_to_project(start, window, cx));
                }
                self.show(Pane::Draft(view), window, cx);
                return;
            }
        }
        self.make_draft(kind, runtime, fresh, window, cx);
    }

    /// Starts a session in `cwd` whose first message is `text`, as
    /// Settings → Agents' New agent… does, and shows it. It runs on rho's
    /// own loop whatever new sessions start on: the message is one of rho's
    /// commands.
    pub(crate) fn new_session_sending(
        &mut self,
        cwd: Place,
        text: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let (rho, start) = (Some(Runtime::Rho), Pick::Folder(cwd));
        let view = self.make_draft(Kind::Session, rho, start, window, cx);
        view.update(cx, |draft, cx| {
            draft.send_command_in_checkout(text, window, cx);
        });
    }

    /// Shows a new draft of `kind` in `start`, a lead's on its machine, and
    /// opens its session right away, on `runtime`, or what the machine
    /// starts sessions on.
    fn make_draft(
        &mut self,
        kind: Kind,
        runtime: Option<Runtime>,
        start: Pick,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Entity<DraftView> {
        let view = self.register_draft(kind, runtime, start, None, window, cx);
        self.open_draft_session(&view, window, cx);
        self.show(Pane::Draft(view.clone()), window, cx);
        view
    }

    /// Shows a draft on `runtime` for what goes on from `lost`, whose
    /// conversation it lost: a session in the same project, or for a lead, a
    /// lead in the same folder, where its brief is, with the same projects
    /// and in the same mode.
    fn start_fresh(
        &mut self,
        lost: &Entity<SessionView>,
        runtime: Runtime,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if lost.read(cx).agent_kind() != Some(Kind::Lead) {
            self.new_draft(Kind::Session, Some(runtime), None, window, cx);
            return;
        }
        let (lead, projects) = {
            let lost = lost.read(cx);
            let lead = Continued {
                folder: lost.cwd().clone(),
                runtime,
                mode: lost.permission_mode(cx),
            };
            (lead, lost.added_dirs().to_vec())
        };
        let machine = lead.folder.machine.clone();
        let projects = projects
            .into_iter()
            .map(|dir| {
                let place = Place::new(machine.clone(), dir);
                WorkspaceRef::new(&self.workspaces, &place, cx).index()
            })
            .collect();
        let start = Pick::NoProject(machine);
        let view = self.register_draft(Kind::Lead, Some(runtime), start, None, window, cx);
        // Before its session opens, which opens in the mode.
        view.update(cx, |draft, cx| {
            draft.continue_lead(lead, projects, window, cx);
        });
        self.open_draft_session(&view, window, cx);
        self.show(Pane::Draft(view), window, cx);
    }

    fn register_draft(
        &mut self,
        kind: Kind,
        runtime: Option<Runtime>,
        start: Pick,
        recovered: Option<Entity<ComposerState>>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Entity<DraftView> {
        let (workspaces, projects, machines) = (&self.workspaces, &self.projects, &self.machines);
        let auths = self.auths.clone();
        let rho_settings = self.rho_settings.clone();
        let configured = self.configured.clone();
        let view = cx.new(|cx| {
            match kind {
                Kind::Session => DraftView::new(
                    (start, recovered),
                    workspaces,
                    projects,
                    machines,
                    auths,
                    window,
                    cx,
                ),
                Kind::Lead => DraftView::new_lead(
                    start.machine().clone(),
                    workspaces,
                    projects,
                    machines,
                    auths,
                    window,
                    cx,
                ),
            }
            .with_rho_settings(rho_settings, cx)
            .with_hooks(&configured, cx)
        });
        let subscriptions = [
            cx.subscribe_in(
                &view,
                window,
                |this, draft, event: &DraftEvent, window, cx| match event {
                    DraftEvent::Start { session, prompt } => {
                        let cwd = draft.read(cx).cwd().clone();
                        this.start_session(
                            draft,
                            (**session).clone(),
                            &cwd,
                            prompt.clone(),
                            window,
                            cx,
                        );
                    }
                    DraftEvent::StartIn { settings, prompt } => {
                        this.start_in(draft, Rc::clone(settings), prompt.clone(), window, cx);
                    }
                    DraftEvent::OpenSession => this.open_draft_session(draft, window, cx),
                    DraftEvent::OpenSetup => {
                        let (machine, stuck) = {
                            let draft = draft.read(cx);
                            let stuck = Stuck {
                                agents: draft.agents(cx),
                                mode: draft.own_mode(cx),
                            };
                            (draft.cwd().machine.clone(), stuck)
                        };
                        this.onboarding.update(cx, |onboarding, cx| {
                            onboarding.reopen(&machine, stuck, window, cx);
                        });
                    }
                },
            ),
            // A listed draft's row follows its message and project.
            cx.observe(&view, |this, _, cx| this.sync_drafts(cx)),
        ];
        self.drafts.push(OpenDraft {
            id: DraftId::generate(),
            view: view.clone(),
            standing: Standing::New,
            _subscriptions: subscriptions,
        });
        if let Some(runtime) = runtime {
            view.update(cx, |draft, cx| draft.pick_runtime(runtime, window, cx));
        }
        view
    }

    /// A discarded first session or removed machine can't own the message
    /// any more. Don't create another session until the person sends again.
    fn recover_upload(
        &mut self,
        composer: Entity<ComposerState>,
        start: Pick,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Entity<DraftView> {
        let view = self.register_draft(Kind::Session, None, start, Some(composer), window, cx);
        view.update(cx, |draft, cx| {
            draft.fail(
                "The destination changed. Check the conversation and choose where to send again."
                    .into(),
                cx,
            );
        });
        self.leave_draft(&view, cx);
        self.sync_drafts(cx);
        // Before its old owner's copy goes.
        self.save_unsent(cx);
        view
    }

    /// Shows the draft `id` the sidebar lists.
    fn open_draft(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<'_, Self>) {
        let view = self
            .drafts
            .iter()
            .find(|open| open.view.entity_id() == id)
            .map(|open| open.view.clone());
        if let Some(view) = view {
            self.show(Pane::Draft(view), window, cx);
        }
    }

    fn open_clone(&self, id: EntityId, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(view) = self
            .projects
            .read(cx)
            .clones()
            .iter()
            .find(|view| view.entity_id() == id)
            .cloned()
        {
            crate::project_picker::AddProject::show(&view, window, cx);
        }
    }

    pub(crate) fn project_added(
        &mut self,
        place: Place,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.make_draft(Kind::Session, None, Pick::Folder(place), window, cx);
    }

    /// The user left `draft`. With a message, it stays, listed in the
    /// sidebar as the one left last; without, it goes, and with it its
    /// session.
    fn leave_draft(&mut self, draft: &Entity<DraftView>, cx: &App) {
        let Some(ix) = self.drafts.iter().position(|open| open.view == *draft) else {
            return;
        };
        if self.drafts[ix].standing == Standing::Discarded {
            return;
        }
        let mut open = self.drafts.remove(ix);
        if draft.read(cx).has_message(cx) {
            open.standing = Standing::Listed;
            self.drafts.push(open);
        }
    }

    /// Lists the drafts left with a message in the sidebar, the one left
    /// last on top.
    fn sync_drafts(&mut self, cx: &mut Context<'_, Self>) {
        self.note_unsent(cx);
        let shown = match &self.pane {
            Pane::Draft(view) => Some(view.entity_id()),
            Pane::Empty | Pane::Session(_) => None,
        };
        let rows = self
            .drafts
            .iter()
            .rev()
            .filter(|open| open.standing == Standing::Listed)
            .map(|open| {
                let draft = open.view.read(cx);
                DraftRow::new(
                    open.view.entity_id().as_u64(),
                    draft.kind(),
                    draft.cwd().clone(),
                    draft.title(cx).map(|title| title.as_str().into()),
                    draft.workspace_index(),
                    draft.added_indices(cx),
                    draft.runtime().external(),
                )
            })
            .collect();
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_drafts(rows, shown, cx));
    }

    /// `machine`'s drafts.
    fn drafts_on(&self, machine: &MachineId, cx: &App) -> Vec<Entity<DraftView>> {
        self.drafts
            .iter()
            .filter(|open| open.view.read(cx).cwd().machine == *machine)
            .map(|open| open.view.clone())
            .collect()
    }

    /// Lets `machine`'s drafts' sessions go with the connection that held
    /// them, and asks again for each: it opens once the machine connects,
    /// and fails as not connected if it won't. Their messages stay.
    fn restart_drafts(
        &mut self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        for draft in self.drafts_on(machine, cx) {
            draft.update(cx, DraftView::disconnected);
            self.open_draft_session(&draft, window, cx);
        }
    }

    /// Drops `machine`'s drafts, as it is gone from the settings.
    fn drop_drafts(
        &mut self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.drop_discarded(machine, window, cx);
        let gone = self.drafts_on(machine, cx);
        for draft in &gone {
            if let Some(prompt) = draft.read(cx).recoverable(cx) {
                self.recover_upload(prompt, Pick::NoProject(MachineId::local()), window, cx);
                self.forget_unsent_draft(draft);
            }
        }
        self.drafts.retain(|open| !gone.contains(&open.view));
        if matches!(&self.pane, Pane::Draft(view) if gone.contains(view)) {
            self.replace_pane(Pane::Empty, window, cx);
        } else {
            self.sync_drafts(cx);
        }
    }

    /// Collapses the sidebar to its rail, or opens it again. The keyboard
    /// stays where it is, unless it was in the sidebar's search or list,
    /// which collapsing hides: then it goes to the main pane.
    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.sidebar.read(cx).is_over() {
            self.uncover(window, cx);
            return;
        }
        let had_keyboard = self.sidebar.read(cx).has_keyboard(window, cx);
        let collapsed = self.sidebar.update(cx, SidebarView::toggle_collapsed);
        if collapsed && had_keyboard {
            self.focus_pane(window, cx);
        }
        if self.sidebar.read(cx).is_over() {
            if PanelLayout::is_over(cx) {
                PanelLayout::toggle(cx);
            }
            window.focus(&self.over_focus, cx);
        }
        // The sidebar's width is laid out here.
        cx.notify();
    }

    /// Collapses the sidebar or hides the right panel, or brings it back, as
    /// a row `row` rems wide leaves the main pane its room
    /// ([`window_fit`]), letting go of the holds that keep nothing open, or
    /// of all once the window narrows. The keyboard leaves what goes for the main pane, as
    /// when the user collapses it. It runs on every frame, so it changes the
    /// sidebar and the panel, which notifies, only when they change.
    fn fit_sides(&mut self, row: f32, window: &mut Window, cx: &mut Context<'_, Self>) {
        if Room::of(window) == Room::Page {
            self.row = Some(row);
            return;
        }
        let narrowed = self.row.is_some_and(|last| row < last);
        // A side the window's resize pushes out or lets back is there at
        // once, as the resize moves everything; one that makes room for the
        // other the user opened or shut moves with it.
        let pace = if self.row == Some(row) {
            Pace::Moves
        } else {
            Pace::Jumps
        };
        self.row = Some(row);
        let loose = window_fit::loose(row, self.sidebar.read(cx).side(cx), PanelLayout::side(cx));
        if narrowed || loose.sidebar {
            self.sidebar.update(cx, |sidebar, _| sidebar.release());
        }
        if narrowed || loose.panel {
            PanelLayout::release(cx);
        }
        let sidebar = self.sidebar.read(cx);
        let pushes = window_fit::push(row, sidebar.side(cx), PanelLayout::side(cx));
        let sidebar_goes = pushes.sidebar == Push::Pushed
            && !sidebar.is_collapsed()
            && sidebar.has_keyboard(window, cx);
        let panel_goes = pushes.panel == Push::Pushed
            && PanelLayout::get(cx)
            && self.panel.read(cx).has_keyboard(window, cx);
        if sidebar_goes || panel_goes {
            self.focus_pane(window, cx);
        }
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.push(pushes.sidebar, pace, cx));
        PanelLayout::push(pushes.panel, pace, cx);
    }

    /// The most the open sidebar may take of a row `row` rems wide, leaving
    /// the main pane [`MIN_PANE_REMS`] beside the right panel.
    fn sidebar_room(&self, row: f32, cx: &App) -> f32 {
        let sidebar = self.sidebar.read(cx).width(cx).0;
        let panel = if PanelLayout::get(cx) {
            PanelLayout::width(row, sidebar, cx).0
        } else {
            0.
        };
        row - panel - MIN_PANE_REMS
    }

    /// Find, where no session view has the keyboard (a session view opens
    /// its own find bar): the open session's find bar, or with none open,
    /// the sidebar's search, which finds sessions.
    fn find(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let (None, Pane::Session(view)) = (&self.limits, &self.pane) {
            let view = view.clone();
            self.uncover(window, cx);
            view.update(cx, |view, cx| view.open_find(window, cx));
            return;
        }
        self.filter_sessions(window, cx);
    }

    /// Goes to the turn `beside` the one on screen, as from the command
    /// palette, where no session view has the keyboard.
    fn step_turn(&mut self, beside: Beside, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let (None, Pane::Session(view)) = (&self.limits, &self.pane) {
            let view = view.clone();
            self.uncover(window, cx);
            view.update(cx, |view, cx| view.step_turn(beside, window, cx));
        }
    }

    /// Goes to the next of what waits for the user, as [`Self::step_turn`]
    /// goes to a turn.
    fn go_to_waiting(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let (None, Pane::Session(view)) = (&self.limits, &self.pane) {
            let view = view.clone();
            self.uncover(window, cx);
            view.update(cx, |view, cx| view.go_to_waiting(By::Pointer, window, cx));
        }
    }

    fn filter_sessions(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.sidebar.read(cx).is_collapsed() {
            self.toggle_sidebar(window, cx);
        }
        (self.sidebar).update(cx, |sidebar, cx| sidebar.focus_search(window, cx));
    }

    /// Opens the palette that searches every connected machine's saved
    /// sessions, with `query` typed in it.
    fn search_sessions(&mut self, query: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        let machines = self
            .connections
            .iter()
            .filter_map(|connection| Some((connection.machine.clone(), connection.daemon.clone()?)))
            .collect();
        let (labels, workspaces) = (self.machines.clone(), self.workspaces.clone());
        let Some(view) = session_search::open(machines, labels, workspaces, query, window, cx)
        else {
            return;
        };
        // The subscription goes with the palette's view, when it closes.
        cx.subscribe_in(&view, window, |this, _, hit: &OpenHit, window, cx| {
            window.close_dialog(cx);
            this.open_hit(hit.clone(), window, cx);
        })
        .detach();
    }

    /// Opens the session a search found, with the find bar on its match.
    fn open_hit(&mut self, hit: OpenHit, window: &mut Window, cx: &mut Context<'_, Self>) {
        let OpenHit {
            key,
            cwd,
            title,
            kind,
            query,
            at,
        } = hit;
        self.open_from_screen(&key, window, cx, |this, window, cx| {
            this.open_session(key.clone(), cwd, title, kind, window, cx);
        });
        if let Some(view) = self.opened(&key).map(|open| open.view.clone()) {
            view.update(cx, |view, cx| view.find_at(&query, at, window, cx));
        }
    }

    /// The draft whose session is `id`.
    fn draft_with(&self, id: &SessionKey, cx: &App) -> Option<Entity<DraftView>> {
        self.drafts
            .iter()
            .find(|open| open.view.read(cx).session_key().as_ref() == Some(id))
            .map(|open| open.view.clone())
    }

    /// Opens the session for `draft` and follows it. The draft takes the
    /// session before the attach is sent, so the events that follow the
    /// attach always have somewhere to go. While its machine connects, the
    /// draft waits, and [`Self::connected`] opens it. While rho's settings
    /// are read there, it waits too: they say whether the session trusts its
    /// project's hooks, and whether it starts on an agent remembered there. A
    /// draft asleep needs none until it is shown ([`DraftView::wake`]).
    fn open_draft_session(
        &mut self,
        draft: &Entity<DraftView>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if draft.read(cx).asleep() {
            return;
        }
        let (cwd, request) = draft.read(cx).request();
        let machine = cwd.machine.clone();
        let Some((daemon, epoch)) = self.ready(&machine) else {
            let machines = self.machines.read(cx);
            if machines.status(&machine) == Some(&MachineStatus::Connecting) {
                return;
            }
            let label = machines.label(&machine);
            draft.update(cx, |draft, cx| {
                draft.fail(format!("Not connected to {label}"), cx);
            });
            return;
        };
        let reading = self
            .rho_settings
            .update(cx, |settings, _| settings.reading(&machine));
        if let Some(read) = reading {
            let draft = draft.downgrade();
            cx.spawn_in(window, async move |this, cx| {
                let _ = read.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    let waiting = draft.upgrade().filter(|draft| {
                        this.is_current(&machine, epoch) && draft.read(cx).awaits(request)
                    });
                    if let Some(draft) = waiting {
                        this.open_draft_session(&draft, window, cx);
                    }
                });
            })
            .detach();
            return;
        }
        draft.update(cx, |draft, cx| draft.settle_runtime(window, cx));
        let opening = self.opening(draft.read(cx), /*first*/ None, cx);
        let restored = draft.read(cx).restored_settings();
        let draft = draft.downgrade();
        // Read before the request goes: a change on its way reads as
        // outdated, and the draft opens another.
        let hook_trust = self.rho_settings.read(cx).hook_switch(&machine).trust();
        cx.spawn_in(window, async move |this, cx| {
            let opened = match opening.open(&daemon, &cwd.path).await {
                Ok((setup, dir)) => {
                    let mut session = Session::from_setup(setup);
                    if let Some(settings) = restored {
                        settings.give(&daemon, &mut session).await;
                    }
                    Ok((session, dir))
                }
                Err(error) => Err(error),
            };
            let opened = this.update_in(cx, |this, window, cx| {
                // A draft dropped meanwhile, or moved to another project,
                // leaves the session unfollowed, and the daemon discards one
                // that saved nothing.
                let draft = draft.upgrade().filter(|draft| {
                    this.is_current(&machine, epoch) && draft.read(cx).awaits(request)
                })?;
                match opened {
                    Ok((session, dir)) => {
                        this.opened_in(&opening, &machine, &dir, cx);
                        let id = SessionKey::new(machine.clone(), session.id().clone());
                        let daemon = daemon.clone();
                        let opened = (session, hook_trust);
                        draft.update(cx, |draft, cx| draft.open(daemon, opened, dir, window, cx));
                        Some(id)
                    }
                    Err(error) => {
                        draft.update(cx, |draft, cx| draft.refuse(error, window, cx));
                        None
                    }
                }
            });
            let Ok(Some(id)) = opened else {
                return;
            };
            let attached = daemon.attach(&id.id, None).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.attached(&daemon, epoch, &id, attached, window, cx);
            });
        })
        .detach();
    }

    /// Hands the answer to an attach made on connection `epoch` to whoever
    /// holds session `id` now: its draft, or its view once the first
    /// message was sent. With neither left, nothing follows the session,
    /// so the daemon is told. An answer from a connection that ended since
    /// is dropped: the views outlive it, and the next connection follows
    /// them again. A session a view or draft follows has its pull requests
    /// listed again ([`PullRequests::followed`]).
    fn attached(
        &mut self,
        daemon: &Daemon,
        epoch: u64,
        id: &SessionKey,
        attached: Result<Attached, DaemonError>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.is_current(&id.machine, epoch) {
            return;
        }
        let missing = matches!(attached, Err(DaemonError::SessionMissing(_)));
        let followed = attached.is_ok();
        if let Some(draft) = self.draft_with(id, cx) {
            draft.update(cx, |draft, cx| draft.attached(attached, window, cx));
        } else if let Some(open) = self.opened(id) {
            let view = open.view.clone();
            view.update(cx, |view, cx| view.attached(attached, window, cx));
            if followed && matches!(&self.pane, Pane::Session(active) if *active == view) {
                self.remember_session(cx);
            }
            if let Some(cwd) = view.read(cx).lost_first_session().filter(|_| missing) {
                if let Some(prompt) = view.update(cx, |view, cx| view.recover_upload(window, cx)) {
                    let shown = matches!(&self.pane,Pane::Session(active) if *active==view);
                    let on_message = view.read(cx).on_message(window, cx);
                    self.forget_session(id, window, cx);
                    self.sidebar
                        .update(cx, |sidebar, cx| sidebar.remove(id, cx));
                    let recovered = self.recover_upload(prompt, Pick::Folder(cwd), window, cx);
                    self.forget_unsent(id);
                    if shown && on_message {
                        self.replace_pane(Pane::Draft(recovered), window, cx);
                    } else if shown {
                        self.replace_pane_quietly(Pane::Draft(recovered), window, cx);
                    }
                }
            }
        } else {
            if followed {
                let (daemon, id) = (daemon.clone(), id.id.clone());
                cx.spawn(async move |_, _| {
                    let _ = daemon.detach(&id).await;
                })
                .detach();
            }
            return;
        }
        if followed {
            self.prs.update(cx, |prs, cx| prs.followed(id, cx));
        }
    }

    /// Starts `draft`'s first message, `prompt`, in a session of its own,
    /// as [`Self::opening`] says: for a session's draft, in a new worktree
    /// of its directory, or in no project, in a scratch folder named from
    /// `prompt`; for a lead's, as a lead in a folder named so, reaching the
    /// projects its draft picked. Opens it, gives it `settings`, the draft
    /// session's own and its choice for the sessions it starts, follows it,
    /// then shows it and sends `prompt`. Until then the draft stays, with
    /// its own session, so a failure leaves it as it was: only a session
    /// that starts keeps its worktree, and a folder made for it goes again
    /// while it is empty.
    fn start_in(
        &mut self,
        draft: &Entity<DraftView>,
        settings: Rc<DraftSettings>,
        prompt: Prompt,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let cwd = draft.read(cx).cwd().clone();
        let machine = cwd.machine.clone();
        let opening = self.opening(draft.read(cx), Some(&prompt), cx);
        let Some((daemon, epoch)) = self.ready(&machine) else {
            draft.update(cx, |draft, cx| {
                draft.launch_failed("Reconnect and send again.".to_owned(), window, cx);
            });
            return;
        };
        let draft = draft.downgrade();
        cx.spawn_in(window, async move |this, cx| {
            let opened = async {
                let (setup, dir) = opening.open(&daemon, &cwd.path).await?;
                let mut session = Session::from_setup(setup);
                let id = session.id().clone();
                // Nothing follows the session yet, so its events about these
                // changes go nowhere; the answers carry the settings.
                let attached = match settings.give(&daemon, &mut session).await {
                    Ok(()) => {
                        // Held first: the replay may beat the attach's answer.
                        // With no connection to hold it, there is none to use.
                        let held = this.update(cx, |this, _| {
                            if !this.is_current(&machine, epoch) {
                                return None;
                            }
                            let connection = this.connection_mut(&machine)?;
                            connection.starting.push(session);
                            Some(())
                        });
                        match held {
                            Ok(Some(())) => daemon.attach(&id, None).await,
                            Ok(None) | Err(_) => Err(DaemonError::Closed),
                        }
                    }
                    Err(error) => Err(error),
                };
                Ok::<_, OpenFailed>((id, dir, attached))
            }
            .await;
            let abandoned = this.update_in(cx, |this, window, cx| {
                let draft = draft
                    .upgrade()
                    .filter(|draft| {
                        this.is_current(&machine, epoch) && draft.read(cx).launching(&settings)
                    })
                    .filter(|draft| {
                        draft.update(cx, |draft, cx| draft.keep_launch(&prompt, window, cx))
                    });
                let opened = opened.map(|(id, dir, attached)| {
                    let held = this
                        .connection_mut(&machine)
                        .and_then(|connection| connection.take_starting(&id));
                    (held, id, dir, attached)
                });
                match (opened, draft) {
                    (Ok((Some(mut session), _, dir, Ok(attached))), Some(draft)) => {
                        this.opened_in(&opening, &machine, &dir, cx);
                        let cwd = Place::new(machine.clone(), attached.workspace());
                        session.attached(attached);
                        this.start_session(&draft, session, &cwd, prompt, window, cx);
                        None
                    }
                    (Ok((_, id, dir, attached)), draft) => {
                        // Not wanted, or not set up: unfollowed and unsaved,
                        // the daemon discards it, and its clean worktree.
                        let daemon = daemon.clone();
                        cx.spawn(async move |_, _| {
                            let _ = daemon.detach(&id).await;
                        })
                        .detach();
                        if let (Err(error), Some(draft)) = (attached, draft) {
                            draft.update(cx, |draft, cx| draft.launch_failed(error, window, cx));
                        }
                        Some(dir)
                    }
                    (Err(error), Some(draft)) => {
                        draft.update(cx, |draft, cx| draft.launch_failed(error, window, cx));
                        None
                    }
                    (Err(_), None) => None,
                }
            });
            // A folder made for a session that won't use it goes while it
            // is empty.
            if let Ok(Some(dir)) = abandoned {
                opening.unmake(&dir).await;
            }
        })
        .detach();
    }

    /// Opens `draft`'s session, which works in `cwd`, in its own view, in
    /// place of the draft, and sends `prompt` as its first. It shows if the
    /// draft did: a worktree's session may start after the user moved on.
    fn start_session(
        &mut self,
        draft: &Entity<DraftView>,
        session: Session,
        cwd: &Place,
        prompt: Prompt,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let shown = matches!(&self.pane, Pane::Draft(view) if view == draft);
        let Some(daemon) = self.daemon(&cwd.machine).cloned() else {
            draft.update(cx, |draft, cx| {
                draft.fail("Reconnect and send again.".into(), cx);
            });
            self.sync_drafts(cx);
            return;
        };
        // The project, not a worktree the daemon added in it; a session in
        // no project leaves the last one.
        if !draft.read(cx).in_no_project(cx) {
            self.last_project = Some(draft.read(cx).cwd().clone());
        }
        let started = self.drafts.iter().find(|open| open.view == *draft);
        let started = started.map(|open| (open.id.clone(), draft.read(cx).saved(cx)));
        let view = self.open_new_session(daemon, cwd, session, prompt, window, cx);
        if let Some(open) = self.sessions.iter_mut().find(|open| open.view == view) {
            open.draft = started;
        }
        self.drafts.retain(|open| open.view != *draft);
        if shown {
            self.replace_pane(Pane::Session(view), window, cx);
        } else {
            self.sync_drafts(cx);
        }
    }

    /// Deletes a saved session in its daemon, then drops it here.
    fn delete_session(&mut self, id: SessionKey, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(daemon) = self.daemon(&id.machine).cloned() else {
            self.not_connected(&id.machine, "Couldn't delete the session", window, cx);
            return;
        };
        // The daemon refuses to delete a session a client follows, so that
        // one open in another client survives. This client lets go first.
        let open = self.opened(&id).is_some();
        let deleting = self.opened(&id).map(|open| {
            open.view.update(cx, SessionView::detached);
            Rc::clone(&open.deletion)
        });
        cx.spawn_in(window, async move |this, cx| {
            if open {
                let _ = daemon.detach(&id.id).await;
            }
            let result = daemon.delete_session(&id.id).await;
            drop(deleting);
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(()) => this.session_deleted(&id, window, cx),
                Err(error) => {
                    failure::tell("Couldn't delete the session", error.to_string(), window, cx);
                    // Its view no longer follows it: follow it again.
                    this.reattach(&id, window, cx);
                }
            });
        })
        .detach();
    }

    /// Saves `title` as session `id`'s title in its daemon, then reads the
    /// saved list again: it holds the new title, or on failure the old one,
    /// which the sidebar showed before the rename. While the machine isn't
    /// connected the user is told, and the sidebar keeps the old title.
    /// Either failure opens the row's box again with `title`.
    fn rename_session(
        &mut self,
        id: SessionKey,
        title: SharedString,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(daemon) = self.daemon(&id.machine).cloned() else {
            self.not_connected(&id.machine, "Couldn't rename the session", window, cx);
            self.sidebar.update(cx, |sidebar, cx| {
                sidebar.rename_failed(&id, title, window, cx);
            });
            return;
        };
        let epoch = self.saving(&id.machine, [id.clone()]);
        cx.spawn_in(window, async move |this, cx| {
            let result = daemon.rename_session(&id.id, &title).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = result {
                    failure::tell("Couldn't rename the session", error.to_string(), window, cx);
                    // An open session's own title comes back over the new
                    // one, which the saved list alone wouldn't replace.
                    let live = this.opened(&id).map(|open| open.view.read(cx).live());
                    this.sidebar.update(cx, |sidebar, cx| {
                        if let Some(live) = live.filter(|_| sidebar.list().is_live(&id)) {
                            sidebar.set_live(live, cx);
                        }
                        sidebar.rename_failed(&id, title, window, cx);
                    });
                }
                this.saved(&id.machine, epoch, cx);
            });
        })
        .detach();
    }

    /// Tells session `id`'s daemon that the user saw it. A failure, or a
    /// machine not connected, says nothing to the user: a row whose Done
    /// that cleared shows it again, as its daemon still says, and a
    /// connection that was gone has the daemon told once it is back.
    fn see_session(&self, id: &SessionKey, sight: Sight, cx: &mut Context<'_, Self>) {
        let Some(daemon) = self.daemon(&id.machine).cloned() else {
            self.sidebar.update(cx, |sidebar, cx| {
                sidebar.unheard_seen(id, sight, Retry::Reconnected, cx);
            });
            return;
        };
        let id = id.clone();
        cx.spawn(async move |this, cx| {
            let Err(error) = daemon.see_session(&id.id).await else {
                return;
            };
            let retry = if error.lost_answer() {
                Retry::Reconnected
            } else {
                Retry::No
            };
            let _ = this.update(cx, |this, cx| {
                this.sidebar.update(cx, |sidebar, cx| {
                    sidebar.unheard_seen(&id, sight, retry, cx);
                });
            });
        })
        .detach();
    }

    /// Saves each of `marks`, a session's mark, for sessions of one family,
    /// in their daemons, a family whose sessions run on several machines in
    /// each, one after another, then lists each machine's sessions again:
    /// the list holds each mark as the daemon stamped it, or, from the first
    /// the daemon refused on, the one the session had, and the user is told
    /// why. The marks stand over a list still being read. A machine not
    /// connected, the user is told, and the sidebar keeps the marks it had.
    fn mark_sessions(
        &mut self,
        marks: Vec<(SessionKey, Marking)>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let mut by_machine: Vec<(MachineId, Vec<(SessionKey, Marking)>)> = Vec::new();
        for (id, mark) in marks {
            match by_machine
                .iter_mut()
                .find(|(machine, _)| *machine == id.machine)
            {
                Some((_, marks)) => marks.push((id, mark)),
                None => by_machine.push((id.machine.clone(), vec![(id, mark)])),
            }
        }
        for (machine, marks) in by_machine {
            self.mark_on(&machine, marks, window, cx);
        }
    }

    /// [`Self::mark_sessions`]' marks of sessions on `machine`.
    fn mark_on(
        &mut self,
        machine: &MachineId,
        marks: Vec<(SessionKey, Marking)>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let title = CANT_MOVE;
        let Some(daemon) = self.daemon(machine).cloned() else {
            self.not_connected(machine, title, window, cx);
            return;
        };
        let epoch = self.saving(machine, marks.iter().map(|(id, _)| id.clone()));
        let (answered, answer) = oneshot::channel();
        let before =
            (self.connection_mut(machine)).and_then(|connection| connection.marked.replace(answer));
        let machine = machine.clone();
        cx.spawn_in(window, async move |this, cx| {
            let _answered = answered;
            if let Some(before) = before {
                let _ = before.await;
            }
            let mut result = Ok(());
            for (id, mark) in marks {
                result = match mark {
                    Marking::As(mark) => daemon.mark_session(&id.id, mark).await,
                    Marking::PinnedAt(place) => daemon.pin_session_at(&id.id, place).await,
                };
                if result.is_err() {
                    break;
                }
            }
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = result {
                    failure::tell(title, error.to_string(), window, cx);
                }
                this.saved(&machine, epoch, cx);
            });
        })
        .detach();
    }

    /// Tells the user that what `title` names needs `machine`'s daemon,
    /// which isn't connected: its saved sessions stay listed after the
    /// connection drops, and their rows still offer to open, rename, pin,
    /// move and delete them.
    fn not_connected(
        &self,
        machine: &MachineId,
        title: &'static str,
        window: &mut Window,
        cx: &mut App,
    ) {
        let label = self.machines.read(cx).label(machine);
        failure::tell(title, format!("Not connected to {label}"), window, cx);
    }

    /// Drops the open sessions `which` picks; the right panel closes the
    /// tabs of the side chats among them.
    fn drop_sessions(
        &mut self,
        which: impl Fn(&OpenSession, &App) -> bool,
        cx: &mut Context<'_, Self>,
    ) {
        let (dropped, kept): (Vec<OpenSession>, Vec<OpenSession>) =
            std::mem::take(&mut self.sessions)
                .into_iter()
                .partition(|open| which(open, cx));
        self.sessions = kept;
        for open in dropped.iter().filter(|open| open.put_off) {
            self.sidebar
                .update(cx, |sidebar, cx| sidebar.forget_live(&open.id, cx));
        }
        let dropped: Vec<Entity<SessionView>> = dropped.into_iter().map(|open| open.view).collect();
        self.panel
            .update(cx, |panel, cx| panel.close_side_chats(&dropped, cx));
    }

    /// Drops the open session `id`, if any, with the subagents' sessions
    /// and side chats opened under it, and empties the pane if it showed
    /// one of them. The right panel closes the side chats' tabs.
    fn forget_session(&mut self, id: &SessionKey, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(closed) = self.opened(id).map(|open| open.view.clone()) else {
            return;
        };
        self.drop_sessions(
            |open, cx| open.view == closed || open.view.read(cx).descends_from(&closed, cx),
            cx,
        );
        let gone = match &self.pane {
            Pane::Session(view) => !self.sessions.iter().any(|open| open.view == *view),
            Pane::Empty | Pane::Draft(_) => false,
        };
        if gone {
            self.empty_pane(window, cx);
        }
        cx.notify();
    }

    /// Follows the session on screen again if the app let it go, and lets
    /// go of each one off screen that can go (see
    /// [`SessionView::can_let_go`]), so its daemon can unload it. One let go
    /// keeps its view while it is among the last shown ([`views`]), and
    /// its sidebar row follows the daemon's jobs until the view catches
    /// up again. Reopening a session from its daemon took 115 to 310 ms
    /// for saved sessions of 12 to 68 MB on a local rho 3.3 daemon,
    /// while keeping four of those loaded held about 300 MB of the
    /// daemon's memory, and a session it holds can't be opened in rho's
    /// terminal UI.
    fn sync_following(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let shown = match &self.pane {
            Pane::Session(view) => Some(view.clone()),
            Pane::Empty | Pane::Draft(_) => None,
        };
        let mut follow = Vec::new();
        let mut let_go = Vec::new();
        for (ix, open) in self.sessions.iter().enumerate() {
            match (&open.let_go, self.is_on_screen(&open.view, cx)) {
                (Some(_), true) if !open.put_off || self.attended(&open.view, cx) => {
                    follow.push(open.id.clone());
                }
                (None, false)
                    if open.kept.strong_count() == 0
                        && open.view.read(cx).can_let_go()
                        // A switch goes only to a session that is loaded.
                        && !open.view.read(cx).settings().read(cx).changing() =>
                {
                    if let Some((daemon, _)) = self
                        .ready(&open.id.machine)
                        .filter(|(daemon, _)| open.accepts(daemon))
                    {
                        let_go.push((ix, daemon));
                    }
                }
                _ => {}
            }
        }
        for (ix, daemon) in let_go {
            let open = &self.sessions[ix];
            let id = open.id.clone();
            let view = open.view.clone();
            let ended = view.read(cx).is_listed()
                && (self.sidebar).update(cx, |sidebar, cx| sidebar.forget_live(&id, cx));
            if ended {
                self.unlisted_ended(&id, cx);
            }
            view.update(cx, SessionView::let_go);
            self.sessions[ix].let_go = Some(cx.spawn(async move |_, _| {
                let _ = daemon.detach(&id.id).await;
            }));
        }
        for id in follow {
            self.reattach(&id, window, cx);
        }
        self.drop_views(shown.as_ref(), cx);
    }

    /// Shows `pane` in the main area and puts the keyboard in it. Gone to
    /// from a side over the page, that shuts, and the keyboard goes to no
    /// field, as [`Self::uncover`] says. A subagent's session whose own turn
    /// is under way attaches, however the user came to it.
    fn show(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Pane::Session(view) = &pane {
            if self.runs_own_turn(view, cx) {
                self.join(view, window, cx);
            }
        }
        let covered = self.is_covered(cx);
        self.uncover(window, cx);
        self.limits = None;
        self.opening_bot = None;
        self.replace_pane(pane, window, cx);
        if covered {
            self.focus_pane_view(window, cx);
        }
        self.sidebar.update(cx, SidebarView::restart_cursor);
    }

    /// Empties the pane, as what it showed is gone. The keyboard stays in
    /// the sidebar if it is there: its list goes on to the next row.
    fn empty_pane(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.sidebar.read(cx).has_keyboard(window, cx) {
            self.set_pane(Pane::Empty, cx);
            self.sync_following(window, cx);
        } else {
            self.replace_pane(Pane::Empty, window, cx);
        }
    }

    /// A launch or removal updates the destination of Back without navigating.
    fn replace_pane(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.set_pane(pane, cx);
        if let Pane::Draft(view) = &self.pane {
            let view = view.clone();
            if view.update(cx, |draft, cx| draft.wake(window, cx)) {
                self.open_draft_session(&view, window, cx);
            }
        }
        self.sync_following(window, cx);
        if self.limits.is_none() {
            self.focus_pane(window, cx);
        }
    }

    /// Replaces the pane as [`Self::replace_pane`] does, with the keyboard
    /// in none of its fields: what the user types wasn't for a message.
    fn replace_pane_quietly(
        &mut self,
        pane: Pane,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.replace_pane(pane, window, cx);
        if self.limits.is_none() {
            self.focus_pane_view(window, cx);
        }
    }

    /// Runs `shortcut` on the right panel's terminal with the keyboard or
    /// under the pointer. With none, the key goes on as if unbound, so a
    /// text field still gets it.
    fn terminal_shortcut(
        &mut self,
        shortcut: TerminalShortcut,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let ran = self.limits.is_none()
            && PanelLayout::get(cx)
            && self.panel.update(cx, |panel, cx| {
                panel.terminal_shortcut(shortcut, window, cx)
            });
        if !ran {
            cx.propagate();
        }
    }

    /// Whether the right panel shows a file, whose key to save it is then, in
    /// place of a browser's.
    fn shows_file(&self, cx: &App) -> bool {
        self.limits.is_none() && PanelLayout::get(cx) && self.panel.read(cx).shows_file(cx)
    }

    /// Keeps the key that saves from a browser in a dialog too, which is no
    /// place to save the file behind it from.
    fn keep_save_key(cx: &mut Context<'_, Self>) {
        let app = cx.weak_entity();
        App::on_action(cx, move |_: &SaveFile, cx| {
            let shows = app.upgrade().is_some_and(|app| app.read(cx).shows_file(cx));
            if !shows {
                cx.propagate();
            }
        });
    }

    fn leave_session(&self, cx: &mut Context<'_, Self>) {
        if let Pane::Session(view) = &self.pane {
            view.update(cx, |view, cx| {
                view.leave_videos(cx);
            });
        }
    }

    /// Puts `pane` in the main area, marks its row in the sidebar, and
    /// shows its session in the right panel, leaving the keyboard where it
    /// is. A draft it replaces is left; see [`Self::leave_draft`].
    fn set_pane(&mut self, pane: Pane, cx: &mut Context<'_, Self>) {
        self.restore = restore::Waits::default();
        let session = match &pane {
            Pane::Session(view) => Some(view.clone()),
            Pane::Empty | Pane::Draft(_) => None,
        };
        // A subagent's session marks the row of the session it is nested in.
        let active = session
            .as_ref()
            .and_then(|view| view.read(cx).visible_root(cx));
        if !matches!(&self.pane, Pane::Session(view) if Some(view) == session.as_ref()) {
            self.leave_session(cx);
            let folder = session.as_ref().map(|view| view.read(cx).folder(cx));
            self.workspaces
                .update(cx, |workspaces, cx| workspaces.show(folder, cx));
        }
        let left = std::mem::replace(&mut self.pane, pane);
        self.remember_session(cx);
        self.remember_draft();
        self.show_address(cx);
        if let Pane::Draft(left) = left {
            if !matches!(&self.pane, Pane::Draft(view) if *view == left) {
                self.leave_draft(&left, cx);
            }
        }
        self.sync_drafts(cx);
        if self.limits.is_none() {
            self.sidebar
                .update(cx, |sidebar, cx| sidebar.set_active(active.as_ref(), cx));
        }
        self.panel
            .update(cx, |panel, cx| panel.set_session(session, cx));
        cx.notify();
    }

    /// Reads again which hooks what is on screen runs without, if any.
    fn recheck_missing_hooks(&self, cx: &mut App) {
        match &self.pane {
            Pane::Session(view) => {
                view.update(cx, SessionView::recheck_missing_hooks);
                let side = self.panel.read(cx).side_chat();
                if let Some(side) = side.filter(|side| self.attended(side, cx)) {
                    side.update(cx, SessionView::recheck_missing_hooks);
                }
            }
            Pane::Draft(draft) => draft.update(cx, DraftView::recheck_missing_hooks),
            Pane::Empty => {}
        }
    }

    /// A selected parent keeps its side chats alive even in hidden tabs.
    /// Only the visible one can show a warning on reattach.
    fn attended(&self, view: &Entity<SessionView>, cx: &App) -> bool {
        self.is_on_screen(view, cx)
            && (!view.read(cx).is_side()
                || (PanelLayout::get(cx) && self.panel.read(cx).side_chat().as_ref() == Some(view)))
    }

    fn open_waiting_child(
        &mut self,
        id: &SessionKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(child) = self.opened(id).map(|open| open.view.clone()) else {
            return;
        };
        if !child.read(cx).is_side() {
            self.show(Pane::Session(child), window, cx);
            return;
        }
        let Some(parent) = child.read(cx).parent() else {
            return;
        };
        if !self.is_on_screen(&parent, cx) {
            self.show(Pane::Session(parent), window, cx);
        }
        self.reveal_panel(window, cx);
        self.panel
            .update(cx, |panel, cx| panel.select_side_chat(&child, window, cx));
        self.resume_side_chat(window, cx);
    }

    fn resume_side_chat(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.sessions.iter().any(|open| {
            open.put_off && open.view.read(cx).is_side() && self.attended(&open.view, cx)
        }) {
            self.sync_following(window, cx);
        }
    }

    /// Whether `view` is the session on screen or one of its side chats.
    fn is_on_screen(&self, view: &Entity<SessionView>, cx: &App) -> bool {
        let Pane::Session(shown) = &self.pane else {
            return false;
        };
        let read = view.read(cx);
        shown == view || (read.is_side() && read.parent().as_ref() == Some(shown))
    }

    /// Shows the tab `view` asks for. A file link waits for its machine, so
    /// another session may be on screen by now, whose panel isn't its own.
    fn show_panel_from(
        &mut self,
        view: &Entity<SessionView>,
        request: &PanelRequest,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if matches!(request, PanelRequest::File(_)) && !self.is_on_screen(view, cx) {
            return;
        }
        self.show_panel(request, window, cx);
    }

    /// Shows the requested tab of the session on screen, opening it if closed.
    fn show_panel(&self, request: &PanelRequest, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.reveal_panel(window, cx);
        self.panel
            .update(cx, |panel, cx| panel.show_request(request, window, cx));
    }

    /// Shows the panel, or hides it. Hidden with the keyboard in it, it
    /// gives the keyboard to the pane's composer first, while the frame on
    /// screen still says what had it.
    fn toggle_panel(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.limits.is_some() {
            return;
        }
        if PanelLayout::is_over(cx) {
            self.uncover(window, cx);
            return;
        }
        if PanelLayout::get(cx) {
            if self.panel.read(cx).has_keyboard(window, cx) {
                self.focus_pane(window, cx);
            }
            PanelLayout::toggle(cx);
        } else {
            self.reveal_panel(window, cx);
        }
    }

    /// The right panel shown or hidden: lays it out, and redraws the pane's
    /// title bar, which offers the toggle while it is hidden.
    fn panel_toggled(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.resume_side_chat(window, cx);
        // One side at a time lies over the page.
        if PanelLayout::is_over(cx) && self.sidebar.read(cx).is_over() {
            self.sidebar.update(cx, SidebarView::toggle_collapsed);
        }
        match &self.pane {
            Pane::Session(view) => view.update(cx, |_, cx| cx.notify()),
            Pane::Draft(view) => view.update(cx, |_, cx| cx.notify()),
            Pane::Empty => {}
        }
        cx.notify();
    }

    /// Puts the keyboard in the main pane's composer, or after a tap in a
    /// page, where a first letter goes on to it
    /// ([`crate::view_focus::ViewFocus::for_message`]), unless a dialog such as
    /// settings is open: it keeps the keyboard until it closes.
    fn focus_pane(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if window.has_active_dialog(cx) || self.keep_in_side(window, cx) {
            return;
        }
        if self.limits.is_some() {
            window.focus(&self.focus_handle, cx);
            return;
        }
        let handle = match &self.pane {
            Pane::Draft(view) => view.read(cx).focus_target(window, cx),
            Pane::Session(view) => view.read(cx).focus_target(window, cx),
            Pane::Empty => self.focus_handle.clone(),
        };
        window.focus(&handle, cx);
    }

    /// Puts the keyboard in the main pane's composer, however it was asked
    /// for.
    fn focus_prompt(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let composer = match &self.pane {
            Pane::Draft(view) => view.read(cx).composer_focus_handle(cx),
            Pane::Session(view) => view.update(cx, |view, cx| {
                view.close_messages(window, cx);
                view.composer_focus_handle(cx)
            }),
            Pane::Empty => return,
        };
        if !window.has_active_dialog(cx) {
            crate::view_focus::secret_over(cx);
            window.focus(&composer, cx);
        }
    }

    /// Puts the keyboard on the main pane's view but in none of its fields,
    /// so the app's shortcuts work and what is typed reaches nothing,
    /// unless a dialog is open.
    fn focus_pane_view(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if window.has_active_dialog(cx) || self.keep_in_side(window, cx) {
            return;
        }
        if self.limits.is_some() {
            window.focus(&self.focus_handle, cx);
            return;
        }
        let handle = match &self.pane {
            Pane::Draft(view) => view.read(cx).view_focus_handle(),
            Pane::Session(view) => view.read(cx).view_focus_handle(),
            Pane::Empty => self.focus_handle.clone(),
        };
        window.focus(&handle, cx);
    }

    /// Opens a view for a session just made and sends `prompt` as its
    /// first.
    fn open_new_session(
        &mut self,
        daemon: Daemon,
        cwd: &Place,
        session: Session,
        prompt: Prompt,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Entity<SessionView> {
        let id = SessionKey::new(cwd.machine.clone(), session.id().clone());
        let workspace = WorkspaceRef::new(&self.workspaces, cwd, cx);
        let (auths, prs, projects) = (self.auths.clone(), self.prs.clone(), self.projects.clone());
        let (sidebar, machines) = (self.sidebar.clone(), self.machines.clone());
        let (rho_settings, triggers) = (self.rho_settings.clone(), self.triggers.clone());
        let configured = self.configured.clone();
        let view = cx.new(|cx| {
            SessionView::new(
                daemon,
                session,
                workspace,
                &machines,
                Initial::New,
                window,
                cx,
            )
            .with_projects(&projects, window, cx)
            .with_sign_in(auths, window, cx)
            .with_rho_settings(&rho_settings, window, cx)
            .with_hooks(&rho_settings, &configured, cx)
            .with_pull_requests(prs, cx)
            .with_triggers(triggers, cx)
            .with_session_list(sidebar, window, cx)
        });
        self.insert_session(id, view.clone(), window, cx);
        view.update(cx, |view, cx| view.submit(prompt, window, cx));
        view
    }

    /// Opens a saved session, or switches to it if it is already open.
    /// `title` is the listed title, shown until the daemon answers, and
    /// `kind` the listed kind, so a lead shows as one from the start.
    pub(crate) fn open_session(
        &mut self,
        id: SessionKey,
        cwd: PathBuf,
        title: Option<SharedString>,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.select_saved(id, cwd, (title, kind), Selection::Join, window, cx);
    }

    fn open_bot_seat(
        &mut self,
        machine: &MachineId,
        seat: &BotSeat,
        then: impl FnOnce(&mut Self, &SessionKey, &mut Window, &mut Context<'_, Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let key = BotKey {
            machine: machine.clone(),
            id: seat.owner.clone(),
        };
        self.open_bot(&key, seat.channel.as_deref(), then, window, cx);
    }

    /// Opens the private chat of `machine`'s bot, or the session that answers
    /// in its `channel`, which the daemon starts if there is none yet, and
    /// does `then` with that session on screen, unless the user opens
    /// something else meanwhile.
    fn open_bot(
        &mut self,
        key: &BotKey,
        channel: Option<&str>,
        then: impl FnOnce(&mut Self, &SessionKey, &mut Window, &mut Context<'_, Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let failed = "Couldn't open the session";
        let bots = self.bots.read(cx);
        let machine = &key.machine;
        let Some(daemon) = bots.client(key) else {
            self.not_connected(machine, failed, window, cx);
            return;
        };
        let channel = channel.map(|id| {
            // Rho says so itself if the channel is gone.
            let folder = (bots.channel(key, id)).map_or_default(|now| now.folder.clone());
            (id.to_owned(), folder)
        });
        let machine = machine.clone();
        let key = key.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let opened = match &channel {
                Some((id, folder)) => {
                    (daemon.open_bot_channel(id).await).map(|session| (session, folder.clone()))
                }
                None => daemon.open_bot().await,
            };
            let _ = this.update_in(cx, |this, window, cx| match opened {
                Ok((id, folder)) => {
                    let bots = this.bots.read(cx);
                    if bots.bot(&key).is_none()
                        || !bots
                            .daemon(&machine)
                            .is_some_and(|now| daemon.is_current(&now))
                    {
                        return;
                    }
                    if let Some((channel, _)) = channel {
                        this.sidebar.update(cx, |sidebar, cx| {
                            let of = HashMap::from([(id.clone(), channel)]);
                            sidebar.note_bot_channels(&machine, &of, cx);
                        });
                    }
                    let id = SessionKey::new(machine, id);
                    let panel = this.opening_bot.take().and_then(|opening| opening.panel);
                    this.open_session(id.clone(), folder, None, Kind::Session, window, cx);
                    // A connection lost since leaves another on screen.
                    if matches!(&this.pane, Pane::Session(view) if view.read(cx).key() == id) {
                        then(this, &id, window, cx);
                        // Which may have shown a subagent of it.
                        if let Pane::Session(view) = &this.pane {
                            let window = window.window_handle();
                            Self::bring_panel(view.read(cx).key(), panel, window, cx);
                        }
                    }
                }
                Err(error) => failure::tell(failed, error.to_string(), window, cx),
            });
        });
        self.opening_bot = Some(OpeningBot {
            _task: task,
            panel: None,
        });
    }

    /// Opens the saved session `view` shows again, after it failed to open.
    fn open_again(
        &mut self,
        view: &Entity<SessionView>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let LiveSession {
            id,
            cwd,
            title,
            kind,
            ..
        } = view.read(cx).live();
        let kind = kind.unwrap_or(Kind::Session);
        let title = title.map(SharedString::from);
        self.open_from_screen(&id, window, cx, |this, window, cx| {
            this.open_session(id.clone(), cwd, title, kind, window, cx);
        });
    }

    fn select_saved(
        &mut self,
        id: SessionKey,
        cwd: PathBuf,
        (title, kind): (Option<SharedString>, Kind),
        selection: Selection,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let carried = match self.opened(&id) {
            // A click on a session that couldn't be opened tries again, with
            // what was typed in its closed composer.
            Some(open) if open.restored_from.is_none() && open.view.read(cx).failed_to_attach() => {
                // Without a connection it keeps what was typed.
                if self.ready(&id.machine).is_none() {
                    let view = open.view.clone();
                    self.show(Pane::Session(view), window, cx);
                    self.not_connected(&id.machine, "Couldn't open the session", window, cx);
                    return;
                }
                let view = open.view.clone();
                let typed = view.update(cx, |view, cx| view.take_message(window, cx));
                self.keep_place(id.clone(), &view, cx);
                self.forget_session(&id, window, cx);
                Some(typed)
            }
            Some(open) => {
                let view = open.view.clone();
                if view.read(cx).is_listed() {
                    self.join(&view, window, cx);
                }
                self.show(Pane::Session(view), window, cx);
                return;
            }
            None => None,
        };
        self.open_view(id, cwd, (title, kind), selection, carried, window, cx);
    }

    /// Opens saved session `id`, which has no view, with what was typed in
    /// the one it `carried` on from, and shows it unless it is
    /// [`Selection::Unseen`].
    #[expect(clippy::too_many_arguments, reason = "the rest of select_saved")]
    fn open_view(
        &mut self,
        id: SessionKey,
        cwd: PathBuf,
        (title, kind): (Option<SharedString>, Kind),
        selection: Selection,
        carried: Option<Prompt>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some((daemon, epoch)) = self.ready(&id.machine) else {
            self.not_connected(&id.machine, "Couldn't open the session", window, cx);
            return;
        };
        // The session must exist before the attach: the conversation
        // replays as events that may arrive before the attach's answer.
        let mut session = Session::new(id.id.clone());
        session.set_title(title.map(String::from));
        if kind == Kind::Lead {
            session.set_agent(Some(LEAD_AGENT.to_owned()));
        }
        let cwd = Place::new(id.machine.clone(), cwd);
        let workspace = WorkspaceRef::new(&self.workspaces, &cwd, cx);
        let (auths, prs, projects) = (self.auths.clone(), self.prs.clone(), self.projects.clone());
        let (sidebar, machines) = (self.sidebar.clone(), self.machines.clone());
        let (rho_settings, triggers) = (self.rho_settings.clone(), self.triggers.clone());
        let bots = self.bots.clone();
        let configured = self.configured.clone();
        let view = cx.new(|cx| {
            SessionView::new(
                daemon.clone(),
                session,
                workspace,
                &machines,
                match selection {
                    Selection::Join | Selection::Rejoin | Selection::Unseen => Initial::Attach,
                    Selection::Replay => Initial::Replay,
                },
                window,
                cx,
            )
            .with_projects(&projects, window, cx)
            .with_sign_in(auths, window, cx)
            .with_rho_settings(&rho_settings, window, cx)
            .with_hooks(&rho_settings, &configured, cx)
            .with_pull_requests(prs, cx)
            .with_triggers(triggers, cx)
            .with_session_list(sidebar, window, cx)
            .with_bots(bots, window, cx)
        });
        let fresh = carried.is_none();
        let origin = if selection == Selection::Replay {
            daemon.info().identity().map(|identity| identity.id.clone())
        } else {
            if let Some(typed) = carried {
                view.update(cx, |view, cx| view.carry_message(typed, window, cx));
            }
            None
        };
        let open = self.insert_session(id.clone(), view.clone(), window, cx);
        open.restored_from = origin;
        let attempt = FollowAttempt {
            id: id.clone(),
            epoch,
            unasked: selection == Selection::Rejoin,
            unattended: selection == Selection::Unseen,
            token: Rc::clone(&open.follow),
        };
        if fresh {
            self.put_back_unsent(&id, &view, window, cx);
        }
        if selection != Selection::Unseen {
            self.show(Pane::Session(view), window, cx);
        }

        let read = self.option_reads.done(&id);
        cx.spawn_in(window, async move |this, cx| {
            if let Some(read) = read {
                let _ = read.await;
            }
            let attached = match selection {
                Selection::Join | Selection::Rejoin => daemon.attach(&id.id, None).await,
                Selection::Unseen => daemon.attach_unattended(&id.id, None).await,
                Selection::Replay => daemon.observe(&id.id, None).await,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish_follow(&attempt, &daemon, attached, window, cx);
            });
        })
        .detach();
    }

    /// Attaches open session `view`, unless it is attached.
    fn join(
        &mut self,
        view: &Entity<SessionView>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let id = view.read(cx).key();
        // A released view already follows again when shown, after its
        // detach. Only a still-followed observer needs a request.
        let released = self.opened(&id).is_some_and(|open| open.let_go.is_some());
        if view.update(cx, |view, _| view.join()) && !released {
            self.reattach(&id, window, cx);
        }
    }

    /// Whether `view` is a subagent's whose session runs a turn of its own:
    /// what that turn asks can be answered only in a view that is attached.
    fn runs_own_turn(&self, view: &Entity<SessionView>, cx: &App) -> bool {
        let view = view.read(cx);
        view.is_subagent() && self.sidebar.read(cx).list().runs_own_turn(&view.key())
    }

    /// Opens `id` as its row would, synchronously switching the pane and panel
    /// before a caller opens a tab or a subagent under it, unless it opens
    /// through its machine's bot ([`Self::bot_seat`]).
    fn open_listed(&mut self, id: &SessionKey, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(row) = self
            .sidebar
            .read(cx)
            .row(id)
            .filter(|row| row.listed() && !row.only_heard())
        else {
            return;
        };
        if let Some(seat) = row.opens_through_bot().cloned() {
            self.open_bot_seat(&id.machine, &seat, |_, _, _, _| {}, window, cx);
        } else if let Some(parent) = row.subagent_of() {
            let parent = parent.clone();
            let title = row.title().into();
            self.open_listed_subagent(id, &parent, title, window, cx);
        } else {
            self.open_session(
                id.clone(),
                row.cwd.clone(),
                row.title.as_ref().map(SharedString::from),
                row.kind,
                window,
                cx,
            );
        }
    }

    /// Where a bot speaks in listed session `id`, if it opens only through
    /// that, which the daemon answers later.
    fn bot_seat(&self, id: &SessionKey, cx: &App) -> Option<BotSeat> {
        let row = self.sidebar.read(cx).row(id)?;
        row.opens_through_bot().cloned()
    }

    /// Opens listed session `id` from the one on screen, with `request`
    /// showing in its panel.
    fn open_listed_showing(
        &mut self,
        id: &SessionKey,
        request: &PanelRequest,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(seat) = self.bot_seat(id, cx) {
            let request = request.clone();
            return self.open_bot_seat(
                &id.machine,
                &seat,
                move |this, _, window, cx| this.show_panel(&request, window, cx),
                window,
                cx,
            );
        }
        self.open_from_screen(id, window, cx, |this, window, cx| {
            this.open_listed(id, window, cx);
        });
        // An offline machine can leave the previous session on screen.
        if matches!(&self.pane, Pane::Session(view) if view.read(cx).key() == *id) {
            self.show_panel(request, window, cx);
        }
    }

    /// Opens subagent `id`'s session from its row, as its parent's view
    /// would: under `parent`'s, which opens first if it isn't open, as a
    /// subagent's own when the parent is one.
    fn open_listed_subagent(
        &mut self,
        id: &SessionKey,
        parent: &SessionKey,
        title: SharedString,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.opened(parent).is_none() {
            if let Some(seat) = self.bot_seat(parent, cx) {
                let (id, asked) = (id.id.clone(), parent.clone());
                return self.open_bot_seat(
                    &parent.machine,
                    &seat,
                    move |this, now, window, cx| {
                        // Another session may answer there now.
                        let open = this.opened(now).filter(|_| *now == asked);
                        if let Some(view) = open.map(|open| open.view.clone()) {
                            this.open_subagent(&view, id, title, window, cx);
                        }
                    },
                    window,
                    cx,
                );
            }
            self.open_listed(parent, window, cx);
        }
        let Some(view) = self.opened(parent).map(|open| open.view.clone()) else {
            return;
        };
        self.open_subagent(&view, id.id.clone(), title, window, cx);
    }

    /// Opens the session of a subagent that `parent` started, on its
    /// machine, nested under it, or switches to it if it is open. `title`
    /// is the subagent's task, shown until the daemon answers. The view
    /// observes its session, so the parent can still follow it up, and
    /// attaches only once the user writes to it
    /// ([`SessionEvent::FollowAgain`]) or while a turn of its own is under
    /// way, which only an attached view can answer ([`Self::show`]).
    fn open_subagent(
        &mut self,
        parent: &Entity<SessionView>,
        id: SessionId,
        title: SharedString,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let id = SessionKey::new(parent.read(cx).key().machine, id);
        match self.opened(&id).map(|open| open.view.clone()) {
            // One that couldn't be observed, or whose events stopped as its
            // run ended, is read afresh, unless the user may follow it up.
            Some(view) if view.read(cx).opens_afresh() => {
                self.keep_place(id.clone(), &view, cx);
                self.forget_session(&id, window, cx);
            }
            Some(view) => {
                self.nest(&view, parent, window, cx);
                self.show(Pane::Session(view), window, cx);
                return;
            }
            None => {}
        }
        let Some((daemon, epoch)) = self.ready(&id.machine) else {
            self.not_connected(
                &id.machine,
                "Couldn't open the subagent's session",
                window,
                cx,
            );
            return;
        };
        // As for an attach, the session must exist before the observe.
        let mut session = Session::new(id.id.clone());
        session.set_title(Some(title.into()));
        let sidebar = self.sidebar.clone();
        let (rho_settings, configured) = (self.rho_settings.clone(), self.configured.clone());
        let view = cx.new(|cx| {
            SessionView::subagent(daemon.clone(), session, parent, window, cx)
                .with_hooks(&rho_settings, &configured, cx)
                .with_session_list(sidebar, window, cx)
        });
        self.insert_session(id.clone(), view.clone(), window, cx);
        self.put_back_unsent(&id, &view, window, cx);
        self.show(Pane::Session(view), window, cx);

        cx.spawn_in(window, async move |this, cx| {
            let observed = daemon.observe(&id.id, None).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.attached(&daemon, epoch, &id, observed, window, cx);
            });
        })
        .detach();
    }

    /// Puts `view` under `parent`, if it was opened by itself and the list
    /// has it as a subagent now.
    fn nest(
        &self,
        view: &Entity<SessionView>,
        parent: &Entity<SessionView>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let id = view.read(cx).key();
        let sidebar = self.sidebar.read(cx);
        let subagent = sidebar
            .row(&id)
            .is_some_and(|row| row.subagent_of().is_some());
        if !subagent || !view.read(cx).is_listed() {
            return;
        }
        view.update(cx, |view, cx| view.nest_under(parent, window, cx));
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.forget_live(&id, cx));
    }

    /// Says why session `id` can't open, which a message links without its
    /// machine's name: it may be on any machine that is away.
    fn not_listed(&self, id: &SessionKey, cx: &mut Context<'_, Self>) {
        let machines = self.machines.read(cx);
        let away: Vec<_> = (machines.iter())
            .filter(|it| self.daemon(&it.id).is_none())
            .map(|it| it.label.as_ref())
            .collect();
        if away.is_empty() {
            return self.go_to_session(Some(id), cx);
        }
        let why = format!(
            "It isn't in the session list: it may have been deleted, or be on a machine that isn't connected ({}).",
            away.join(", ")
        );
        failure::tell_app("Couldn't open the session", why, cx);
    }

    /// Opens session `id` as its row in the sidebar does, or says why not.
    fn go_to_session(&self, id: Option<&SessionKey>, cx: &mut Context<'_, Self>) {
        let why = match id {
            Some(id) if self.sidebar.update(cx, |sidebar, cx| sidebar.open(id, cx)) => return,
            Some(id)
                if self.daemon(&id.machine).is_some()
                    && !self
                        .sidebar
                        .read(cx)
                        .row(id)
                        .is_some_and(rho_ui_core::session_list::Row::only_heard) =>
            {
                "It isn't in the session list: it may have been deleted.".into()
            }
            Some(id) => self.machines.read(cx).name(&id.machine).map_or_else(
                || "Rho UI doesn't have its machine: it may have been removed.".into(),
                |name| format!("Not connected to {name}").into(),
            ),
            None => SharedString::from("Not connected"),
        };
        failure::tell_app("Couldn't open the session", why, cx);
    }

    fn update_live_row(&mut self, view: &Entity<SessionView>, cx: &mut Context<'_, Self>) {
        let put_off = (self.opened(&view.read(cx).key())).is_some_and(|it| it.put_off);
        if view.read(cx).is_listed() && !put_off {
            let visible = view.read(cx).visible_root(cx);
            let shown = self.limits.is_none()
                && matches!(&self.pane, Pane::Session(active) if active == view);
            self.sidebar.update(cx, |sidebar, cx| {
                if view.read(cx).snapshot() {
                    sidebar.snapshot(&view.read(cx).key(), cx);
                } else if visible.is_some() {
                    sidebar.set_live(view.read(cx).live(), cx);
                } else {
                    sidebar.forget_live(&view.read(cx).key(), cx);
                }
                if shown {
                    sidebar.set_visible(visible.as_ref(), cx);
                }
            });
        }
    }

    /// Adds `view` to the open sessions. The sidebar lists it, unless it is
    /// a subagent's or a side chat.
    fn insert_session(
        &mut self,
        id: SessionKey,
        view: Entity<SessionView>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> &mut OpenSession {
        let owner = cx.weak_entity();
        let runs =
            (self.connection(&id.machine)).map_or_default(|connection| connection.runs.of(&id.id));
        view.update(cx, |view, cx| {
            view.owner = Some(owner);
            view.set_runs(runs, cx);
        });
        let subscription = cx.subscribe_in(
            &view,
            window,
            |this, view, event: &SessionEvent, window, cx| match event {
                SessionEvent::LiveChanged => {
                    this.update_live_row(view, cx);
                    // Off screen, a turn that ended, or the replay that
                    // caught up, may leave it idle.
                    this.sync_following(window, cx);
                }
                // A side chat's isn't listed.
                SessionEvent::Saved => {
                    if matches!(&this.pane, Pane::Session(active) if active == view) {
                        this.remember_session(cx);
                        // Its turn may have switched a branch.
                        let folders = view.read(cx).folders(cx);
                        this.workspaces
                            .update(cx, |workspaces, cx| workspaces.read(&folders, cx));
                    }
                    if !view.read(cx).is_side() {
                        this.refresh_sessions(&view.read(cx).key().machine, cx);
                    }
                }
                SessionEvent::OpenWaiting(session) => {
                    let id = SessionKey::new(view.read(cx).key().machine, session.clone());
                    this.open_waiting_child(&id, window, cx);
                }
                SessionEvent::OpenSubagent { session, title } => {
                    this.open_own_subagent(view, session, title.clone(), window, cx);
                }
                SessionEvent::Back => this.go_back(window, cx),
                SessionEvent::GoToSession(id) => {
                    let id = view.read(cx).session_targets(cx)(id);
                    this.go_to_session(id.as_ref(), cx);
                }
                SessionEvent::GoToRow(id) => this.go_to_session(Some(id), cx),
                SessionEvent::NotListed(id) => this.not_listed(id, cx),
                SessionEvent::GoToSessionOn(on, id) => {
                    let machine = this.sidebar.read(cx).list().machine_of(on);
                    this.go_to_session(Some(&SessionKey::new(machine, id.clone())), cx);
                }
                SessionEvent::Show(target) => {
                    // A side chat shows in the panel, beside its session.
                    let target = target.upgrade().map(|target| {
                        let side = target.read(cx).is_side();
                        match target.read(cx).parent() {
                            Some(parent) if side => parent,
                            _ => target,
                        }
                    });
                    let open = target
                        .filter(|target| this.sessions.iter().any(|open| open.view == *target));
                    if let Some(target) = open {
                        this.show(Pane::Session(target), window, cx);
                    }
                }
                // Only the session on screen shows its title bar, so the
                // new one starts in its project.
                SessionEvent::NewSession => this.new_session_here(window, cx),
                SessionEvent::StartFresh(runtime) => this.start_fresh(view, *runtime, window, cx),
                SessionEvent::FollowAgain => {
                    let id = view.read(cx).key();
                    this.reattach(&id, window, cx);
                }
                SessionEvent::OpenAgain => this.open_again(view, window, cx),
                SessionEvent::Panel(request) => this.show_panel_from(view, request, window, cx),
                SessionEvent::SideChat(prompt) => {
                    this.start_side_chat(view, prompt.clone(), window, cx);
                }
                SessionEvent::Discard => {
                    let id = view.read(cx).key();
                    this.discard_side_chat(&id, window, cx);
                }
                // The right panel's Context reads it again.
                SessionEvent::ModelChanged | SessionEvent::CaughtUp => {}
                // Off screen, the change may be all it was followed for.
                SessionEvent::SettingsAnswered => this.sync_following(window, cx),
                SessionEvent::ChannelModels(bot) => this.open_channel_models(bot, window, cx),
            },
        );
        // Whatever changes in it: a message waiting to go leaves the
        // composer, and may come back.
        let typed = cx.observe(&view, |this, _, cx| this.note_unsent(cx));
        if view.read(cx).is_listed() && view.read(cx).visible_root(cx).is_some() {
            let live = view.read(cx).live();
            self.sidebar
                .update(cx, |sidebar, cx| sidebar.set_live(live, cx));
        }
        self.take_up(&id, &view, cx);
        self.sessions.push_mut(OpenSession {
            id,
            follow: Rc::new(()),
            deletion: Rc::new(()),
            restored_from: None,
            draft: None,
            view,
            let_go: None,
            put_off: false,
            kept: std::rc::Weak::new(),
            last_shown: 0,
            _subscriptions: [subscription, typed],
        })
    }

    /// The onboarding, and what the app follows of it: its steps, which it
    /// draws, and each machine set up, whose drafts rho refused for want of
    /// a model open again, with a new session on an agent chosen there, and
    /// Settings at Add machine when the user goes on to add another.
    fn follow_onboarding(
        rho_settings: &Entity<RhoSettings>,
        auths: &Entity<Auths>,
        installs: &Entity<Installs>,
        machines: &Entity<Machines>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> (Entity<Onboarding>, [Subscription; 2]) {
        let onboarding = cx.new(|cx| {
            Onboarding::new(
                rho_settings.clone(),
                auths.clone(),
                installs.clone(),
                machines.clone(),
                window,
                cx,
            )
        });
        let subscriptions = [
            cx.observe(&onboarding, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &onboarding,
                window,
                |this, _, event, window, cx| match event {
                    OnboardingEvent::SetUp(machine) => {
                        for draft in this.drafts_on(machine, cx) {
                            draft.update(cx, DraftView::set_up);
                        }
                    }
                    OnboardingEvent::AgentChosen(machine) => {
                        this.start_on_agent(machine, window, cx);
                    }
                    OnboardingEvent::AddMachine => {
                        this.open_settings_at(settings_view::Start::AddMachine, window, cx);
                    }
                },
            ),
        ];
        (onboarding, subscriptions)
    }

    /// The machine whose setup the pane shows, while it needs one: a
    /// draft's before the draft, and this one in the empty pane.
    fn pane_machine(&self, cx: &App) -> Option<MachineId> {
        match &self.pane {
            Pane::Draft(view) => Some(view.read(cx).cwd().machine.clone()),
            Pane::Empty => Some(MachineId::local()),
            Pane::Session(_) => None,
        }
    }

    /// Lands in a new session on the agent just chosen for `machine`: the
    /// draft on screen there, else a new one, unless the user has gone from
    /// its setup to something else since. Every draft there that failed
    /// opens again on it, but one that can't start on it.
    fn start_on_agent(
        &mut self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        for draft in self.drafts_on(machine, cx) {
            if draft.read(cx).takes_agent(cx) {
                draft.update(cx, DraftView::set_up);
            }
        }
        // The only machine's covers the window.
        let on_screen = cx.global::<Settings>().machines.is_empty()
            || self.pane_machine(cx).as_ref() == Some(machine);
        let has_draft = match &self.pane {
            Pane::Draft(view) => {
                let draft = view.read(cx);
                draft.takes_agent(cx) && draft.cwd().machine == *machine
            }
            Pane::Empty | Pane::Session(_) => false,
        };
        if has_draft || !on_screen || self.limits.is_some() {
            return;
        }
        // As New session does, unless that starts on another machine.
        let filtered = self.filtered_project(cx);
        let there = filtered.map_or_else(|| self.new_session_start(cx), Pick::Folder);
        if there.machine() == machine {
            self.new_session(window, cx);
        } else {
            let start = Pick::NoProject(machine.clone());
            self.make_draft(Kind::Session, None, start, window, cx);
        }
    }

    /// What the app follows of its window and the global settings.
    fn window_subscriptions(window: &mut Window, cx: &mut Context<'_, Self>) -> [Subscription; 8] {
        // What the settings said at start, once the window can show it.
        cx.defer_in(window, Self::tell_unsaved);
        window_fit::fit_notices(window, cx);
        [
            cx.observe_window_bounds(window, |_, window, cx| {
                window_fit::fit_notices(window, cx);
            }),
            // With the system appearance, follow the desktop from light
            // to dark and back.
            cx.observe_window_appearance(window, |_, _, cx| {
                let settings = cx.global::<Settings>().clone();
                if settings.appearance == Appearance::System {
                    settings.apply(cx);
                }
            }),
            // Machines added, removed or changed in the settings.
            cx.observe_global_in::<Settings>(window, |this, window, cx| {
                this.sync_machines(window, cx);
                this.tell_unsaved(window, cx);
            }),
            // The UI scale sets the top row's height, which the traffic
            // lights are centered in.
            cx.observe_global_in::<Settings>(window, |_, window, cx| {
                window_chrome::place_traffic_lights(window, cx);
            }),
            // Pull requests mostly wait while the window is unfocused, and
            // notifications are sent only then.
            cx.observe_window_activation(window, |this, window, cx| {
                let focus = Focus::of(window);
                this.prs.update(cx, |prs, cx| prs.set_focus(focus, cx));
                this.focus_changed(focus, cx);
                if focus == Focus::Focused {
                    this.relist(cx);
                    this.recheck_missing_hooks(cx);
                }
            }),
            cx.observe_window_visibility(window, |this, visibility, _, cx| {
                this.set_visibility(visibility, cx);
            }),
            cx.observe_global_in::<PanelLayout>(window, Self::panel_toggled),
            // Whatever had the keyboard left the screen: with nothing
            // focused, keys go to the window's root and the app's
            // shortcuts stop. The pane takes it, but not its composer:
            // nothing says the user moved, and the field may have gone
            // by itself, as the PR comment box when the daemon finds
            // another PR, so what they go on typing reaches nothing
            // rather than a box whose Enter sends. What the user closes
            // or switches away from hands the composer the keyboard
            // itself (`toggle_panel`, `toggle_sidebar`, the panel's
            // tabs).
            cx.on_focus_lost(window, |this, window, cx| this.focus_pane_view(window, cx)),
        ]
    }

    /// This machine's onboarding over the whole window, with the window's
    /// own controls, while it is the only machine.
    fn render_window_onboarding(
        &self,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        // If setup becomes necessary after opening Limits, present it on
        // Back instead of hiding an active visit behind onboarding.
        if self.limits.is_some() || !cx.global::<Settings>().machines.is_empty() {
            return None;
        }
        let onboarding =
            onboarding::view::render(&self.onboarding, &MachineId::local(), None, window, cx)?;
        Some(
            div()
                .relative()
                .size_full()
                .child(onboarding)
                // The sidebar's Settings, for what the setup can't do here,
                // as adding a remote machine.
                .child(
                    div()
                        .absolute()
                        .bottom(gpui_kit::rems(1.25))
                        .left(gpui_kit::rems(1.25))
                        .child(
                            Button::new("onboarding-settings")
                                .ghost()
                                .small()
                                .icon(IconName::Settings)
                                .tooltip("Settings")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_settings(window, cx);
                                })),
                        ),
                )
                .children(window_chrome::top_strip(window, cx))
                .children(window_chrome::caption_buttons(window, cx))
                .into_any_element(),
        )
    }

    /// The main pane: the session or draft on screen, else the empty one,
    /// or the onboarding of the machine either is on.
    fn render_main(
        &self,
        style: StyleRefinement,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        // Panes without a title bar move the window from their top.
        let strip = window_chrome::top_strip(window, cx);
        let untitled = |pane: AnyElement| {
            div()
                .when(Room::of(window) == Room::Page, |page| {
                    // For the button that opens the sidebar.
                    page.pt(top_row_height(window))
                })
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(pane)
                .children(strip)
                .into_any_element()
        };
        // A remote machine's setup is named by its chip.
        let onboarding = self.pane_machine(cx).and_then(|machine| {
            let chip = (!machine.is_local()).then(|| self.machines.read(cx).label(&machine));
            onboarding::view::render(&self.onboarding, &machine, chip, window, cx)
        });
        match (&self.pane, onboarding) {
            (_, Some(onboarding)) => untitled(onboarding),
            (Pane::Session(view), _) => {
                let pane = under_live(view, window, cx);
                gpui_kit::base::StyledExt::refine_style(pane, &style).into_any_element()
            }
            (Pane::Draft(view), _) => view.clone().cached(style).into_any_element(),
            (Pane::Empty, _) => {
                // A page's reader may take it for an app with no sessions;
                // elsewhere the sidebar says it, but for a shut one.
                let says = self.machines.read(cx).in_page() || Room::of(window) == Room::Page;
                let notice = says.then(|| server_notice::render(&self.machines, cx));
                untitled(
                    notice
                        .flatten()
                        .unwrap_or_else(|| Self::render_no_session(cx).into_any_element()),
                )
            }
        }
    }

    fn render_no_session(cx: &mut Context<'_, Self>) -> impl IntoElement {
        Empty::new()
            .h_full()
            .child(crate::brand::landscape(cx))
            .child(
                EmptyContent::new().child(
                    Button::new("empty-new-session")
                        .outline()
                        .icon(IconName::Plus)
                        .label("New session")
                        .on_click(cx.listener(|this, _, window, cx| this.new_session(window, cx))),
                ),
            )
            .child(div().flex_1().min_h_0())
    }
}

#[cfg(test)]
impl RhoApp {
    /// Each machine's sign-ins, for UI tests.
    pub(crate) fn auths(&self) -> &Entity<Auths> {
        &self.auths
    }
    /// The machines' onboarding, for UI tests.
    pub(crate) fn onboarding(&self) -> &Entity<Onboarding> {
        &self.onboarding
    }
    /// The pull requests the right panel reads, for UI tests.
    pub(crate) fn pull_requests(&self) -> &Entity<PullRequests> {
        &self.prs
    }
    /// The forge CLIs found on each machine, for UI tests.
    pub(crate) fn forges(&self) -> &Entity<Forges> {
        &self.forges
    }
    /// The session the main pane shows, for UI tests.
    pub(crate) fn active_session(&self) -> Option<Entity<SessionView>> {
        match &self.pane {
            Pane::Session(view) => Some(view.clone()),
            Pane::Empty | Pane::Draft(_) => None,
        }
    }
    /// The new session's draft the main pane shows, for UI tests.
    pub(crate) fn draft(&self) -> Option<Entity<DraftView>> {
        match &self.pane {
            Pane::Draft(view) => Some(view.clone()),
            Pane::Empty | Pane::Session(_) => None,
        }
    }
    /// Every machine, and how each is doing, for UI tests.
    pub(crate) fn machine_list(&self) -> &Entity<Machines> {
        &self.machines
    }
    /// How `machine`'s connection is doing, for UI tests.
    pub(crate) fn machine_status(&self, machine: &MachineId, cx: &App) -> Option<MachineStatus> {
        self.machines.read(cx).status(machine).cloned()
    }
    /// The listings `machine`'s daemon refused, which the sidebar shows,
    /// for UI tests.
    pub(crate) fn refused_listings(&self, machine: &MachineId, cx: &App) -> Vec<Listing> {
        self.machines
            .read(cx)
            .troubles()
            .filter(|(id, _, _)| *id == machine)
            .flat_map(|(_, _, refused)| refused.into_iter().map(|(listing, _)| listing))
            .collect()
    }
    /// The updates, for UI tests.
    pub(crate) fn updates(&self) -> &Entity<Updates> {
        &self.updates
    }
    /// Each machine's worktrees, for UI tests.
    pub(crate) fn worktrees(&self) -> &Entity<Worktrees> {
        &self.worktrees
    }
    /// Every machine's rho install, for UI tests.
    pub(crate) fn installs(&self) -> &Entity<Installs> {
        &self.installs
    }
    /// What the views offer for `machine`'s rho, for UI tests.
    pub(crate) fn rho_offer(
        &self,
        machine: &MachineId,
        cx: &App,
    ) -> Option<crate::rho_install::Offer> {
        self.installs.read(cx).offer(machine, cx)
    }
    /// The user's projects, for UI tests.
    pub(crate) fn projects(&self, cx: &App) -> Vec<Place> {
        self.projects.read(cx).roots().cloned().collect()
    }
    /// The icon read for the project of the workspace at `place`, for UI
    /// tests.
    pub(crate) fn project_icon(
        &self,
        place: &Place,
        cx: &App,
    ) -> Option<crate::project_icon::ProjectIcon> {
        let workspaces = self.workspaces.read(cx);
        workspaces
            .find(&[place])
            .and_then(|ix| workspaces.get(ix).icon.clone())
    }
    /// Whether the sidebar's list has session `id` at work, shown or not,
    /// for UI tests.
    pub(crate) fn listed_busy(&self, id: &SessionKey, cx: &App) -> bool {
        let list = self.sidebar.read(cx).list();
        list.row(id).is_some_and(|row| !row.activity.is_idle())
    }
    /// Every session the sidebar lists, with the session it folds under,
    /// for UI tests.
    pub(crate) fn listed_sessions(&self, cx: &App) -> Vec<(SessionKey, Option<SessionKey>)> {
        self.sidebar
            .read(cx)
            .listed()
            .map(|row| (row.id.clone(), row.folds_under().cloned()))
            .collect()
    }
    /// Why `machine`'s terminals can't run, for UI tests.
    #[cfg(test)]
    pub(crate) fn no_shell(&self, machine: &MachineId, cx: &App) -> Option<crate::folders::NoHost> {
        self.workspaces.read(cx).shells(machine).err()
    }
    /// The files the right panel's Diff surface shows, if it is open, for
    /// UI tests.
    pub(crate) fn diff_paths(&self, cx: &App) -> Option<Vec<String>> {
        self.panel.read(cx).diff_paths(cx)
    }
    /// The file the right panel's Files surface has open, and the text it
    /// shows, for UI tests.
    pub(crate) fn open_file(&self, cx: &App) -> Option<(String, String)> {
        self.panel.read(cx).open_file(cx)
    }
    /// The editor of that file, for UI tests.
    #[cfg(test)]
    pub(crate) fn file_editor(
        &self,
        cx: &App,
    ) -> Option<Entity<gpui_kit::component::input::EditorState>> {
        self.panel.read(cx).file_editor(cx)
    }
    /// What the right panel's Diff surface draws at the top of its view, a
    /// line or a file's path, and the files it shows folded, for UI tests.
    #[cfg(test)]
    pub(crate) fn diff_place(&self, cx: &App) -> Option<(Option<String>, Vec<String>)> {
        self.panel.read(cx).diff_place(cx)
    }
    /// The file the right panel's Diff surface marks in its list, for UI
    /// tests.
    #[cfg(test)]
    pub(crate) fn diff_marked(&self, cx: &App) -> Option<String> {
        self.panel.read(cx).diff_marked(cx)
    }
    /// What the Changes tab of the pull request in the right panel shows,
    /// for UI tests.
    #[cfg(test)]
    pub(crate) fn pr_changes(&self, cx: &App) -> Option<crate::right_panel::SeenChanges> {
        self.panel.read(cx).pr_changes(cx)
    }
    /// The first line the right panel's Files surface's preview draws whole,
    /// for UI tests.
    #[cfg(test)]
    pub(crate) fn file_top_line(&self, cx: &App) -> Option<String> {
        self.panel.read(cx).file_top_line(cx)
    }
    /// Why the right panel's Files surface's last listing failed, if it
    /// did, for UI tests.
    #[cfg(test)]
    pub(crate) fn files_failure(&self, cx: &App) -> Option<crate::folders::ReadError> {
        self.panel.read(cx).files_failure(cx)
    }
    /// Where the Files surface's caret is in the open file, from 0, and
    /// which file its tree selects, for UI tests.
    pub(crate) fn file_caret(&self, cx: &App) -> Option<(u32, u32, Option<String>)> {
        self.panel.read(cx).file_caret(cx)
    }
    /// The text the right panel's Brief or Memory surface shows, if one is
    /// open, for UI tests.
    pub(crate) fn note_text(&self, cx: &App) -> Option<String> {
        self.panel.read(cx).note_text(cx)
    }
    /// Why the right panel's Context surface's latest read found nothing,
    /// the context's tokens it last found, and how many reads have landed,
    /// if it is open, for UI tests.
    pub(crate) fn context_read(
        &self,
        cx: &App,
    ) -> Option<(Option<rho_ui_core::ReportError>, Option<u64>, usize)> {
        self.panel.read(cx).context_read(cx)
    }
    /// What the right panel's Hooks surface last read, as
    /// [`crate::right_panel::RightPanel::hooks_read`] says, if it is open,
    /// for UI tests.
    #[cfg(test)]
    pub(crate) fn hooks_read(&self, cx: &App) -> Option<crate::right_panel::HooksRead> {
        self.panel.read(cx).hooks_read(cx)
    }
    /// The frame the right panel's Browser surface shows, for UI tests.
    #[cfg(test)]
    pub(crate) fn browser_frame(&self, cx: &App) -> Option<std::sync::Arc<gpui_kit::RenderImage>> {
        self.panel.read(cx).browser_frame(cx)
    }
    /// The right panel's Browser surface, for UI tests.
    #[cfg(test)]
    pub(crate) fn browser(&self, cx: &App) -> Option<Entity<crate::right_panel::BrowserSurface>> {
        self.panel.read(cx).browser()
    }
    /// The right panel's tabs, in order, for UI tests.
    pub(crate) fn panel_tabs(&self, cx: &App) -> Vec<crate::right_panel::Surface> {
        self.panel.read(cx).tab_order()
    }
    /// The right panel's terminal, for UI tests.
    pub(crate) fn terminal(&self, cx: &App) -> Option<Entity<crate::right_panel::TerminalView>> {
        self.panel.read(cx).terminal(cx)
    }
    /// The side chat the right panel shows, for UI tests.
    pub(crate) fn side_chat(&self, cx: &App) -> Option<Entity<SessionView>> {
        self.panel.read(cx).side_chat()
    }
    /// The panes of the right panel's terminal tab on screen, for UI tests.
    pub(crate) fn terminal_panes(&self, cx: &App) -> usize {
        self.panel.read(cx).terminal_panes(cx)
    }
    /// Whether the sidebar's search or list has the keyboard, for UI tests.
    pub(crate) fn sidebar_has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.sidebar.read(cx).has_keyboard(window, cx)
    }
    /// The sidebar's search, for UI tests.
    pub(crate) fn sidebar_search(&self, cx: &App) -> FocusHandle {
        self.sidebar.read(cx).search_focus_handle(cx)
    }
}

impl RhoApp {
    fn action_root(&self, cx: &mut Context<'_, Self>) -> gpui_kit::Stateful<gpui_kit::Div> {
        div()
            .id("rho-app")
            .key_context("RhoApp")
            .track_focus(&self.focus_handle)
            .on_action(
                cx.listener(|this, _: &crate::keys::AddProject, window, cx| {
                    let machine = this.new_session_start(cx).machine().clone();
                    crate::project_picker::AddProject::open(
                        machine,
                        &this.projects,
                        &this.workspaces,
                        &this.machines,
                        window,
                        cx,
                    );
                }),
            )
            .on_action(cx.listener(|this, _: &NewSession, window, cx| this.new_session(window, cx)))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                this.open_settings(window, cx);
            }))
            .on_action(cx.listener(|this, asked: &AddForge, window, cx| {
                let start = settings_view::Start::AddForge(asked.clone());
                this.open_settings_at(start, window, cx);
            }))
            .on_action(cx.listener(|this, asked: &OpenHooksFile, window, cx| {
                let start = settings_view::Start::HooksFile(asked.clone());
                this.open_settings_at(start, window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::OpenHookTrust, window, cx| {
                this.open_settings_at(settings_view::Start::HookTrust, window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::OpenBotSettings, window, cx| {
                this.open_settings_at(settings_view::Start::Bot, window, cx);
            }))
            .on_action(cx.listener(|this, open: &OpenPanel, window, cx| {
                this.open_panel(&open.0, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, window, cx| {
                this.toggle_sidebar(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleRightPanel, window, cx| {
                this.toggle_panel(window, cx);
            }))
            .on_action(cx.listener(|this, _: &FindInTranscript, window, cx| this.find(window, cx)))
            .on_action(cx.listener(|this, _: &PreviousTurn, window, cx| {
                this.step_turn(Beside::Previous, window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextTurn, window, cx| {
                this.step_turn(Beside::Next, window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextNeedsYou, window, cx| {
                this.go_to_waiting(window, cx);
            }))
            .on_action(cx.listener(|this, _: &SearchSessions, window, cx| {
                this.search_sessions("", window, cx);
            }))
            // A text field with no search of its own, such as a draft's
            // composer, passes the same key up as Kit's.
            .on_action(cx.listener(|this, _: &Search, window, cx| this.find(window, cx)))
            .on_action(cx.listener(|this, _: &ShowProject, window, cx| {
                this.show_project(window, cx);
            }))
            .on_action(
                cx.listener(|this, shortcut: &TerminalShortcut, window, cx| {
                    this.terminal_shortcut(*shortcut, window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &SaveFile, _, cx| {
                if this.shows_file(cx) {
                    this.panel.update(cx, |panel, cx| panel.save_file(cx));
                } else {
                    cx.propagate();
                }
            }))
            // Here, as GPUI tells only the focused element and those around it.
            .on_modifiers_changed(cx.listener(|this, _, _, cx| {
                this.panel
                    .update(cx, |panel, cx| panel.follow_modifiers(cx));
            }))
    }
}

impl RhoApp {
    /// Has `line`, the row the page and its sides sit in, follow the drags
    /// of the sides' edges.
    fn follow_edges(line: Div, cx: &Context<'_, Self>) -> Div {
        line
            // A drag of the right panel's edge, wherever the pointer
            // goes; the panel's width is its distance from the right.
            .on_drag_move(cx.listener(
                |this, event: &DragMoveEvent<ResizeRightPanel>, window, cx| {
                    let rem = f32::from(window.rem_size());
                    let bounds = event.bounds;
                    let width = f32::from(bounds.right() - event.event.position.x) / rem;
                    let row = f32::from(bounds.size.width) / rem;
                    let sidebar = this.sidebar.read(cx).width(cx).0;
                    PanelLayout::resize(width, row, sidebar, cx);
                },
            ))
            .on_drop(|_: &ResizeRightPanel, _, cx| PanelLayout::save_width(cx))
            // A drag of the open sidebar's edge: its width is the
            // pointer's distance from the left, leaving the pane its
            // room beside the right panel.
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<ResizeSidebar>, window, cx| {
                    let rem = f32::from(window.rem_size());
                    let bounds = event.bounds;
                    let width = f32::from(event.event.position.x - bounds.left()) / rem;
                    let row = f32::from(bounds.size.width) / rem;
                    let space = this.sidebar_room(row, cx);
                    this.sidebar
                        .update(cx, |sidebar, _| sidebar.resize(width, space));
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(|this, _: &ResizeSidebar, _, cx| {
                this.sidebar.read(cx).save_width();
            }))
    }

    /// Tells the sidebar and the right panel what the window has room for.
    fn set_room(&self, fits: Room, cx: &mut Context<'_, Self>) {
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_room(fits, cx));
        PanelLayout::set_room(fits, cx);
    }
}

impl Render for RhoApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        #[cfg(target_family = "wasm")]
        crate::web::follow_focus(window, cx);
        let fits = Room::of(window);
        self.set_room(fits, cx);
        let root = self
            .action_root(cx)
            .relative()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            // First, so it sees scroll events before any scroll area.
            .child(Kinetic::hook(&self.kinetic));

        let root = self.cancel_restore_on_input(root, cx);

        if let Some(onboarding) = self.render_window_onboarding(window, cx) {
            // It shows no side, nor the pane.
            if self.is_covered(cx) {
                self.uncover(window, cx);
                if !window.has_active_dialog(cx) {
                    window.focus(&self.focus_handle, cx);
                }
            }
            return root.child(onboarding).into_any_element();
        }
        let root = root
            .on_action(
                cx.listener(|this, _: &crate::NewLead, window, cx| this.new_lead(window, cx)),
            )
            .on_action(cx.listener(|this, _: &crate::ShowCommands, window, cx| {
                this.show_commands(window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::FilterSessions, window, cx| {
                this.filter_sessions(window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::AddToPrompt, window, cx| {
                this.add_to_prompt(window, cx);
            }))
            .on_action(cx.listener(|this, open: &OpenSurface, window, cx| {
                this.open_surface(open.0, window, cx);
            }))
            .when(self.has_back(cx), |root| {
                root.on_action(cx.listener(|this, _: &crate::GoBack, window, cx| {
                    this.go_back(window, cx);
                }))
            })
            .when(self.has_prompt(cx), |root| {
                root.on_action(cx.listener(|this, _: &crate::FocusPrompt, window, cx| {
                    this.uncover(window, cx);
                    this.focus_prompt(window, cx);
                }))
            });
        let pane_style = || StyleRefinement::default().flex_1().min_w_0().h_full();
        let row = f32::from(window.viewport_size().width) / f32::from(window.rem_size());
        self.fit_sides(row, window, cx);
        let root = self.shut_on_escape(root, cx);
        let main = match &self.limits {
            Some(limits) => {
                let beside = self.sidebar_beside(fits, cx);
                self.render_limits(limits, row - beside.0, window, cx)
            }
            None => self.render_main(pane_style(), window, cx),
        };
        // The sidebar opens and shuts between its rail and its open width,
        // or over the page, from nothing; the right panel stays drawn until
        // it is shut.
        let ((open, rail), (openness, heading)) = {
            let sidebar = self.sidebar.read(cx);
            (sidebar.widths(cx), sidebar.openness())
        };
        let (open, rail) = match fits {
            Room::Page => (over::sidebar_width(window), rems(0.)),
            Room::Sides => (open, rail),
        };
        let shown = openness.sample(heading, (rail, open), window, cx);
        // The panel fits beside the sidebar as it is drawn, so the two move
        // together and leave the pane its room.
        let (sidebar_is_drawn, sidebar_drawn) = (shown.is_drawn(), shown.drawn());
        let edge = cx.theme().sidebar_border;
        let sidebar = self.sidebar.clone().into();
        let sidebar = motion::column(sidebar, (rail, open), shown, Anchor::Start, edge);
        let (openness, heading) = PanelLayout::openness(cx);
        let width = match fits {
            Room::Page => over::panel_width(window),
            Room::Sides => PanelLayout::width(row, sidebar_drawn.0, cx),
        };
        let shown = openness.sample(heading, (rems(0.), width), window, cx);
        let panel = (self.limits.is_none() && shown.is_drawn()).then(|| {
            let edge = cx.theme().border;
            let panel = self.panel.clone().into();
            motion::column(panel, (rems(0.), width), shown, Anchor::End, edge)
        });
        let line = h_flex().size_full().items_stretch();
        let line = match fits {
            Room::Page => {
                let sidebar = sidebar_is_drawn.then_some(sidebar);
                line.child(main)
                    .children(self.render_over(sidebar, panel, window, cx))
            }
            Room::Sides => Self::follow_edges(line, cx)
                .child(sidebar)
                .child(main)
                .children(panel),
        };
        root.child(line.id("page-and-sides").test_support())
            .children(window_chrome::caption_buttons(window, cx))
            .child(copy_image::menu(cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each way a connection closes, from a daemon that says how it ends
    /// and an earlier one: nothing that may be coming back, or that the
    /// user stopped, is started, only a direct connection's silent close
    /// is taken for a crash, and any other's for the link dropping.
    #[test]
    fn a_closed_connection_starts_a_daemon_only_when_none_may_answer() {
        use AfterClose::{Closed, Exited, Redial};
        use Route::{Direct, Network};
        let wait = |wait, start, then| AfterClose::Await { wait, start, then };
        let restart = wait(RESTART_DEADLINE, Start::Never, Unanswered::NotBack);
        let restart_starting = wait(RESTART_DEADLINE, Start::IfNone, Unanswered::NotBack);
        let replace = wait(REPLACE_WAIT, Start::Never, Unanswered::Start);
        let unknown = wait(REPLACE_WAIT, Start::Never, Unanswered::Stopped);
        // (ending, says, updating, route) -> what follows
        let cases = [
            ((Ending::Restart, true, false, Direct), restart),
            ((Ending::Restart, true, true, Network), restart),
            // An earlier daemon's socket may be gone across its restart.
            ((Ending::Restart, false, false, Direct), restart_starting),
            ((Ending::Replace, true, true, Direct), replace),
            ((Ending::Unknown, true, false, Direct), unknown),
            ((Ending::Stop, true, true, Direct), Closed),
            ((Ending::Stop, false, true, Direct), Closed),
            ((Ending::Stop, true, false, Network), Closed),
            ((Ending::Unexpected, true, false, Direct), Exited),
            ((Ending::Unexpected, true, true, Direct), Exited),
            ((Ending::Unexpected, true, false, Network), Redial),
            ((Ending::Unexpected, false, false, Network), Redial),
            // An earlier daemon closes without a word for any reason.
            ((Ending::Unexpected, false, false, Direct), Closed),
            ((Ending::Unexpected, false, true, Network), restart_starting),
        ];
        for ((ending, says, updating, route), then) in cases {
            let closing = Closing {
                ending,
                says,
                updating,
                route,
            };
            assert_eq!(after_close(closing), then, "{closing:?}");
        }
    }
}
