//! One session: a title bar naming its project and the sessions above it,
//! the transcript, what a turn asks (approvals and questions), and the
//! composer with the session settings.
//! Owns the session's [`Session`] state and every request the user makes in
//! it.
//!
//! A subagent's session opens from its row in the background work, nested
//! under the session that started it. Only the subagent writes to it, so
//! its view only watches: no composer, no approvals (the subagent's
//! questions go to its parent), and no stopping its work. Where the
//! composer would be, it names the agent and model the subagent runs as.
//!
//! While a turn runs, whoever started it, the composer steers it: Enter adds
//! the message, with its attachments, to the turn's next model request, and
//! it waits above the box until the model reads it, kept in the session's
//! queue by a daemon that keeps steers ([`queue`]). A message the turn
//! can't take, as one sent just as the daemon began a turn of its own to
//! deliver background work, waits above the box too, and goes as a prompt
//! once that turn ends. So does one the user sends for after the turn. The
//! daemon keeps these in the queue too; for a daemon from before it, the view holds one ([`Session::hold`]), and so does a
//! message with attachments for a daemon whose steers carry text alone, and
//! any message after one waiting, which would otherwise overtake it.
//!
//! A side chat is a fork of the session (`rho/session/fork`), started with
//! `/side` or `/btw` in the composer, or from the right panel. It shows in
//! a tab of the panel as a view of its own, with no title bar: the fork's
//! conversation, and a composer that writes to the fork alone. Closing its
//! tab winds it down, then deletes it ([`SessionView::discard`]).
//!
//! The composer offers to quote text selected in the transcript ([`quote`]).
//!
//! The view lives as long as the session is open, across the connection
//! that follows it: when the daemon stops sending the session's events, as
//! when the view fell behind, the daemon restarted, or the app let the
//! session go while it was off screen, the app follows it again on the
//! same view ([`SessionView::reattach`]), so the composer, the scroll
//! position and what is unfolded stay. A daemon that replays the whole
//! conversation, or what came after the last saved entry the view saw,
//! instead of what came since keeps the rows on screen until the replay is
//! all there, then builds them again from the first entry that changed, or
//! after a whole replay, from the first that holds a `ui` surface, whose
//! panel the replay made again ([`Loading::Replaying`]), and goes back
//! to where it was scrolled. A prompt whose try reached a
//! daemon that was stopping, or a connection that ended, goes again under
//! its key once the session is followed again, so it runs once.
//!
//! The session's running background work is listed above the box, with a
//! button to stop each piece; what ended is in the right
//! panel. What ended before the session attached comes from the daemon, which
//! keeps each session's ended work ([`Session::ended_background`]).

mod back;
mod command_refresh;
mod find_bar;
mod header_menu;
pub(crate) mod held_rows;
mod history;
mod hooks_notice;
mod leaving;
mod live;
mod messages;
mod needs_you;
mod older;
mod outputs;
mod paging;
mod queue;
mod quote;
mod reactions;
mod recovery;
mod unread;
pub(crate) use history::{HistoryShown, Moves};
pub(crate) use hooks_notice::ClosedHooksNotices;
use hooks_notice::Conversation;
pub(crate) use leaving::LeftAt;
pub(crate) use live::under_live;
pub(crate) use needs_you::{By, Needs};
mod rewind_dialog;
mod runtime;
mod share;
pub(crate) use share::GuestOrigins;
mod side_chat;
mod subagent;
mod turns;
mod unsent;
mod uploads;
mod waiting;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use web_time::Instant;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle},
    h_flex,
    input::{Copy, InputEvent, TextareaState},
    menu::PopupMenu,
    message_scroller::MessageScrollerState,
    notification::Notification,
    spinner::Spinner,
    v_flex, ActiveTheme as _, Disableable as _, ElementExt as _, Sizable as _, Theme,
    WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EventEmitter,
    FocusHandle, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Point, Rems, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, WeakEntity, Window,
};
use rho_ui_core::{
    surface::{SurfaceAction, Target as SurfaceTarget},
    Answer, Answered, Attached, BackgroundId, BackgroundKind, BackgroundStatus, BackgroundWork,
    BrowserDriver, BrowserState, Capability, Continuity, Cursor, Daemon, DaemonError, DaemonId,
    Delay, During, Entry, HandoffId, HandoffState, InputId, JobActivity, Kind, Location,
    ModelOptions, ModelRef, PermissionMode, Prompt, PromptKey, Prompted, Run, RunState, Runtime,
    Session, SessionId, SessionOptions, SessionUpdate, SteerId, SurfaceActionError, Switch,
    TurnChange, TurnId, TurnInstant, TurnState, Unsteered, UploadAction,
};

use self::back::Back;
use self::command_refresh::{CommandCheck, CommandRefresh};
use self::find_bar::FindBar;
use self::held_rows::{HeldRows, Holder};
use self::side_chat::{side_question, Discarding};
use self::subagent::{OwnJoin, Subagent, Writer};
use self::waiting::SendRefusal;
use crate::configured::Configured;
use crate::{
    added_dirs::{AddedDirs, DirsAccess},
    auths::Auths,
    background::{
        processes::Processes, BackgroundList, BackgroundSurface, OpenHandler, Opens, OpensOutput,
        Sources, StopHandler,
    },
    bot::{BotKey, BotSession, Bots, Seat},
    bot_face::face,
    composer::{self, Composer, ComposerMode, ComposerState, McpLink},
    design::{self, more_beyond, scrolls, space, Tone, CONTENT_WIDTH, TOOL},
    failure,
    held_menu::HeldMenu,
    input_card::{InputCard, InputCardEvent, Queue, Shape},
    keys, link,
    link_menu::{self, MenuLink, Pick, Runs},
    live::Live,
    machines::{self, DaemonAction, Hold, Machines, Notice, Place, SessionKey},
    mcp_status::McpStatus,
    no_project,
    path_links::{LinksEvent, PathLinks},
    pictures::PictureRead,
    plan::PlanList,
    projects::Projects,
    pull_requests::{PrLink, PullRequests},
    rho_settings::RhoSettings,
    right_panel::{Owner, PanelRequest, Surface},
    session_list::{Activity, LiveSession, Origin, PrTree, PutOff, NEW_SESSION, UNTITLED},
    session_settings::{
        Asker, Availability, NeedsBypass, Reach, RefusedSwitch, Scope, SessionSettings,
        SettingsEvent, Turn,
    },
    settings::Settings,
    sidebar::{origin_tag, SidebarView},
    sign_in::SignInSlot,
    surface_view::{Carries, SurfaceEvent, SurfacePanel, Surfaces, Unkept},
    title_bar::{TitleBar, TitleFit, GIVES_WAY_FIRST},
    transcript::{
        find::Direction,
        latest_handoff,
        session_links::{linked_id, named_id},
        tail::TakeBack,
        ActionHandler, Chat, CopyText, Feed, Handlers, HandoffRetry, ItemContent, Linked,
        ModelLabels, MoveHandler, RetryHandler, Transcript, WheelTurn,
    },
    triggers::{self, Triggers},
    usage::UsageRing,
    view_focus::{secret_half_typed, secret_over, ViewFocus},
    web_link,
    window_fit::{self, Room},
    work::{deferred::OutputRetry, BrowserCalls, Browsing, Disclosure, WholeText},
    workspaces::{Workspace, WorkspaceRef},
};

/// How often what counts whole seconds redraws.
const TICK: Duration = Duration::from_secs(1);

/// The least that shows of what stands beside a request and the message: a row
/// of running work, with its focus ring.
const BESIDE_LEAST: Rems = Rems(2.125);

const CHANNEL_NOT_SENT: &str = "Message not sent. Write in Discord instead.";

/// What the app needs to hear from a session.
pub(crate) enum SessionEvent {
    /// What the sidebar shows of it changed; see [`SessionView::live`].
    LiveChanged,
    /// The saved session changed (a prompt was accepted or a turn ended);
    /// reload the session list.
    Saved,
    /// The view follows the session again and is caught up with it, after
    /// it may have missed some, such as a turn's end, which [`Self::Saved`]
    /// then never told.
    CaughtUp,
    OpenWaiting(SessionId),
    /// Open the session of a subagent this one started, nested under it.
    OpenSubagent {
        session: SessionId,
        /// The subagent's task, its title until its session says.
        title: SharedString,
    },
    /// Open another session on this one's machine, such as one this one
    /// started, from a card about it.
    GoToSession(SessionId),
    /// Open a session on a linked machine.
    GoToSessionOn(DaemonId, SessionId),
    /// Open a session a message links to, as its sidebar row does.
    GoToRow(SessionKey),
    /// A message links to a session that isn't listed, by its ID alone.
    NotListed(SessionKey),
    /// Show a session: one above this one, from the title bar, or this
    /// one, from a notice that outlasts it on screen.
    Show(WeakEntity<SessionView>),
    /// Go back to the session above this one, from the title bar.
    Back,
    /// Show the models of this bot's channels, in Settings.
    ChannelModels(BotKey),
    /// Start a new session in this one's project, from the title bar.
    NewSession,
    /// Show something of this session's in the right panel.
    Panel(PanelRequest),
    /// The session's model changed between turns, and with it what of the
    /// conversation its requests leave out.
    ModelChanged,
    /// A change of the settings was answered, whether made or refused, or
    /// none waits any more.
    SettingsAnswered,
    /// Start a side chat of this session, sending the prompt first if
    /// there is one; see [`SessionView::start_side_chat`].
    SideChat(Option<Rc<Prompt>>),
    /// This side chat's tab closed and its turn has ended: delete it.
    Discard,
    /// Start a new session on `Runtime` in this one's project, or a new
    /// lead in a lead's folder, as one whose runtime lost its conversation
    /// offers.
    StartFresh(Runtime),
    /// Follow this session again, as it now does: attached, as the user
    /// follows up a subagent whose run ended ([`SessionView::follow_up`]) or
    /// a turn runs in a restored one ([`SessionView::join_running`]), or
    /// observed, as the daemon refused that.
    FollowAgain,
    /// Open this saved session again, as its attach failed.
    OpenAgain,
}

/// Who writes the session, and where its view sits.
enum Role {
    /// A session the user started or opened, in the main pane.
    Main,
    /// A subagent's session, nested under the session that started it.
    Subagent(WeakEntity<SessionView>, Subagent),
    /// A side chat: a fork of the session, shown in a tab of its right
    /// panel.
    Side(WeakEntity<SessionView>),
}

/// How the session's events reach the view, as its machine's connection
/// is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    /// A connection follows the session, or is attaching to it.
    Following,
    /// The connection ended as the daemon restarted in place, and the app
    /// connects again by itself.
    Reconnecting,
    /// The connection's ssh link stalled or dropped, and the app dials the
    /// machine again by itself, as `Hold` was then.
    Waiting(Hold),
    /// The connection ended, and rho-ui can't tell a restart from a stop:
    /// the app connects again only when the user asks.
    Lost,
    /// The daemon refused to follow the session again, as when another
    /// client deleted it meanwhile, in these words. What the view showed
    /// stays; the next connection tries again.
    Refused(String),
}

/// Whether the views said that a link is down: one that is for a moment goes
/// unsaid ([`Machines::said_outage`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DropSaid {
    No,
    Yes,
}

/// How the app follows a session again, from [`SessionView::reattach`].
pub(crate) struct Follow {
    /// Where its events left off.
    pub(crate) cursor: Option<Cursor>,
    /// A subagent's session is observed, not attached to.
    pub(crate) observe: bool,
}

/// A turn, or a model change's handoff, the user asked to stop.
enum StoppingTurn {
    /// The one a sent prompt starts, before the daemon said its ID.
    Unnamed,
    Named(TurnId),
    /// It runs in no turn. `refuses` while this view's own model change
    /// waits on it, whose refusal then says only that it was stopped.
    Handoff {
        id: HandoffId,
        refuses: bool,
    },
}

/// When a message was sent, for one its turn may turn away.
struct SentAt {
    /// The turn that had ended last ([`Session::ended_turn`]).
    after: Option<TurnId>,
    /// How often the user had stopped a turn ([`SessionView::stops`]).
    stops: usize,
}

/// A prompt on its way to the daemon.
enum Outgoing {
    Upload(uploads::Upload),
    Fork(Rc<Prompt>),
    /// Sent; the daemon has yet to answer.
    Sent(Rc<Prompt>),
    /// Its try reached a daemon that was stopping, or a connection that
    /// ended, so its turn may or may not have begun. It goes again under
    /// the same key once an attach answers, which the daemon then takes
    /// as the same prompt. One sent while a settings change waits for the
    /// daemon's answer waits here too, and goes once the last is answered.
    Waiting(Unsent),
}

/// A prompt the daemon has yet to say it took.
struct Unsent {
    prompt: Prompt,
    /// What it does if a turn runs.
    during: During,
    /// Names every try of it, so that the daemon runs it once.
    key: PromptKey,
    /// When the user sent it.
    since: Instant,
    /// Whether it was tried before, so its turn may be long over.
    tried: bool,
    /// Whether a try's answer was lost with its connection, so its turn
    /// may have begun.
    unanswered: bool,
    /// The newest message of the conversation as it was first tried, by its
    /// ID.
    after: Option<String>,
}

impl Unsent {
    /// `prompt`, sent now and not tried yet.
    fn new(prompt: Prompt, during: During, cx: &App) -> Self {
        Self {
            prompt,
            during,
            key: PromptKey::generate(),
            since: cx.background_executor().now(),
            tried: false,
            unanswered: false,
            after: None,
        }
    }
}

/// A new session is ready. A saved session waits for the first response;
/// a desktop replay also has no authority to use the session's tools.
#[derive(Clone, Copy)]
pub(crate) enum Initial {
    New,
    Attach,
    Replay,
}

impl Initial {
    fn loading(self) -> Loading {
        match self {
            Self::New => Loading::Ready,
            Self::Attach | Self::Replay => Loading::Attaching,
        }
    }

    fn writer(self) -> Writer {
        match self {
            Self::New | Self::Attach => Writer::User,
            Self::Replay => Writer::Observing { join: false },
        }
    }
}

/// Whether the session is usable yet.
enum Loading {
    /// A new session, or a saved one whose replay has caught up.
    Ready,
    /// The attach to a saved session has not answered yet, or its replay
    /// has not caught up: its rows wait for the whole replay. Only
    /// `after_change` ends it, which the event that catches up and the
    /// attach's answer both reach.
    Attaching,
    /// The daemon replays the whole conversation to a session already
    /// shown, or all of it after a saved entry, as when it unloaded the
    /// session while the app let it go. Until the replay catches up, the
    /// rows stay as they were, drawn from the entries they were built
    /// from, `shown`; then `after_change` builds them again from the first
    /// entry that changed. The first `kept` stood
    /// ([`Continuity::Replaced`]), with their surfaces.
    Replaying { shown: Vec<Entry>, kept: usize },
    /// The attach failed.
    Failed(String),
}

impl Loading {
    /// The entries of `session` the rows were built from, once there are
    /// rows: while the daemon replays the whole conversation over what was
    /// shown, those it showed.
    fn drawn<'a>(&'a self, session: &'a Session) -> Option<&'a [Entry]> {
        match self {
            Self::Ready => Some(session.entries()),
            Self::Replaying { shown, .. } => Some(shown),
            Self::Attaching | Self::Failed(_) => None,
        }
    }
}

/// What a search across sessions asks find for in the session it opened,
/// once its history is in ([`SessionView::find_at`]).
struct PendingFind {
    query: String,
    /// The first match at or after the entry that shows this message is
    /// current; with none, the first from the top.
    at: Option<Location>,
}

/// What the sidebar's list says of a session; see
/// [`SessionView::sync_listed`].
#[derive(Default, PartialEq)]
struct Listed {
    /// The session's children it lists, which Agents shows: the ⋯ menu
    /// offers it while there are any.
    children: HashSet<SessionKey>,
    /// The linked machine that started the session for an outside agent
    /// there, with the MCP server token it called with, as the sidebar's
    /// row says.
    origin: Option<Origin>,
    /// Where Back goes; see [`SessionView::back`].
    back: Option<Back>,
    /// The children under it that wait for the person to open them, with
    /// their titles.
    put_off: Vec<(SessionId, String)>,
}

/// The machines' bots, one of which may speak in the session.
#[derive(Default)]
struct BotLink {
    bots: Option<(Entity<Bots>, Subscription)>,
    session: Option<BotSession>,
    /// Whether its machine has yet to say which sessions are its bot's.
    unsaid: bool,
}

/// How well a view has kept up with its session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pace {
    CaughtUp,
    /// The app let the session go, off screen, and hasn't followed it again.
    LetGo,
    /// Rho wouldn't open the session again off screen: showing it attaches,
    /// and whoever wrote it goes on ([`SessionView::put_off`]).
    PutOff,
    /// It follows the session again after it may have missed some, and
    /// hasn't caught up yet; see [`SessionEvent::CaughtUp`].
    Behind,
}

/// What a view saw of the requests that wait on a person
/// ([`Session::waits_on_person`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Waits {
    /// Nothing yet: one that waits once the view has caught up with the
    /// session began at a time it doesn't know.
    Unseen,
    /// None waited: the next begins as it comes.
    Nothing,
    /// The first came at this moment.
    Since(TurnInstant),
}

impl Waits {
    fn since(self) -> Option<TurnInstant> {
        match self {
            Self::Since(since) => Some(since),
            Self::Unseen | Self::Nothing => None,
        }
    }
}

pub(crate) struct SessionView {
    daemon: Daemon,
    session: Session,
    /// The session's directory, on its machine.
    cwd: Place,
    /// The workspace and branch, for the header.
    workspace: WorkspaceRef,
    role: Role,
    writer: Writer,
    own_join: OwnJoin,
    /// How far a side chat whose tab closed is from being deleted.
    discarding: Discarding,
    /// The daemon stopped sending an observed session's events, as when a
    /// subagent's run ends: what it shows is all there is until it is
    /// observed again.
    unloaded: bool,
    loading: Loading,
    transcript: Transcript,
    composer: Entity<ComposerState>,
    settings: Entity<SessionSettings>,
    /// The sign-in its model's auth profile needs, while it is signed out;
    /// see [`Self::with_sign_in`].
    sign_in: Option<SignInSlot>,
    /// The directories the session reaches besides its workspace, in the
    /// title bar.
    added_dirs: Entity<AddedDirs>,
    /// Pull requests for child cards and the panel.
    prs: Option<(Entity<PullRequests>, Subscription)>,
    /// The menu of a link in the transcript, while one is open.
    link_menu: Entity<HeldMenu>,
    /// Where the title bar reads the session's machine.
    machines: Entity<Machines>,
    /// Where the transcript reads what the sessions its steps acted on are
    /// doing, and a subagent's session its own runtime, kept up to date as
    /// it changes; see [`Self::with_session_list`].
    session_list: Option<(Entity<SidebarView>, Subscription)>,
    bot: BotLink,
    pub(crate) owner: Option<WeakEntity<crate::app::RhoApp>>,
    /// What the sidebar's list says of the session.
    listed: Listed,
    /// The session on screen when the user opened this one, if any, which
    /// Back prefers to its starter.
    opened_from: Option<SessionKey>,
    /// The oldest open request, while there is one, and its events.
    card: Option<(Entity<InputCard>, Subscription)>,
    /// How tall the view was drawn last, which caps the card's height.
    height: Pixels,
    /// A prompt on its way to the daemon.
    outgoing: Option<Outgoing>,
    reactions: reactions::Sending,
    /// Why the composer's message stayed there on the last send, shown
    /// while it holds, and that message.
    refused: Option<(SendRefusal, Prompt)>,
    /// Messages between leaving the composer and acknowledgement. Multiple
    /// steers and side questions may be outstanding at the same time.
    in_flight: Vec<Rc<Prompt>>,
    /// The read of the session's commands in flight; see
    /// [`command_refresh`].
    command_refresh: CommandRefresh,
    /// A side chat's first prompt, sent once the replay of the conversation
    /// it forked has caught up, so its turn is the newest.
    opening: Option<Prompt>,
    /// How the session's events reach the view.
    link: Link,
    /// Whether the views said that the link is down, since it began to wait.
    drop_said: DropSaid,
    /// How many attaches have answered: a prompt's try that failed as the
    /// connection ended goes again at once if one answered since it went,
    /// and a tool output fetch's failure from before one is old news.
    attachments: u64,
    pace: Pace,
    /// What the user asked to stop, until another turn runs or the daemon
    /// couldn't stop it.
    stopping_turn: Option<StoppingTurn>,
    /// How often the user asked to stop a turn: a message sent before the
    /// last starts none.
    stops: usize,
    /// The sent messages the agent hasn't read, as the transcript's end
    /// shows them.
    unread: unread::UnreadMessages,
    /// What [`Self::follow_turn`] last followed.
    followed: TurnState,
    /// The turn the user stopped here, until it ended: the first message
    /// that waits then goes in the composer.
    stopped: Option<TurnId>,
    /// Background work the user asked to stop that still runs.
    stopping: Vec<BackgroundId>,
    /// The subagent and workflow runs the session started, as the daemon's
    /// job list last said; see [`Self::set_runs`].
    runs: Vec<Run>,
    /// The session's background processes as the daemon reads them, and
    /// the output the user follows.
    processes: Entity<Processes>,
    /// The first prompt was accepted, so the session is saved.
    prompted: bool,
    /// When the held message was sent, if behind an unanswered prompt.
    held_since: Option<Instant>,
    /// When the running turn started.
    busy_since: Option<TurnInstant>,
    /// What the view saw of the requests that wait on a person.
    waits: Waits,
    /// What the sidebar was last told in [`SessionEvent::LiveChanged`];
    /// `None` once the view follows the session again, so the app hears of
    /// it when it has caught up, whatever changed.
    reported: Option<LiveSession>,
    /// The kind of session the added directories are worded for.
    kind: Kind,
    /// A request failed outside a turn, such as a settings change.
    error: Option<String>,
    /// The refused model switch whose error shows, with the error: a
    /// handoff's until the transcript says why
    /// ([`Self::drop_explained_error`]).
    refused_switch: Option<(String, RefusedSwitch)>,
    /// What was checked of the last turn's failure.
    failed_turn: Option<recovery::FailedTurn>,
    /// The failed turn the user was offered a sign-in for: once its agent
    /// is signed in, that came after.
    signed_out_turn: Option<TurnId>,
    /// The last turn, if it failed for want of a sign-in.
    unauthenticated: Option<recovery::Unauthenticated>,
    /// Where the running work and the plan are scrolled to.
    beside: ScrollHandle,
    /// The surfaces the session's `ui` calls showed.
    surfaces: Surfaces,
    /// Whether the agent's todo list above the composer is open.
    plan: Disclosure,
    /// Where that selection's ends are.
    held_rows: Rc<RefCell<HeldRows>>,
    /// The find bar over the transcript, while open.
    find: Option<FindBar>,
    /// What was said with another session, while that is open.
    messages: Option<messages::Messages>,
    /// Where [`Self::find_at`] wants find's current match, until the
    /// transcript is built.
    pending_find: Option<PendingFind>,
    /// Its pages of older history.
    paging: older::Paging,
    focus: ViewFocus,
    _subscriptions: Vec<Subscription>,
    /// What the title bar reads besides the session.
    title_bar: TitleBarSources,
    /// How much of the title bar shows.
    title_fit: Entity<TitleFit>,
    /// The session's MCP servers, once it is loaded, for the mark in the
    /// composer's footer; a subagent's session, with no composer, has none.
    mcp: Option<Entity<McpStatus>>,
    /// The notice that hooks of the session don't run.
    hooks_notice: Option<hooks_notice::HooksNotice>,
    /// The live line and the pill, drawn over this view.
    live: Entity<Live>,
    needs_you: needs_you::NeedsYou,
    /// A turn ended well out of the person's sight, below what they read, and
    /// they have not gone there since.
    ended_above: bool,
    /// Redraws what counts up while a prompt or the link waits.
    _tick: Task<()>,
    /// The session's model as the view last saw it, which
    /// [`SessionEvent::ModelChanged`] follows.
    model: Option<ModelRef>,
    /// The session's conversation tree, and the moves along it that its
    /// messages offer; see [`history`].
    history: history::History,
    /// The conversation tree as the turn rail shows it.
    rail: turns::RailTree,
}

/// What a session's title bar reads besides the session.
#[derive(Default)]
struct TitleBarSources {
    /// The user's projects, which say which of a plain session's added
    /// directories it names; see [`SessionView::with_projects`]. `None`
    /// for a subagent's view, which names its root session's.
    projects: Option<Entity<Projects>>,
    /// The triggers, for those that run in the session; see
    /// [`SessionView::with_triggers`].
    triggers: Option<(Entity<Triggers>, Subscription)>,
    /// What redraws it: for a subagent's view, the sessions above it, as
    /// they are renamed, and its root's projects; else the projects.
    _redraws: Vec<Subscription>,
}

impl EventEmitter<SessionEvent> for SessionView {}

impl SessionView {
    fn machines_changed(&mut self, cx: &mut Context<'_, Self>) {
        self.sync_sessions(cx);
        let remote = self.machines.read(cx).upload_label(&self.cwd.machine);
        self.composer
            .update(cx, |composer, cx| composer.set_remote(remote, cx));
        let machines = self.machines.read(cx);
        if matches!(self.link, Link::Waiting(_))
            && machines.said_outage(&self.key().machine).is_some()
        {
            self.drop_said = DropSaid::Yes;
        }
        cx.notify();
    }

    /// Whether the running turn shows as it was last known: through a link
    /// that is down for a moment, but not once the views say that it is.
    fn follows_turn(&self) -> bool {
        match self.link {
            Link::Following => true,
            Link::Waiting(_) => self.drop_said == DropSaid::No,
            Link::Reconnecting | Link::Lost | Link::Refused(_) => false,
        }
    }

    /// A saved session starts as [`Loading::Attaching`] until its replay
    /// has caught up.
    pub(crate) fn new(
        daemon: Daemon,
        session: Session,
        workspace: WorkspaceRef,
        machines: &Entity<Machines>,
        initial: Initial,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let cwd = workspace.read(cx).place().clone();
        let transcript = Transcript::new(&cwd, workspace.table(), cx);
        let remote = machines.read(cx).upload_label(&cwd.machine);
        let composer = cx.new(|cx| ComposerState::new(remote, window, cx));
        let input = composer.read(cx).input().clone();
        let settings = Self::settings_of(&daemon, &session, window, cx);
        let title_fit = cx.new(|_| TitleFit::new());
        let processes = cx.new(|_| Processes::new(daemon.clone(), session.id().clone()));
        let mut subscriptions = vec![
            cx.observe(&title_fit, |_, _, cx| cx.notify()),
            cx.subscribe_in(&settings, window, Self::on_settings_event),
            cx.observe(&settings, Self::on_settings_changed),
            // The rows say what the daemon read of each process.
            cx.observe(&processes, |_, _, cx| cx.notify()),
            cx.observe_window_activation(window, |_, _, cx| cx.notify()),
            // The title bar shows the project and the machine, which
            // can change.
            cx.observe(workspace.table(), |_, _, cx| cx.notify()),
            cx.observe(machines, |this, _, cx| this.machines_changed(cx)),
            cx.subscribe_in(&input, window, Self::on_composer_input),
            // Attachments added or removed.
            cx.observe(&composer, |this, _, cx| this.message_changed(cx)),
            Self::watch_for_commands(&input, window, cx),
        ];
        subscriptions.extend(Self::follow_transcript(&transcript, window, cx));
        let mut view = Self {
            added_dirs: Self::listed_dirs(&daemon, &session, &workspace, window, cx),
            beside: ScrollHandle::new(),
            surfaces: Surfaces::new(cwd.clone(), workspace.table().clone()),
            daemon,
            session,
            cwd,
            workspace,
            role: Role::Main,
            writer: initial.writer(),
            own_join: OwnJoin::default(),
            discarding: Discarding::No,
            unloaded: false,
            // A resumed session is already saved.
            prompted: !matches!(initial, Initial::New),
            loading: initial.loading(),
            transcript,
            composer,
            settings,
            link_menu: cx.new(|_| HeldMenu::default()),
            sign_in: None,
            prs: None,
            machines: machines.clone(),
            session_list: None,
            bot: BotLink::default(),
            owner: None,
            listed: Listed::default(),
            opened_from: None,
            card: None,
            height: Pixels::ZERO,
            outgoing: None,
            reactions: reactions::Sending::default(),
            refused: None,
            in_flight: Vec::new(),
            command_refresh: CommandRefresh::default(),
            opening: None,
            link: Link::Following,
            drop_said: DropSaid::No,
            attachments: 0,
            pace: Pace::CaughtUp,
            stopping_turn: None,
            stops: 0,
            unread: unread::UnreadMessages::default(),
            followed: TurnState::Idle,
            stopped: None,
            stopping: Vec::new(),
            runs: Vec::new(),
            processes,
            held_since: None,
            busy_since: None,
            waits: Waits::Unseen,
            reported: None,
            kind: Kind::Session,
            error: None,
            refused_switch: None,
            failed_turn: None,
            signed_out_turn: None,
            unauthenticated: None,
            plan: Disclosure::default(),
            held_rows: Rc::default(),
            find: None,
            messages: None,
            pending_find: None,
            paging: older::Paging::default(),
            focus: ViewFocus::new(input, window, cx),
            _subscriptions: subscriptions,
            title_bar: TitleBarSources::default(),
            title_fit,
            mcp: None,
            hooks_notice: None,
            live: Live::of(cx),
            needs_you: needs_you::NeedsYou::default(),
            ended_above: false,
            _tick: Self::tick(cx),
            model: None,
            history: history::History::default(),
            rail: turns::RailTree::default(),
        };
        view.initialize(window, cx);
        view
    }

    fn settings_of(
        daemon: &Daemon,
        session: &Session,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Entity<SessionSettings> {
        cx.new(|cx| {
            SessionSettings::new(
                daemon.clone(),
                Some(session.id().clone()),
                session.options(),
                Scope::Session,
                window,
                cx,
            )
        })
    }

    fn initialize(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.sync_link_dirs(cx);
        self.transcript
            .sync(self.session.entries(), Feed::Replay, cx);
        self.sync_video_link(cx);
        self.sync_settings(window, cx);
        self.sync_kind(window, cx);
        self.connect_composer(cx);
        self.reported = Some(self.live());
    }

    /// The session's added directories, listed only until
    /// [`Self::with_projects`] lets the user add.
    fn listed_dirs(
        daemon: &Daemon,
        session: &Session,
        workspace: &WorkspaceRef,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Entity<AddedDirs> {
        AddedDirs::of_session(
            daemon,
            session,
            workspace,
            DirsAccess::ListOnly,
            Kind::Session,
            window,
            cx,
        )
    }

    /// Redraws every [`TICK`] while the daemon has yet to answer a prompt,
    /// for the message held behind it, or the session waits on its link, for
    /// how long it has. A running turn's time is [`Live`]'s.
    fn tick(cx: &Context<'_, Self>) -> Task<()> {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            let tick = this.update(cx, |this, cx| {
                if this.outgoing.is_some() || matches!(this.link, Link::Waiting(_)) {
                    cx.notify();
                }
            });
            if tick.is_err() {
                break;
            }
        })
    }

    /// The session of a subagent that `parent` started, whose observe has
    /// not answered yet. It works where its parent does, and only lists
    /// its added directories: only its run changes them.
    pub(crate) fn subagent(
        daemon: Daemon,
        session: Session,
        parent: &Entity<SessionView>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let (workspace, machines) = {
            let parent = parent.read(cx);
            (parent.workspace.clone(), parent.machines.clone())
        };
        let view = Self::new(
            daemon,
            session,
            workspace,
            &machines,
            Initial::Attach,
            window,
            cx,
        );
        Self {
            role: Role::Subagent(parent.downgrade(), Subagent::default()),
            writer: Writer::Run,
            title_bar: Self::titled_under(parent, cx),
            ..view
        }
    }

    /// Turns the view of a session opened by itself into the one of a
    /// subagent of `parent`, as [`Self::subagent`] makes it: the list had
    /// no parent for it then.
    pub(crate) fn nest_under(
        &mut self,
        parent: &Entity<SessionView>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.title_bar = Self::titled_under(parent, cx);
        self.added_dirs =
            Self::listed_dirs(&self.daemon, &self.session, &self.workspace, window, cx);
        self.prs = None;
        self.role = Role::Subagent(parent.downgrade(), Subagent::default());
        self.sync_runtime(cx);
        if self.pace == Pace::LetGo {
            self.let_go(cx);
        }
        cx.notify();
    }

    /// What the title bar of a session under `parent` shows: every session
    /// above it, and the projects of the one at the top.
    fn titled_under(parent: &Entity<SessionView>, cx: &mut Context<'_, Self>) -> TitleBarSources {
        let mut renamed = Vec::new();
        let mut above = Some(parent.clone());
        while let Some(session) = above {
            renamed.push(cx.subscribe(&session, |_, _, event: &SessionEvent, cx| {
                if matches!(event, SessionEvent::LiveChanged) {
                    cx.notify();
                }
            }));
            let (projects, parent) = {
                let session = session.read(cx);
                (session.title_bar.projects.clone(), session.parent())
            };
            if let Some(projects) = projects {
                renamed.push(cx.observe(&projects, |_, _, cx| cx.notify()));
            }
            above = parent;
        }
        TitleBarSources {
            projects: None,
            triggers: None,
            _redraws: renamed,
        }
    }

    /// A side chat of `parent`: its fork, whose attach has not answered
    /// yet. It works where its parent does, and sends `prompt` once the
    /// attach answers.
    pub(crate) fn side(
        daemon: Daemon,
        session: Session,
        parent: &Entity<SessionView>,
        prompt: Option<Prompt>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let (workspace, machines) = {
            let parent = parent.read(cx);
            (parent.workspace.clone(), parent.machines.clone())
        };
        let view = Self::new(
            daemon,
            session,
            workspace,
            &machines,
            Initial::Attach,
            window,
            cx,
        );
        Self {
            role: Role::Side(parent.downgrade()),
            opening: prompt,
            ..view
        }
    }

    /// Lets the user add directories to the session from its title bar,
    /// and offers `projects`, the user's, to add. A subagent's session
    /// never gets this, and a side chat has no title bar.
    pub(crate) fn with_projects(
        self,
        projects: &Entity<Projects>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let added_dirs = AddedDirs::of_session(
            &self.daemon,
            &self.session,
            &self.workspace,
            DirsAccess::Add(projects.clone()),
            self.kind(cx),
            window,
            cx,
        );
        if !self.holds() {
            added_dirs.update(cx, |dirs, cx| dirs.set_refused(self.unheld_why(), cx));
        }
        Self {
            added_dirs,
            title_bar: TitleBarSources {
                projects: Some(projects.clone()),
                triggers: None,
                _redraws: vec![cx.observe(projects, |_, _, cx| cx.notify())],
            },
            ..self
        }
    }

    /// Offers the sign-in the session's model needs, above the composer,
    /// while its auth profile is signed out on its machine, as `auths`
    /// says, and names the model list's providers as it lists them. A
    /// subagent's session has no composer, so it gets neither.
    pub(crate) fn with_sign_in(
        mut self,
        auths: Entity<Auths>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let machine = self.cwd.machine.clone();
        self.settings.update(cx, |settings, cx| {
            settings.follow_providers(&auths, machine.clone(), window, cx);
        });
        self.sign_in = Some(SignInSlot::new(
            auths,
            machine,
            Self::model_auth,
            window,
            cx,
        ));
        self
    }

    /// Names `Default` for the sessions it starts after the model rho's
    /// config names on the session's machine, as `rho_settings` keeps it.
    pub(crate) fn with_rho_settings(
        self,
        rho_settings: &Entity<RhoSettings>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let machine = self.cwd.machine.clone();
        self.settings.update(cx, |settings, cx| {
            settings.follow_config(rho_settings, machine, window, cx);
        });
        self
    }

    /// Says over the composer when hooks of the session don't run
    /// ([`hooks_notice`]), as `configured`'s files are fixed too.
    pub(crate) fn with_hooks(
        mut self,
        rho_settings: &Entity<RhoSettings>,
        configured: &Entity<Configured>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        self.hooks_notice = Some(hooks_notice::HooksNotice::new(
            rho_settings.clone(),
            configured,
            self.session.id(),
            cx,
        ));
        if matches!(self.loading, Loading::Ready) {
            self.read_hooks(cx);
        }
        self
    }

    /// Uses `prs` for the panel and child cards.
    /// A subagent's session gets none: the sidebar, which has the PRs of
    /// its sessions listed, doesn't list it.
    pub(crate) fn with_pull_requests(
        mut self,
        prs: Entity<PullRequests>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let redraw = cx.observe(&prs, |this, _, cx| {
            this.sync_sessions(cx);
            cx.notify();
        });
        self.prs = Some((prs, redraw));
        self.sync_sessions(cx);
        self
    }

    /// Shows the triggers that run in the session in its title bar, as
    /// `triggers` has them.
    pub(crate) fn with_triggers(
        mut self,
        triggers: Entity<Triggers>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let redraw = cx.observe(&triggers, |_, _, cx| cx.notify());
        self.title_bar.triggers = Some((triggers, redraw));
        self
    }

    /// What the view follows in `transcript`: its scroll position, for the
    /// jump-to-latest button, a picture a message shows being read, and its
    /// links.
    fn follow_transcript(
        transcript: &Transcript,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> [Subscription; 5] {
        [
            cx.observe_global::<Settings>(|this, cx| {
                if matches!(this.loading, Loading::Ready) {
                    this.transcript
                        .streaming_changed(this.session.entries(), cx);
                }
            }),
            cx.observe_global::<Theme>(|this, cx| this.transcript.find_recolored(cx)),
            cx.observe_in(transcript.scroller(), window, Self::scroller_changed),
            cx.subscribe(transcript.pictures(), |this, _, read: &PictureRead, cx| {
                this.transcript.picture_read(read, cx);
                cx.notify();
            }),
            cx.subscribe_in(transcript.links(), window, Self::on_links_event),
        ]
    }

    /// Shows what the sessions the transcript's steps acted on are doing, as
    /// their rows in `sidebar` say, such as a worker a lead prompted.
    pub(crate) fn with_session_list(
        mut self,
        sidebar: Entity<SidebarView>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let sync = cx.observe_in(&sidebar, window, |this, _, window, cx| {
            this.sync_sessions(cx);
            this.transcript.sync_session_links(cx);
            let entries = this.loading.drawn(&this.session).unwrap_or_default();
            this.transcript.renamed(entries, cx);
            this.sync_runtime(cx);
            this.sync_listed(cx);
            this.sync_bot(window, cx);
        });
        (self.transcript.links()).update(cx, |links, _| links.set_sidebar(sidebar.clone()));
        self.session_list = Some((sidebar, sync));
        self.sync_sessions(cx);
        self.sync_runtime(cx);
        self.sync_listed(cx);
        self
    }

    /// Shows the session as its machine's bot's, if it is one of those, and
    /// takes no messages once its channel has another.
    pub(crate) fn with_bots(
        mut self,
        bots: Entity<Bots>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let sync = cx.observe_in(&bots, window, |this, _, window, cx| {
            this.sync_bot(window, cx);
        });
        self.bot.bots = Some((bots, sync));
        self.sync_bot(window, cx);
        self
    }

    /// Tells the card what to call the account that asked for work.
    fn name_asker(&self, cx: &mut Context<'_, Self>) {
        let (Some((card, _)), Some((bots, _))) = (&self.card, &self.bot.bots) else {
            return;
        };
        let request = card.read(cx).request();
        if let Some(asker) = request.work().and_then(|work| work.asker.as_ref()) {
            let machine = self.key().machine;
            // Away, its bot isn't known: the name found before stays.
            if !bots.read(cx).is_read(&machine) && card.read(cx).has_asker() {
                return;
            }
            let name = bots.read(cx).called(&machine, asker);
            card.update(cx, |card, cx| card.name_asker(name.into(), cx));
        }
    }

    /// Says what a model picked here is for, where the bot answers elsewhere
    /// too.
    fn sync_reach(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let bots = self.bot.bots.as_ref().map(|(bots, _)| bots.read(cx));
        let reach = match (self.bot_session(), bots) {
            (Some(bot), _) if matches!(bot.seat, Seat::Channel { .. }) => Reach::Channel,
            (Some(bot), Some(bots)) => (bot.owner())
                .filter(|owner| bots.channels(owner).next().is_some())
                .map_or(Reach::Session, |owner| Reach::Chat(owner.clone())),
            _ => Reach::Session,
        };
        self.settings
            .update(cx, |settings, cx| settings.set_reach(reach, window, cx));
    }

    fn sync_bot(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let (Some((sidebar, _)), Some((bots, _))) = (&self.session_list, &self.bot.bots) else {
            return;
        };
        let key = self.key();
        let channel = sidebar.read(cx).list().bot_channel(&key);
        let was = self.bot.session.as_ref();
        let bots = bots.read(cx);
        let session = bots.session(&key, channel, was);
        let was_unsaid = std::mem::replace(&mut self.bot.unsaid, !bots.is_read(&key.machine));
        let new_faces = self.transcript.set_bots(bots.faces());
        let reached = bots.reached();
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        // While its bots aren't known, the names found before stay.
        let new_names = (bots.discord_names(&key.machine))
            .is_some_and(|names| self.transcript.name_discord(names, entries, cx));
        if self.transcript.set_reached(reached, cx) || new_faces || new_names {
            cx.notify();
        }
        self.name_asker(cx);
        if session == self.bot.session {
            self.sync_reach(window, cx);
            if was_unsaid && self.has_tree() {
                self.read_rail_tree(cx);
                self.read_history(window, cx);
            }
            return;
        }
        let chat = session.as_ref().map(|session| Chat {
            private: session.seat == Seat::Private,
            details: session.details,
        });
        self.bot.session = session;
        if self.in_channel() {
            self.command_refresh.cancel_send();
            self.dismiss_quote(cx);
            if self.on_message(window, cx) {
                window.focus(self.focus.quiet(), cx);
            }
        }
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        self.transcript.set_chat(chat, entries, cx);
        self.sync_marks(cx);
        self.sync_kind(window, cx);
        self.sync_settings(window, cx);
        self.sync_reach(window, cx);
        self.forget_tree(cx);
        cx.notify();
    }

    /// Whether its folder is in a repository.
    pub(crate) fn has_repository(&self, cx: &App) -> bool {
        self.workspace.read(cx).branch.is_some()
    }

    /// What the session is of its machine's bot, if anything.
    pub(crate) fn bot_session(&self) -> Option<&BotSession> {
        self.bot.session.as_ref()
    }

    /// Reads what the sidebar's list says of the session, redrawing only when
    /// that changed: the view is cached, and the sidebar's redraws don't
    /// redraw it.
    fn sync_listed(&mut self, cx: &mut Context<'_, Self>) {
        let Some((sidebar, _)) = &self.session_list else {
            return;
        };
        self.sync_started_source(cx);
        self.name_acted_on(cx);
        let list = sidebar.read(cx).list();
        let key = self.key();
        let listed = Listed {
            children: list.children_of(&key).map(|row| row.id.clone()).collect(),
            origin: list.row(&key).and_then(|row| list.origin(row)),
            back: Back::from_list(list, &key, self.opened_from.as_ref()),
            put_off: list.children_put_off(&key),
        };
        if listed != self.listed {
            self.listed = listed;
            cx.notify();
        }
    }

    /// Resolve a batch of links in the sending machine's namespace. Its
    /// records of the children identify them even after it reuses a name.
    pub(crate) fn session_targets<'a>(
        &'a self,
        cx: &'a App,
    ) -> impl Fn(&SessionId) -> Option<SessionKey> + 'a {
        let from = &self.cwd.machine;
        let remote = std::cell::LazyCell::new(move || {
            let list = self.session_list.as_ref()?.0.read(cx).list();
            let mut heard = HashMap::new();
            for row in list.rows() {
                let Some(child) = &row.heard else { continue };
                if row
                    .parent_id()
                    .is_some_and(|parent| parent.machine == *from)
                {
                    heard
                        .entry((child.machine.as_ref(), row.id.id.as_str()))
                        .and_modify(|target| *target = None)
                        .or_insert(Some(&row.id));
                }
            }
            Some((list, heard, self.machines.read(cx).live_links(from)))
        });
        move |id| {
            let Some((name, session)) = id.as_str().rsplit_once(':') else {
                return Some(SessionKey::new(from.clone(), id.clone()));
            };
            let (list, heard, links) = remote.as_ref()?;
            if let Some(target) = heard.get(&(name, session)) {
                return target.cloned();
            }
            let mut named = links.iter().filter(|link| link.name == name);
            let link = named.next()?;
            named
                .next()
                .is_none()
                .then(|| SessionKey::new(list.machine_of(&link.machine), session.into()))
        }
    }

    /// Tells the transcript what the sessions its steps and children's
    /// cards link to are and do, as their rows say, redrawing only when
    /// that changed: the sidebar changes far more often than any one
    /// session.
    fn sync_sessions(&mut self, cx: &mut Context<'_, Self>) {
        let Some((sidebar, _)) = &self.session_list else {
            return;
        };
        let sidebar = sidebar.read(cx);
        let prs = self.prs.as_ref().map(|(prs, _)| prs.read(cx));
        // Each once: a lead prompts and waits on the same worker many times.
        let mut senders = HashMap::new();
        let named: HashSet<&SessionId> = self
            .session
            .entries()
            .iter()
            .filter_map(|entry| match entry {
                Entry::Tool(tool) => tool.session(),
                Entry::Child(child) => child.link().session(),
                Entry::User(message) => {
                    if let Some(rho_ui_core::Origin::Session {
                        id,
                        on: Some(on),
                        title: None,
                    }) = message.origin()
                    {
                        let key = SessionKey::new(sidebar.list().machine_of(on), id.clone());
                        if let Some(title) = sidebar.row(&key).and_then(|row| row.title.as_ref()) {
                            senders.insert(message.id().to_owned(), SharedString::from(title));
                        }
                    }
                    None
                }
                _ => None,
            })
            .collect();
        let here = self.key();
        let sessions = {
            let resolve = self.session_targets(cx);
            named
                .into_iter()
                .filter_map(|id| {
                    let key = resolve(id)?;
                    let row = sidebar.row(&key)?;
                    let child = row
                        .parent
                        .as_ref()
                        .filter(|parent| parent.id == here)
                        .map(|parent| parent.child.clone());
                    let pr = prs.and_then(|prs| prs.card_mark(&key)).cloned();
                    let linked = Linked {
                        title: row.title.as_ref().map(SharedString::from),
                        status: row.status(),
                        listed: true,
                        runtime: row.runtime,
                        child,
                        pr,
                    };
                    Some((id.clone(), linked))
                })
                .collect()
        };
        if self
            .transcript
            .set_sessions(sessions, senders, self.session.entries(), cx)
        {
            cx.notify();
        }
    }

    fn on_composer_input(
        &mut self,
        _: &Entity<TextareaState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match event {
            event if composer::sends(event, cx) => self.send(window, cx),
            InputEvent::Change => self.message_changed(cx),
            _ => {}
        }
    }

    /// The auth profile the session's model runs on, once known.
    fn model_auth(&self) -> Option<&str> {
        self.session.auth()
    }

    /// The daemon of the session's machine, which changes as the session
    /// is followed again on another connection.
    pub(crate) fn daemon(&self) -> &Daemon {
        &self.daemon
    }

    pub(crate) fn detached(&mut self, cx: &mut Context<'_, Self>) {
        self.session.detached();
        cx.notify();
    }

    pub(crate) fn export_attachment(&self) -> Option<(&str, u64)> {
        (self.link == Link::Following && !self.unloaded && matches!(self.loading, Loading::Ready))
            .then_some((
                self.session.attached_workspace()?.to_str()?,
                self.attachments,
            ))
    }

    pub(crate) fn untouched_replay(&self, cx: &App) -> bool {
        self.attachments == 0
            && self.writer == (Writer::Observing { join: false })
            && self.composer.read(cx).is_empty(cx)
    }

    pub(crate) fn joining_live_observer(&self) -> bool {
        matches!(self.writer, Writer::Joining { .. })
            && !self.unloaded
            && self.attachments != 0
            && self.link == Link::Following
    }

    pub(crate) fn join_failed(
        &mut self,
        error: &DaemonError,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let own = self.leave_own_join();
        self.command_refresh.cancel_send();
        self.give_back_waiting(window, cx);
        if !own {
            self.unjoin();
            self.error = Some(error.to_string());
        }
        cx.notify();
    }

    /// A callback may finish after the restored family was retired. Only
    /// the owner who takes the message can return or commit it.
    fn finish_message(&mut self, prompt: &Rc<Prompt>) -> bool {
        let Some(index) = self
            .in_flight
            .iter()
            .position(|pending| Rc::ptr_eq(pending, prompt))
        else {
            return false;
        };
        self.in_flight.remove(index);
        true
    }

    /// Marking the row active acknowledges unread work. A passive replay
    /// isn't seen until its conversation can actually be shown.
    pub(crate) fn visible_root(&self, cx: &App) -> Option<SessionKey> {
        if self.awaiting_join()
            && (self.writer != Writer::Observer
                || self.link != Link::Following
                || !matches!(self.loading, Loading::Ready)
                || self.session.is_replaying())
        {
            return None;
        }
        Some(self.root_id(cx))
    }

    pub(crate) fn retire(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.set_link(Link::Lost, window, cx);
        self.give_back_opening(window, cx);
    }

    pub(crate) fn recover_composer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<Entity<ComposerState>> {
        if let Some(Outgoing::Sent(prompt)) = &self.outgoing {
            let prompt = Prompt::clone(prompt);
            let prompt = self.with_held(prompt);
            self.give_back(prompt, window, cx);
            self.warn_maybe_sent(cx);
        }
        for message in std::mem::take(&mut self.in_flight).into_iter().rev() {
            self.give_back(Rc::unwrap_or_clone(message), window, cx);
        }
        let unread: Vec<_> = self
            .session
            .pending_steers()
            .filter(|steer| steer.can_withdraw())
            .map(|steer| steer.prompt().clone())
            .collect();
        for message in unread.into_iter().rev() {
            self.give_back(message, window, cx);
        }
        self.give_back_dropped_steers(window, cx);
        self.take_back_held(window, cx);
        self.recover_upload(window, cx).or_else(|| {
            self.composer
                .read(cx)
                .has_message(cx)
                .then(|| self.composer.clone())
        })
    }

    /// The session's browser, once its controls are available.
    pub(crate) fn browser(&self) -> Option<&rho_ui_core::SessionBrowser> {
        self.session.browser().filter(|_| !self.awaiting_join())
    }

    /// How the session's events reach the view.
    pub(crate) fn link(&self) -> &Link {
        &self.link
    }

    /// Where the session's newest browser call acted on its page.
    pub(crate) fn browser_mark(&self) -> Option<rho_ui_core::BrowserMark<'_>> {
        self.session.browser_mark()
    }

    /// The names the session's models go by, as its options and the
    /// daemon's runtimes list them.
    pub(crate) fn model_labels(&self, cx: &App) -> ModelLabels<'_> {
        self.transcript.model_labels(cx)
    }

    /// The session, and the machine it is on.
    pub(crate) fn key(&self) -> SessionKey {
        SessionKey::new(self.cwd.machine.clone(), self.session.id().clone())
    }

    /// The session that started this one, or that a side chat forks, while
    /// it is open.
    pub(crate) fn parent(&self) -> Option<Entity<SessionView>> {
        match &self.role {
            Role::Main => None,
            Role::Subagent(parent, _) | Role::Side(parent) => parent.upgrade(),
        }
    }

    /// Why the session's runtime can't do `capability`, as the daemon
    /// says; `None` when it can, or before the daemon says.
    pub(crate) fn unavailable(&self, capability: Capability) -> Option<SharedString> {
        if matches!(capability, Capability::SideChat) && self.awaiting_join() {
            return Some("Select this session in the sidebar before starting a side chat.".into());
        }
        let why = self.session.engine().unavailable(capability)?;
        Some(SharedString::from(why.to_owned()))
    }

    /// Whether this is a subagent's session, nested under its parent.
    pub(crate) fn is_subagent(&self) -> bool {
        matches!(self.role, Role::Subagent(..))
    }

    /// Whether this is a side chat, in the right panel.
    pub(crate) fn is_side(&self) -> bool {
        matches!(self.role, Role::Side(_))
    }

    /// Whether the sidebar lists the session: not a subagent's, nor a side
    /// chat, which show under the session they belong to.
    pub(crate) fn is_listed(&self) -> bool {
        matches!(self.role, Role::Main)
    }

    /// A restored conversation has no session controls until it is attached.
    fn awaiting_join(&self) -> bool {
        self.is_listed() && !self.holds()
    }

    pub(crate) fn can_remember(&self) -> bool {
        self.is_listed()
            && self.prompted
            && self.holds()
            && (self.attachments != 0 || matches!(self.loading, Loading::Ready))
    }

    /// The session at the top of this one's nesting: itself, unless it is
    /// a subagent's or a side chat.
    pub(crate) fn root_id(&self, cx: &App) -> SessionKey {
        match self.parent() {
            Some(parent) => parent.read(cx).root_id(cx),
            None => self.key(),
        }
    }

    /// Where the session, put off, says that it needs the person.
    pub(crate) fn waits_in(&self, cx: &App) -> PutOff {
        PutOff {
            row: self.root_id(cx),
            child: match self.role {
                Role::Main => None,
                Role::Side(_) => Some(Surface::SideChat.label().to_owned()),
                Role::Subagent(..) => Some(self.title()),
            },
        }
    }

    /// Whether `ancestor` started this session, or one above it.
    pub(crate) fn descends_from(&self, ancestor: &Entity<SessionView>, cx: &App) -> bool {
        self.parent().is_some_and(|parent| {
            parent == *ancestor || parent.read(cx).descends_from(ancestor, cx)
        })
    }

    pub(crate) fn leave_videos(&self, cx: &mut App) {
        self.transcript.leave_videos(cx);
    }

    /// The daemon stopped sending this observed session's events, as it
    /// does once nothing writes it: what it shows is all there is until it
    /// is observed again. A subagent's run ended.
    pub(crate) fn unload(&mut self, cx: &mut Context<'_, Self>) {
        self.unloaded = true;
        self.transcript.stop_videos(cx);
        if self.is_listed() {
            cx.emit(SessionEvent::LiveChanged);
            return;
        }
        self.run_ended(cx);
    }

    pub(crate) fn snapshot(&self) -> bool {
        self.unloaded && self.awaiting_join()
    }

    /// Whether [`Self::unload`] was called, for UI tests.
    #[cfg(test)]
    pub(crate) fn is_unloaded(&self) -> bool {
        self.unloaded
    }

    /// Whether the attach failed, so the view shows only why.
    pub(crate) fn failed_to_attach(&self) -> bool {
        matches!(self.loading, Loading::Failed(_))
    }

    /// The directory the session works in.
    pub(crate) fn cwd(&self) -> &Place {
        &self.cwd
    }

    /// The permission mode its controls show, once it is loaded.
    pub(crate) fn permission_mode(&self, cx: &App) -> Option<PermissionMode> {
        self.settings.read(cx).shown_mode()
    }

    /// The other directories its tools reach, once it is loaded.
    pub(crate) fn added_dirs(&self) -> &[PathBuf] {
        self.session.added_dirs()
    }

    /// What the sidebar shows for this session.
    pub(crate) fn live(&self) -> LiveSession {
        LiveSession {
            id: self.key(),
            cwd: self.cwd.path.clone(),
            title: self.name().map(Arc::from),
            placeholder: self.placeholder(),
            activity: self.activity(),
            typing: self.is_typing(),
            kind: self.agent_kind(),
            // Empty until the session's options arrive, which isn't none.
            added_dirs: self
                .session
                .options()
                .map(|_| self.session.added_dirs().to_vec()),
            runtime: self.session.engine().runtime(),
        }
    }

    /// The mark of the session's MCP servers, once it is loaded.
    pub(crate) fn mcp_status(&self) -> Option<&Entity<McpStatus>> {
        self.mcp.as_ref()
    }

    /// The projects the session works in, as its title bar names them: a
    /// subagent's are those of the session it runs under, whose work it
    /// does.
    pub(crate) fn projects<'a>(&self, cx: &'a App) -> Vec<&'a Workspace> {
        if let Some(parent) = self.parent() {
            return parent.read(cx).projects(cx);
        }
        let projects = self.title_bar.projects.as_ref();
        let projects = projects.map(|projects| projects.read(cx));
        let dirs = self.added_dirs.read(cx);
        dirs.projects(self.workspace.index(), projects, cx)
    }

    /// By the agent it runs as, once the session says which: `None` until
    /// then, which [`Self::kind`] takes for a plain session.
    pub(crate) fn agent_kind(&self) -> Option<Kind> {
        self.session.agent().map(Kind::of)
    }

    /// What the session itself runs as, for what its panel and ⋯ menu
    /// offer: a lead's subagent or side chat is no lead itself, unlike
    /// [`Self::kind`]. `None` while its agent isn't known.
    pub(crate) fn own_kind(&self) -> Option<Kind> {
        if self.parent().is_some() {
            Some(Kind::Session)
        } else {
            self.agent_kind()
        }
    }

    /// Whose session it is, for what it offers: of `kind` unless the bot's.
    pub(crate) fn owner(&self, kind: Kind, cx: &App) -> Owner {
        if self.bot_session().is_some() {
            let versioned = self.has_repository(cx);
            Owner::Bot { versioned }
        } else {
            Owner::Session(kind)
        }
    }

    /// Why the session's runtime can't serve `surface`
    /// ([`Surface::needs`]); `None` when it can.
    pub(crate) fn lacks(&self, surface: Surface) -> Option<SharedString> {
        if surface == Surface::Browser && self.awaiting_join() {
            return Some("Select this session in the sidebar before using its browser.".into());
        }
        self.unavailable(surface.needs()?)
    }

    /// A lead's, if it is a lead or a view above it is: a lead's subagent
    /// or side chat works in the lead's folder, which is in no project. A
    /// session whose agent isn't known yet counts as a plain one.
    pub(crate) fn kind(&self, cx: &App) -> Kind {
        let own = self.agent_kind().unwrap_or(Kind::Session);
        match self.parent() {
            Some(parent) if own == Kind::Session => parent.read(cx).kind(cx),
            _ => own,
        }
    }

    /// Whether the session is in no project, as a lead, a session in a
    /// scratch folder ([`no_project::in_no_project`]) and a bot's are: its
    /// folder is no project to start a new session in.
    pub(crate) fn in_no_project(&self, cx: &App) -> bool {
        self.in_bots_folder(cx) || no_project::in_no_project(self.kind(cx), self.workspace.read(cx))
    }

    /// Whether it or a view above it is a bot's: a bot's subagent works in
    /// the bot's folder, where rho opens no other session.
    fn in_bots_folder(&self, cx: &App) -> bool {
        self.bot_session().is_some()
            || self
                .parent()
                .is_some_and(|parent| parent.read(cx).in_bots_folder(cx))
    }

    /// rho's title, or until it sends one (rho names a session after its
    /// first turn), the first prompt, as rho lists an untitled session.
    fn name(&self) -> Option<String> {
        self.session
            .title()
            .map(str::to_owned)
            .or_else(|| first_prompt(&self.session))
    }

    fn title(&self) -> String {
        self.name().unwrap_or_else(|| self.placeholder().to_owned())
    }

    /// The title until rho gives one: a saved session is untitled.
    fn placeholder(&self) -> &'static str {
        if self.prompted {
            UNTITLED
        } else {
            NEW_SESSION
        }
    }

    /// The view's own focus, in none of its fields: keys typed there reach
    /// nothing, while its shortcuts and the app's work.
    pub(crate) fn view_focus_handle(&self) -> FocusHandle {
        self.focus.quiet().clone()
    }

    pub(crate) fn composer_focus_handle(&self, cx: &App) -> FocusHandle {
        if self.has_composer() {
            self.composer.focus_handle(cx)
        } else {
            self.view_focus_handle()
        }
    }

    /// Whether what the user types goes in the message
    /// ([`ViewFocus::on_message`]).
    pub(crate) fn on_message(&self, window: &Window, cx: &App) -> bool {
        self.focus.on_message(window, cx)
    }

    /// Where the keyboard goes when the session is shown, or what had it is
    /// done: its composer, or where a first letter goes on to it
    /// ([`ViewFocus::for_message`]), or the view itself when there
    /// is no composer.
    pub(crate) fn focus_target(&self, window: &Window, cx: &App) -> FocusHandle {
        if let Some(messages) = &self.messages {
            messages.focus.clone()
        } else if self.has_composer() {
            self.focus.for_message(window, cx)
        } else {
            self.focus.quiet().clone()
        }
    }

    pub(crate) fn has_prompt(&self) -> bool {
        self.has_composer() && self.composer_mode().takes_input()
    }

    fn in_channel(&self) -> bool {
        self.bot_session()
            .is_some_and(|bot| matches!(bot.seat, Seat::Channel { .. }))
    }

    fn has_composer(&self) -> bool {
        !self.in_channel() && self.takes_messages()
    }

    /// Whether a turn runs.
    pub(crate) fn turn_runs(&self) -> bool {
        self.session.state().is_busy()
    }

    /// Whether a turn runs, or a prompt is on its way to start one.
    fn is_busy(&self) -> bool {
        self.outgoing.is_some() || self.turn_runs()
    }

    /// Whether the daemon has yet to answer the prompt just sent, so the
    /// next message waits behind it. With the connection down, the next is
    /// refused instead.
    pub(crate) fn awaits_answer(&self) -> bool {
        self.link == Link::Following && matches!(self.outgoing, Some(Outgoing::Sent(_)))
    }

    /// The handoff of a model change that writes its summary now, between
    /// turns, and that a stop here reaches.
    fn handing_off(&self) -> Option<HandoffId> {
        if self.is_busy() || !self.holds() || self.awaiting_join() {
            return None;
        }
        self.session.running_handoff()
    }

    /// Whether the user stopped the running turn or handoff, which has yet
    /// to end.
    fn is_stopping(&self) -> bool {
        match &self.stopping_turn {
            None => false,
            Some(StoppingTurn::Unnamed) => self.session.running_turn().is_none(),
            Some(StoppingTurn::Named(turn)) => self.session.running_turn() == Some(turn),
            Some(StoppingTurn::Handoff { id, .. }) => self.handing_off().as_ref() == Some(id),
        }
    }

    /// What the composer offers: `send` takes nothing unless it is Send or
    /// Stop.
    fn composer_mode(&self) -> ComposerMode {
        if self.not_restored().is_some() {
            return ComposerMode::Closed("Couldn't restore this conversation");
        }
        if self.failed_to_attach() {
            return ComposerMode::Closed("Couldn't open this session");
        }
        match self.link {
            Link::Lost => return ComposerMode::Unconnected("Disconnected from Rho"),
            Link::Refused(_) => return ComposerMode::Unconnected("Retry to send"),
            Link::Following | Link::Reconnecting | Link::Waiting(_) => {}
        }
        if self.is_listed()
            && matches!(
                self.writer,
                Writer::Joining { .. } | Writer::Observing { .. }
            )
        {
            return ComposerMode::Loading;
        }
        match self.loading {
            // Until the replay is in, the session has no state yet, or a
            // past turn's, so a busy state is no turn to stop.
            Loading::Attaching | Loading::Replaying { .. } | Loading::Failed(_) => {
                ComposerMode::Loading
            }
            Loading::Ready if self.awaiting_join() && self.is_busy() => {
                ComposerMode::Closed("Select this session in the sidebar to join the running turn.")
            }
            Loading::Ready
                if matches!(self.outgoing, Some(Outgoing::Upload(_) | Outgoing::Fork(_)))
                    && !self.session.state().is_busy() =>
            {
                ComposerMode::Uploading
            }
            Loading::Ready if self.is_stopping() => ComposerMode::Stopping,
            Loading::Ready if self.is_busy() || self.handing_off().is_some() => ComposerMode::Stop,
            Loading::Ready => ComposerMode::Send,
        }
    }

    fn activity(&self) -> Activity {
        // What the view knows of the session is stale until a connection
        // follows it again.
        if matches!(self.link, Link::Lost | Link::Refused(_)) {
            return Activity::Idle;
        }
        if self.not_restored().is_some() {
            return Activity::Lost;
        }
        match (self.session.waits_on_person(), self.busy_since) {
            (true, _) => Activity::Waiting(self.waits.since()),
            (false, _) if !self.session.inputs().is_empty() => Activity::Asking,
            // The daemon's jobs say where it waits.
            (false, Some(_)) if self.session.delay() == Some(Delay::Queued) => {
                Activity::Queued(None)
            }
            (false, Some(since)) => Activity::Working(Some(since)),
            (false, None) if self.session.waits_on_background() => Activity::Background,
            (false, None) => Activity::Idle,
        }
    }

    pub(crate) fn apply(
        &mut self,
        update: SessionUpdate,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let asked = !self.session.inputs().is_empty();
        let replay = self.session.is_replaying();
        let waited = self.session.queue().messages.len();
        let changed = self.session.apply(update);
        if self.session.queue().messages.len() != waited {
            self.queue_changed(cx);
        }
        let building = matches!(self.loading, Loading::Ready);
        // A saved session's history goes into the session alone, with no
        // redraw per event; the event that catches up builds the
        // transcript once, in `after_change`.
        if self.session.is_replaying() && !building {
            return;
        }
        // The session names the entry it changed; only its row is remeasured.
        // A new entry gets its row in `after_change`.
        if building {
            if let Some(ix) = changed.filter(|_| !replay) {
                self.transcript
                    .post_changed(ix, &self.session.entries()[ix], cx);
            }
            let mode = if !replay && self.session.state().is_busy() {
                cx.global::<Settings>().streaming()
            } else {
                crate::settings::Streaming::Live
            };
            self.transcript
                .received(self.session.entries(), changed, mode, cx);
        }
        // A turn that ended before reading a steer dropped it.
        self.send_unread_steers(window, cx);
        self.after_change(window, cx);
        if replay && !self.session.is_replaying() {
            self.transcript.resume_posts(self.session.entries());
            self.send_waiting(window, cx);
        }
        if !asked {
            self.focus_new_card(window, cx);
        }
    }

    /// Records the answer to the attach.
    pub(crate) fn attached(
        &mut self,
        result: Result<Attached, DaemonError>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let join = matches!(self.writer, Writer::Observing { join: true });
        if matches!(self.writer, Writer::Observing { .. }) {
            self.writer = Writer::Observer;
        }
        if join && result.is_err() && self.join() {
            cx.emit(SessionEvent::FollowAgain);
            return;
        }
        if self.joined(&result, window, cx).is_break() {
            return;
        }
        let asked = !self.session.inputs().is_empty();
        let answered = result.is_ok();
        match result {
            Ok(attached) => {
                self.transcript
                    .attached(attached.turn_elapsed(), TurnInstant::now());
                if matches!(self.loading, Loading::Ready) {
                    self.transcript.flush(self.session.entries(), cx);
                }
                // Ready once the replay has caught up; see `after_change`.
                let named_by = if attached.says_missing_hooks() {
                    hooks_notice::NamedBy::LatestAnswer
                } else {
                    hooks_notice::NamedBy::Earlier
                };
                if let Continuity::Replaced { shown, kept } = self.session.attached(attached) {
                    self.replaced(shown, kept);
                } else if matches!(self.loading, Loading::Ready) {
                    if let Some(from) = self.session.take_removed() {
                        self.transcript.truncate(from, self.session.entries(), cx);
                    }
                    self.transcript
                        .catch_up_messages(self.session.entries(), cx);
                }
                // As after a move of the conversation, which detaches.
                self.history_attached(cx);
                self.transcript.reattached();
                self.attachments += 1;
                self.hooks_attached(named_by, cx);
                self.give_back_dropped_steers(window, cx);
            }
            // The connection ends next; the next one follows the session
            // again.
            Err(DaemonError::Closed | DaemonError::Stopping(_)) => {}
            // Shown before: what it showed, and what was typed, stay.
            Err(error) if self.loading.drawn(&self.session).is_some() => {
                self.forget_turn(cx);
                self.set_link(Link::Refused(error.to_string()), window, cx);
            }
            Err(error) => {
                self.loading = Loading::Failed(error.to_string());
                self.give_back_waiting(window, cx);
                self.give_back_opening(window, cx);
            }
        }
        self.after_change(window, cx);
        self.check_receipt(window, cx);
        if answered {
            if !self.session.is_replaying() {
                self.transcript.resume_posts(self.session.entries());
            }
            self.send_waiting(window, cx);
            if join && self.join() {
                cx.emit(SessionEvent::FollowAgain);
            }
        }
        // A question asked before the attach answered arrives with it.
        if !asked {
            self.focus_new_card(window, cx);
        }
    }

    /// Follows the session again on `daemon`, the daemon of its machine
    /// now, as once the machine connected again or the daemon stopped
    /// sending the session's events. Returns how, for the attach or
    /// observe whose answer goes to [`Self::attached`]; `None` for a view
    /// with nothing to follow (see [`Self::follows_again`]).
    pub(crate) fn reattach(
        &mut self,
        daemon: Daemon,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<Follow> {
        self.transcript.stop_videos(cx);
        // The panel reads as the session shows again, unless it can't yet.
        let pace = std::mem::replace(&mut self.pace, Pace::CaughtUp);
        let let_go = matches!(pace, Pace::LetGo | Pace::PutOff);
        let shown_again = let_go && self.link == Link::Following;
        let follows_turn = self.follows_turn();
        self.link = Link::Following;
        self.drop_said = DropSaid::No;
        self.refused = None;
        cx.notify();
        if !self.follows_again() {
            return None;
        }
        self.unloaded = false;
        if !shown_again {
            self.pace = Pace::Behind;
        }
        self.follow_asked();
        self.reported = None;
        self.command_refresh.reattached();
        self.composer.update(cx, ComposerState::reconnected);
        // The turn under way, if any, may have ended meanwhile, or another
        // begun: the session says so once it has caught up, and one that
        // showed until now shows until then. So may a question, which
        // nothing dates.
        if follows_turn {
            self.transcript.follow_again(TurnInstant::now());
        } else {
            self.forget_turn(cx);
        }
        self.ended_above = false;
        self.waits = Waits::Unseen;
        self.settings.update(cx, |settings, cx| {
            settings.set_daemon(daemon.clone(), window, cx);
        });
        self.added_dirs
            .update(cx, |dirs, _| dirs.set_daemon(daemon.clone()));
        self.processes
            .update(cx, |processes, _| processes.set_daemon(daemon.clone()));
        // The daemon loads the session again, starting its servers anew:
        // they are read once it is caught up.
        self.mcp = None;
        self.daemon = daemon;
        self.connect_composer(cx);
        // A full replay leaves the old panels on screen only until it catches up.
        let replacing = matches!(self.loading, Loading::Replaying { kept: 0, .. });
        Some(Follow {
            cursor: self
                .session
                .reattach((!replacing).then_some(self.surfaces.store())),
            observe: !self.attaches(),
        })
    }

    /// A prompt goes. A new session's attach may still be on its way, as when
    /// the first message goes at once; [`Self::after_change`] then takes the
    /// state for history. The turn this prompt starts is the next one all the
    /// same: its echo can't come before it is sent.
    fn expect_turn(&mut self, cx: &mut Context<'_, Self>) {
        let known = self.busy_since.is_some() && !self.transcript.is_followed_again();
        if known || !self.session.is_replaying() {
            return;
        }
        self.forget_turn(cx);
        let now = TurnInstant::now();
        self.busy_since = Some(now);
        self.transcript.expect_turn(now);
    }

    /// Forgets the running turn, as nothing says now whether it runs on.
    fn forget_turn(&mut self, cx: &mut Context<'_, Self>) {
        self.busy_since = None;
        let drawn = self.loading.drawn(&self.session).unwrap_or_default();
        self.transcript.forget_turn(drawn, cx);
    }

    /// The ssh link under the session stalled or dropped, and the app dials
    /// its machine again: the session waits, and a prompt sent meanwhile
    /// goes once a connection follows it again, as `hold` was until now.
    pub(crate) fn stalled(&mut self, hold: Hold, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.link == Link::Following {
            self.set_link(Link::Waiting(hold), window, cx);
        }
    }

    /// The stalled link under the session moves again, with no connection
    /// in its place: one it followed carries on, and a prompt that waited
    /// for it goes. One it had let go waits to be followed again.
    pub(crate) fn flowing(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.link == Link::Waiting(Hold::Followed) {
            self.set_link(Link::Following, window, cx);
            self.check_receipt(window, cx);
            self.send_waiting(window, cx);
            self.send_held(window, cx);
            self.catch_up_joins(cx);
        }
    }

    /// Records how the session's connection is doing, from the app. A
    /// prompt waiting for a connection goes back in the composer once none
    /// will come by itself.
    pub(crate) fn set_link(&mut self, link: Link, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.link = link;
        if self.link == Link::Following {
            self.drop_said = DropSaid::No;
            self.refused = None;
        }
        self.sync_video_link(cx);
        if self.awaiting_join() {
            self.reported = None;
        }
        if self.link != Link::Following {
            self.command_refresh.cancel_send();
        }
        if self.link != Link::Following {
            self.interrupt_upload(window, cx);
            self.check_receipt(window, cx);
        }
        if matches!(self.link, Link::Lost | Link::Refused(_)) {
            if let Some(entries) = self.loading.drawn(&self.session) {
                self.transcript.flush(entries, cx);
            }
            self.give_back_waiting(window, cx);
        }
        self.report_live(cx);
        cx.notify();
    }

    /// Puts the prompt waiting for a connection back in the composer, as
    /// none will send it: the connection is lost, the daemon refused to
    /// follow the session again or a settings change, or the user stopped
    /// it.
    fn give_back_waiting(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        match self.outgoing.take() {
            Some(Outgoing::Waiting(mut message)) => {
                message.prompt = self.with_held(message.prompt);
                self.give_back_unsent(message, window, cx);
                // A stall returns the file but the issued attach still answers
                // if this link recovers. It no longer has a message to send.
                if !(self.is_listed()
                    && matches!(self.link, Link::Waiting(_))
                    && matches!(
                        self.writer,
                        Writer::Joining {
                            requested: true,
                            ..
                        }
                    ))
                {
                    self.unjoin();
                }
                self.after_change(window, cx);
            }
            other => self.outgoing = other,
        }
    }

    /// Whether the app should follow the session again once its machine
    /// connects: unless its first attach failed, or it is a subagent's
    /// whose events ended for good, which nothing here attaches to.
    pub(crate) fn follows_again(&self) -> bool {
        let joining = matches!(self.writer, Writer::Joining { .. });
        (!self.unloaded || self.is_listed() || joining) && !self.failed_to_attach()
    }

    /// Whether the app may stop following the session while it is off
    /// screen, so the daemon can unload it: it is saved, as the daemon
    /// discards an unsaved one nothing follows, its attach has answered and
    /// caught up, and nothing under way needs the daemon's events. No turn
    /// runs or waits on a person, no background work runs or waits for the
    /// daemon's own turn to give the model its result, and no message is
    /// held or on its way. The view stays, with what was typed in it, and
    /// showing it follows the session again. One with nothing to follow
    /// (see [`Self::follows_again`]) has nothing to let go, and a side chat
    /// is followed while its tab is open.
    pub(crate) fn can_let_go(&self) -> bool {
        let session = &self.session;
        !self.is_side()
            && !matches!(
                self.writer,
                Writer::Observing { .. } | Writer::Joining { .. }
            )
            && self.prompted
            && self.follows_again()
            && matches!(self.loading, Loading::Ready)
            && !session.is_replaying()
            && !session.state().is_busy()
            && session.inputs().is_empty()
            && session.background().is_empty()
            && session.held().is_none()
            && self.command_refresh.waiting().is_none()
            && self.outgoing.is_none()
    }

    /// The replay caught up: a saved session's rows can be built. Rows kept
    /// through a replay of the whole conversation are built again from the
    /// first entry that changed, so what was unfolded stays above it, and
    /// the transcript goes back to where it was scrolled.
    fn caught_up(&mut self, cx: &mut Context<'_, Self>) {
        // The daemon has the session loaded now, so it can say how its MCP
        // servers are doing.
        if self.mcp.is_none() && self.holds() {
            let (daemon, id) = (self.daemon.clone(), self.session.id().clone());
            let signs_in = self.sign_in.as_ref().map(|slot| {
                let (auths, machine) = slot.auths();
                (auths.clone(), machine.clone())
            });
            let mcp = cx.new(|cx| {
                let mut mcp = McpStatus::new(daemon, id, signs_in, cx);
                mcp.refresh(cx);
                mcp
            });
            self.mcp = Some(mcp);
        }
        match std::mem::replace(&mut self.loading, Loading::Ready) {
            Loading::Ready | Loading::Attaching => {}
            Loading::Replaying { shown, kept } => {
                let differs = self.session.keep_arrivals(&shown);
                // A replay of the whole conversation placed its surfaces
                // again, for a store of their own; one after a saved entry
                // places those after it in the store the rows kept.
                if kept == 0 {
                    self.surfaces.replay_all();
                } else {
                    self.surfaces.replay();
                }
                let from = if kept == 0 {
                    first_change(&shown, differs)
                } else {
                    differs
                };
                // A cancelled edit lands where it says instead.
                if !self.history.lands() {
                    self.history.left =
                        self.transcript
                            .place_over_replay(&shown, self.session.entries(), from, cx);
                }
                // `from`, not the start that the replay itself reports.
                self.session.take_removed();
                self.transcript
                    .rebuild_from(from, self.session.entries(), cx);
            }
            failed @ Loading::Failed(_) => self.loading = failed,
        }
    }

    /// The daemon replays the whole conversation over what the view
    /// showed, `shown`, or all of it after its first `kept` entries: its
    /// rows stay until it is all there (see [`Loading::Replaying`]). The
    /// composer, and what only this client knows, stay.
    fn replaced(&mut self, shown: Vec<Entry>, kept: usize) {
        self.loading = match std::mem::replace(&mut self.loading, Loading::Attaching) {
            Loading::Ready => Loading::Replaying { shown, kept },
            // Its rows still draw the entries they were built from, not the
            // part of a replay `shown` holds; and the store holds only the
            // surfaces both replays kept.
            Loading::Replaying {
                shown: drawn,
                kept: before,
            } => Loading::Replaying {
                shown: drawn,
                kept: before.min(kept),
            },
            // Nothing was drawn.
            Loading::Attaching | Loading::Failed(_) => {
                self.surfaces.replay_all();
                Loading::Attaching
            }
        };
    }

    /// Moves the keyboard into a card that just opened if the user is in
    /// this session; never steals focus from another one, nor from a
    /// message being typed, whose Enter would then answer instead of send,
    /// nor for the rest of a secret.
    fn focus_new_card(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let typing = !self.composer.read(cx).is_empty(cx);
        if !typing && !secret_half_typed(cx) && self.focus.has_keyboard(window, cx) {
            self.focus_card(window, cx);
        }
    }

    /// Takes the message out of the composer, as from a view that couldn't
    /// open, for the one that tries again ([`Self::carry_message`]).
    pub(crate) fn take_message(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Prompt {
        self.composer
            .update(cx, |composer, cx| composer.take(window, cx))
    }

    /// Puts in the composer the message [`Self::take_message`] took.
    pub(crate) fn carry_message(
        &mut self,
        message: Prompt,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.composer
            .update(cx, |composer, cx| composer.give_back(message, window, cx));
    }

    /// Puts `prompt` back in the composer, before anything typed or pasted
    /// since.
    fn give_back(&mut self, prompt: Prompt, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.composer
            .update(cx, |composer, cx| composer.give_back(prompt, window, cx));
    }

    #[cfg(test)]
    pub(crate) fn composer_refusal(&self, cx: &App) -> Option<String> {
        self.composer.read(cx).refusal()
    }

    /// Moves the keyboard to the composer, for a message the user asked to
    /// have there: now, not once it is, when they may have moved on.
    fn focus_composer(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.in_channel() {
            return;
        }
        secret_over(cx);
        self.composer
            .update(cx, |composer, cx| composer.focus_end(window, cx));
    }

    /// Puts `message` back in the composer, which warns of one that may
    /// have run.
    fn give_back_unsent(
        &mut self,
        message: Unsent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.give_back(message.prompt, window, cx);
        if message.unanswered {
            self.warn_maybe_sent(cx);
        }
    }

    /// Warns that the message just put back in the composer may have run.
    fn warn_maybe_sent(&self, cx: &mut Context<'_, Self>) {
        self.composer.update(cx, ComposerState::warn_maybe_sent);
    }

    /// Puts the steers a turn dropped, unread, back in the composer.
    fn give_back_dropped_steers(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(dropped) = self.session.take_dropped_steers() {
            self.give_back(dropped, window, cx);
        }
    }

    /// Tells the transcript what the session's browser calls do now: wait
    /// while a person drives it, and which of its tabs show.
    fn sync_browsing(&mut self) {
        let browser = self.session.browser();
        // rho keeps a person driving through an unload or a crash.
        let driving = browser.is_some_and(|browser| browser.driver == BrowserDriver::User);
        let tabs = browser
            .filter(|browser| browser.state == BrowserState::Running)
            .map(|browser| browser.tabs.iter().map(|tab| tab.tab.clone()).collect());
        self.transcript.set_browsing(Browsing {
            calls: if driving {
                BrowserCalls::Wait
            } else {
                BrowserCalls::Run
            },
            tabs: (!self.is_side()).then(|| tabs.unwrap_or_default()),
        });
    }

    fn sync_video_link(&self, cx: &mut App) {
        // A replacement replay keeps the previous rows on screen. Never
        // authorize those old paths against the replacement connection.
        if matches!(self.loading, Loading::Ready) && !self.session.is_replaying() && !self.unloaded
        {
            self.transcript.video_link(&self.link, cx);
        } else {
            self.transcript.stop_videos(cx);
        }
    }

    /// Says that the view has caught up, if it was behind.
    fn keep_pace(&mut self, cx: &mut Context<'_, Self>) {
        if self.pace == Pace::Behind {
            self.pace = Pace::CaughtUp;
            cx.emit(SessionEvent::CaughtUp);
        }
    }

    /// Brings the scroller, settings, timers and sidebar up to date with
    /// `session`.
    fn after_change(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let replaying = self.session.is_replaying();
        let replaced = matches!(self.loading, Loading::Replaying { .. });
        if !replaying {
            self.caught_up(cx);
        }
        self.sync_link_dirs(cx);
        // A saved session's rows are built only once its replay is all
        // there, so a long session opens at its end rather than drawing as
        // it replays. A new one's replay is short, and builds as it comes.
        if matches!(self.loading, Loading::Ready) {
            if let Some(from) = self.session.take_removed() {
                self.transcript.truncate(from, self.session.entries(), cx);
            }
            let feed = if replaying { Feed::Replay } else { Feed::Live };
            let failed = matches!(
                self.session.state(),
                RunState::Failed(_) | RunState::Unauthenticated(_) | RunState::NotRestored(_)
            );
            let cut = self.session.cut_short().filter(|_| failed);
            self.transcript.set_boxed(cut);
            self.transcript.tells_ends = self.daemon.info().tells_past_ends();
            self.transcript.sync(self.session.entries(), feed, cx);
            self.sync_marks(cx);
            if replaced {
                self.close_story(window, cx);
            }
            self.sync_messages(cx);
            self.sync_older(cx);
            if replaced {
                self.older_replayed(window, cx);
            }
            self.take_place(window, cx);
            self.sync_sessions(cx);
            self.find_pending(window, cx);
            self.page_on(window, cx);
            self.fetch_outputs(cx);
            let live = (!replaying && !replaced).then_some(&self.transcript);
            self.surfaces.sync(&mut self.session, live, window, cx);
            self.sync_browsing();
        }
        self.sync_video_link(cx);
        self.sync_settings(window, cx);
        self.sync_kind(window, cx);
        self.sync_card(window, cx);
        // Until the attachment has caught up, the session's state is the
        // conversation's past: no turn starts or ends in it now.
        if replaying {
            cx.notify();
            return;
        }
        let work = self.session.background();
        self.processes
            .update(cx, |processes, cx| processes.sync(work, cx));
        let now = TurnInstant::now();
        let busy = self.is_busy();
        let state = if self.session.state().is_busy() {
            TurnState::Running
        } else if busy {
            TurnState::Sending
        } else {
            TurnState::Idle
        };
        // A turn ends, though the next message is on its way already.
        if (self.followed, state) == (TurnState::Running, TurnState::Sending) {
            self.follow_turn(TurnState::Idle, now, cx);
        }
        self.follow_turn(state, now, cx);
        self.followed = state;
        self.keep_pace(cx);
        self.sync_mcp(cx);
        if !self.session.waits_on_person() {
            self.waits = Waits::Nothing;
        } else if self.waits == Waits::Nothing {
            self.waits = Waits::Since(now);
        }
        self.drop_stopped();
        self.report_live(cx);
        self.follow_model(cx);
        self.check_failure(window, cx);
        self.drop_explained_error();
        cx.notify();
        if matches!(self.loading, Loading::Ready) {
            if let Some(prompt) = self.opening.take() {
                self.submit(prompt, window, cx);
            }
        }
        self.send_held(window, cx);
        self.take_back_stopped(window, cx);
        self.discard_when_idle(cx);
        self.read_rail_tree(cx);
        if self.holds() {
            self.read_history(window, cx);
            self.resume_joined_send(window, cx);
        }
        self.join_running(cx);
    }

    /// The session is caught up at `now`, in `state`: does what follows from a
    /// turn that began, runs on or ended.
    fn follow_turn(&mut self, state: TurnState, now: TurnInstant, cx: &mut Context<'_, Self>) {
        let unopened = self.transcript.began_in_older_history();
        let change = self
            .transcript
            .caught_up(state, now, self.session.entries(), cx);
        if self.transcript.running_since().is_none() {
            self.busy_since = None;
        }
        match change {
            // Attached with a turn under way: it runs on.
            Some(TurnChange::Resumed(_)) => {
                self.busy_since = self.transcript.running_since();
                self.ended_above = false;
            }
            // A turn began, from here or from another client.
            Some(TurnChange::Began) => {
                self.busy_since = self.transcript.running_since();
                self.ended_above = false;
                self.history_turn_began();
            }
            Some(TurnChange::Ended(turn)) => {
                // No turn ended if its prompt never came, but one did if its
                // prompt is only in older history.
                self.ended_above = (turn.is_some() || unopened)
                    && matches!(self.session.state(), RunState::Idle)
                    && self.transcript.scroller().read(cx).is_scrolled_up()
                    && !self.live.read(cx).is_in_sight();
                self.history_stale(cx);
                // Rho refuses the read while a turn runs.
                self.read_hooks(cx);
                // A sign-out elsewhere fails the next turn: read whether
                // the model's profile is still signed in.
                if matches!(
                    self.session.state(),
                    RunState::Failed(_) | RunState::Unauthenticated(_)
                ) {
                    self.refresh_sign_ins(cx);
                }
                cx.emit(SessionEvent::Saved);
            }
            None => {}
        }
    }

    /// Tells the MCP servers' status whether a turn runs, and whether the
    /// session can reload them.
    fn sync_mcp(&self, cx: &mut Context<'_, Self>) {
        let Some(mcp) = &self.mcp else {
            return;
        };
        let refused = self.unavailable(Capability::McpReload);
        mcp.update(cx, |mcp, cx| mcp.set_reload_refused(refused, cx));
        if self.is_busy() {
            mcp.update(cx, McpStatus::turn_began);
        } else {
            mcp.update(cx, McpStatus::turn_ended);
        }
    }

    /// Forgets the stops that took: their work no longer runs.
    fn drop_stopped(&mut self) {
        let work = self.session.background();
        self.stopping
            .retain(|id| work.iter().any(|work| work.id() == id && work.can_stop()));
    }

    /// Follows the session's models: tells the app when the session moved
    /// to another, and gives the transcript's handoff notices the names
    /// they go by and whether a failed one may offer Retry.
    fn follow_model(&mut self, cx: &mut Context<'_, Self>) {
        let models = self.session.options().map(SessionOptions::model);
        let settings = self.settings.read(cx);
        let (listed, providers) = (settings.listed_names(), settings.provider_entries());
        let settings = self.settings_allowed();
        let entries = self.session.entries();
        (self.transcript).set_handoffs(models, listed, providers, settings, entries, cx);
        let Some(model) = models.map(ModelOptions::current) else {
            return;
        };
        if self.model.as_ref() != Some(model) && self.model.replace(model.clone()).is_some() {
            cx.emit(SessionEvent::ModelChanged);
        }
    }

    /// The refused model switch the error shown tells of; `None` once
    /// another error replaced it or it was dismissed.
    fn refused_switch(&self) -> Option<&RefusedSwitch> {
        let (message, refused) = self.refused_switch.as_ref()?;
        (self.error.as_ref() == Some(message)).then_some(refused)
    }

    /// Drops the error of a model switch refused as a handoff once the
    /// transcript shows the failure that explains it: the session's latest
    /// handoff, to the model the switch was for, failed for a reason the
    /// refusal gives, as Rho words it. Until then, and for a switch
    /// refused before any handoff began, the error shows. The refusal and
    /// the handoff's end can come in either order.
    fn drop_explained_error(&mut self) {
        let Some(RefusedSwitch::Handoff(refused)) = self.refused_switch() else {
            return;
        };
        let shown = latest_handoff(self.session.entries()).is_some_and(|(_, handoff)| {
            handoff.moves.to.model.as_ref() == Some(&refused.to)
                && matches!(
                    &handoff.state,
                    HandoffState::Failed(why) if !why.is_empty() && refused.why.contains(why.as_str())
                )
        });
        if shown {
            self.error = None;
            self.refused_switch = None;
        }
    }

    /// Tells the app when what the sidebar shows of it changed, and once a
    /// view that follows the session again has caught up.
    fn report_live(&mut self, cx: &mut Context<'_, Self>) {
        let live = Some(self.live());
        if self.reported != live {
            self.reported = live;
            cx.emit(SessionEvent::LiveChanged);
        }
    }

    /// Sends the composer's message: as a prompt, or while a turn runs, as
    /// a steer for it. A message that can't steer (see [`Self::can_steer`])
    /// waits for the turn to end, and so does any message after one
    /// waiting. One sent before the daemon answered the prompt before it
    /// waits for that answer, then goes the same way. A command the session
    /// lists does none of that: it stays in the composer until the turn
    /// ends ([`SendRefusal::MidTurn`]). One that names a
    /// command the session's list lacks waits for the list to be read again
    /// ([`command_refresh`]).
    fn send(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.send_message(CommandCheck::Check, During::Steer, window, cx);
    }

    /// [`Self::send`], but a turn that runs isn't steered: the message
    /// waits for its end.
    fn send_after_turn(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.send_message(CommandCheck::Check, During::Wait, window, cx);
    }

    pub(crate) fn send_from(&mut self, departure: Option<crate::motion::Departure>, cx: &mut App) {
        self.composer.update(cx, |composer, _| {
            composer.sent = departure.map(|sent| sent.at);
        });
        self.transcript.sending_prompt(departure, cx);
    }

    pub(crate) fn stop_arrivals(&mut self, cx: &mut App) {
        self.composer.update(cx, |composer, _| composer.sent = None);
        self.transcript.stop_arrivals();
        self.surfaces.stop_arrivals(cx);
    }

    fn take_for_send(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Prompt {
        self.send_from(self.composer.read(cx).departure(cx), cx);
        self.take_message(window, cx)
    }

    /// Sends the composer's message, `during` a turn as that says, checking
    /// a command it names against the session's list as `check` says.
    fn send_message(
        &mut self,
        check: CommandCheck,
        during: During,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // Until a connection follows the session, the message stays in the
        // composer; while one is on its way back, only a prompt goes, and
        // waits for it (see `send_prompt`): a steer or a side question
        // would go now.
        let prompt_only = match self.link {
            // Not attached yet: the first message attaches it.
            Link::Following => self.follows_up(),
            Link::Reconnecting | Link::Waiting(_) => true,
            Link::Lost | Link::Refused(_) => return,
        };
        if self.in_channel() || !self.composer.read(cx).can_send(cx) {
            return;
        }
        if self.waiting(cx).is_some() {
            self.refuse_send(SendRefusal::OneWaits, cx);
            return;
        }
        self.refused = None;
        let behind = self.awaits_answer();
        if (self.outgoing.is_some() && !behind)
            || !matches!(
                self.composer_mode(),
                ComposerMode::Send | ComposerMode::Stop | ComposerMode::Stopping
            )
        {
            return;
        }
        let current = self.composer.read(cx).prompt(cx);
        if self.needs_upload(&current)
            && (self.link != Link::Following
                || !self.composer.update(cx, |composer, cx| {
                    composer.accepts(&current, &self.daemon, cx)
                }))
        {
            self.refuse_send(SendRefusal::NeedsConnection, cx);
            return;
        }
        if current.about().is_some() {
            if behind {
                self.refuse_send(SendRefusal::Unanswered, cx);
                return;
            }
            let prompt = self.take_for_send(window, cx);
            self.transcript.jump_to_end(cx);
            self.send_prompt(Unsent::new(prompt, During::Steer, cx), window, cx);
            return;
        }
        let message = current.text();
        let side = side_question(message).map(str::to_owned);
        if side.is_some() && self.awaiting_join() {
            self.start_side_chat(cx);
            return;
        }
        if prompt_only && (side.is_some() || self.session.state().is_busy()) {
            self.refuse_send(SendRefusal::NeedsConnection, cx);
            return;
        }
        let waits = during == During::Wait && self.offers_queue();
        if (side.is_some() || waits) && behind {
            self.refuse_send(SendRefusal::Unanswered, cx);
            return;
        }
        if let Some(question) = side {
            if self.needs_upload(&current) && self.settings.read(cx).changing() {
                self.composer.update(cx, |composer, cx| {
                    composer.refuse("Wait for the settings change, then send again.".into(), cx);
                });
                return;
            }
            self.send_side_question(question, window, cx);
            return;
        }
        if self.is_busy() {
            if let Some(command) = self.session.command_of(message).map(str::to_owned) {
                self.refuse_send(SendRefusal::MidTurn(command), cx);
                return;
            }
        }
        if check == CommandCheck::Check && self.waits_for_commands(&current, window, cx) {
            return;
        }
        let prompt = self.take_for_send(window, cx);
        self.transcript.jump_to_end(cx);
        if self.follows_up() {
            self.follow_up(prompt, window, cx);
        } else if behind {
            if self.session.held().is_none() {
                self.held_since = Some(cx.background_executor().now());
            }
            let after = self.session.ended_turn().cloned();
            self.session.hold(prompt, after);
            cx.notify();
        } else if waits {
            self.hold(prompt, self.sent_now(), window, cx);
        } else {
            self.send_next(prompt, window, cx);
        }
    }

    /// Sends `prompt` on, with no other on its way: as a prompt, or while a
    /// turn runs, as a steer for it or once it ends. With the link down it
    /// goes as a prompt, which waits for the link as a steer can't.
    fn send_next(&mut self, prompt: Prompt, window: &mut Window, cx: &mut Context<'_, Self>) {
        if prompt.about().is_some() || self.instant_chat() {
            self.send_prompt(Unsent::new(prompt, During::Steer, cx), window, cx);
        } else if self.in_channel()
            || self.link != Link::Following
            || !self.session.state().is_busy()
        {
            self.submit(prompt, window, cx);
        } else if self.can_steer(&prompt) {
            self.steer(prompt, window, cx);
        } else {
            // It can't steer; see `can_steer` for why.
            self.hold(prompt, self.sent_now(), window, cx);
        }
    }

    /// `prompt`, which didn't go, with the message held behind it: that one
    /// must not go without it. One held for a turn is older, and comes
    /// first.
    fn with_held(&mut self, mut prompt: Prompt) -> Prompt {
        let Some(mut held) = self.session.take_held() else {
            return prompt;
        };
        if self.held_since.is_some() {
            prompt.append(held);
            prompt
        } else {
            held.append(prompt);
            held
        }
    }

    /// Sends `prompt` as the next prompt. A failed send puts it back in the
    /// composer.
    pub(crate) fn submit(
        &mut self,
        prompt: Prompt,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.send_prompt(Unsent::new(prompt, During::Wait, cx), window, cx);
    }

    /// Sends the prompt that waits for an attach or the settings to be
    /// answered, if one does, unless it follows up a subagent the view
    /// hasn't attached to yet.
    fn send_waiting(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.send_reaction(window, cx);
        if self.joins_first(cx) {
            return;
        }
        match self.outgoing.take() {
            Some(Outgoing::Waiting(message)) => {
                self.send_prompt(message, window, cx);
            }
            other => self.outgoing = other,
        }
    }

    fn return_channel_message(
        &mut self,
        mut message: Unsent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !message.unanswered {
            self.error = Some(CHANNEL_NOT_SENT.to_owned());
        }
        message.prompt = self.with_held(message.prompt);
        self.give_back_unsent(message, window, cx);
        self.after_change(window, cx);
    }

    /// Whether `prompt` can't go yet. No connection follows the session now,
    /// or the one that did stalled: it goes once one follows it again. Its
    /// turn runs on the settings the user picked: it goes once they are
    /// answered.
    fn waits_to_send(&self, prompt: &Prompt, cx: &App) -> bool {
        matches!(self.link, Link::Reconnecting | Link::Waiting(_))
            || (self.session.is_replaying() && self.needs_upload(prompt))
            || self.waits_on_settings(cx)
    }

    /// Sends `message`, once a settings change that waits and its uploads let
    /// it go.
    fn send_prompt(&mut self, message: Unsent, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.in_channel() {
            return self.return_channel_message(message, window, cx);
        }
        if self.waits_to_send(&message.prompt, cx) {
            self.outgoing = Some(Outgoing::Waiting(message));
            self.after_change(window, cx);
            return;
        }
        if self.needs_upload(&message.prompt) {
            let action = UploadAction::Prompt(message.during);
            self.start_upload(message.prompt, action, window, cx);
            return;
        }
        self.try_prompt(message, window, cx);
    }

    /// Tries `message` now. A try that reached a daemon that was stopping, or
    /// a connection that ended, waits to go again (see
    /// [`Outgoing::Waiting`]); one the daemon refused goes back in the
    /// composer.
    fn try_prompt(&mut self, message: Unsent, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Unsent {
            prompt,
            during,
            key,
            since,
            tried,
            unanswered,
            after,
        } = message;
        let after = if tried { after } else { self.newest_message() };
        let prompt = Rc::new(prompt);
        self.prompts_early(&prompt, during, after.clone());
        self.outgoing = Some(Outgoing::Sent(Rc::clone(&prompt)));
        self.error = None;
        // What the user wants next is this, not what waits.
        self.stopped = None;
        self.expect_turn(cx);
        self.settle_hooks_notice(Conversation::FollowsAMessage, window, cx);
        self.after_change(window, cx);

        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        let sent = self.sent_now();
        let attachments = self.attachments;
        cx.spawn_in(window, async move |this, cx| {
            // A steer that may have reached the daemon isn't sent again: it
            // may have been taken back or stopped elsewhere since.
            let result = if tried && during == During::Steer {
                daemon.prompt_known(&id, &key).await
            } else {
                (daemon.prompt_during(&id, &prompt, &key, during).await).map(Some)
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if !matches!(&this.outgoing, Some(Outgoing::Sent(sent)) if Rc::ptr_eq(sent, &prompt)) { return; }
                this.outgoing = None;
                // A stop that came before the turn may not have reached it,
                // so Stop works again while the turn runs.
                if matches!(this.stopping_turn, Some(StoppingTurn::Unnamed)) {
                    this.stopping_turn = None;
                }
                let waits = this.goes_again(&result, sent.stops);
                if let Ok(Some(Prompted::Began(turn) | Prompted::Queued(turn))) = &result {
                    this.took_early(&prompt, turn);
                }
                let mut prompt = Rc::unwrap_or_clone(prompt);
                if !matches!(result, Ok(Some(_))) && !waits {
                    prompt = this.with_held(prompt);
                }
                match result {
                    Ok(None) => {
                        this.give_back(prompt, window, cx);
                        if unanswered {
                            this.warn_maybe_sent(cx);
                        }
                    }
                    Ok(Some(prompted)) => {
                        // Of one tried before, the attach since and the
                        // events say whether its turn runs.
                        if let (Prompted::Began(turn), false) = (&prompted, tried) {
                            this.session.turn_began(turn, sent.after.as_ref());
                        }
                        this.mark_saved(cx);
                        if let Some(next) = this.session.take_held() {
                            this.send_next(next, window, cx);
                        }
                    }
                    // The turn under way may be its own: it waits for no
                    // turn, to go again under another key.
                    Err(DaemonError::Busy(_)) if unanswered => {
                        this.give_back(prompt, window, cx);
                        this.warn_maybe_sent(cx);
                    }
                    // A daemon that keeps messages kept this one but for a
                    // command, or in a session it is deleting.
                    Err(DaemonError::Busy(error)) if this.daemon.info().keeps_queue() => {
                        this.refused_queue(prompt, &error, window, cx);
                    }
                    Err(DaemonError::Busy(error)) => {
                        this.refused_busy(prompt, sent, error, window, cx);
                    }
                    // No daemon that could run it had it, or one did and
                    // the answer was lost: the key makes another try safe.
                    Err(error @ (DaemonError::Stopping(_) | DaemonError::Closed)) => {
                        let message = Unsent {
                            prompt,
                            during,
                            key,
                            since,
                            tried: true,
                            unanswered: unanswered || matches!(error, DaemonError::Closed),
                            after,
                        };
                        if waits {
                            this.outgoing = Some(Outgoing::Waiting(message));
                            // An attach answered since it went.
                            if this.attachments != attachments {
                                this.send_waiting(window, cx);
                            }
                        } else {
                            this.give_back_unsent(message, window, cx);
                        }
                    }
                    // No failure: the turn's own events say it was stopped.
                    Err(DaemonError::StoppedEarly) => this.give_back(prompt, window, cx),
                    Err(error) => {
                        this.failed_to_send(prompt, &error, window, cx);
                        if unanswered {
                            this.warn_maybe_sent(cx);
                        }
                    }
                }
                this.after_change(window, cx);
            });
        })
        .detach();
    }

    /// Sending `prompt` failed with `error`.
    fn failed_to_send(
        &mut self,
        prompt: Prompt,
        error: &DaemonError,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // A turn another client began meanwhile is not what failed.
        if self.session.state().is_busy() {
            self.session.prompt_returned();
            self.error = Some(format!("Couldn't send the message: {error}"));
        } else {
            self.session.fail(error.to_string());
        }
        // Give the prompt back so it isn't lost.
        self.give_back(prompt, window, cx);
    }

    /// Whether a prompt with this `result` goes again by itself: not once
    /// the user stopped it, nor if nothing will follow the session by itself.
    fn goes_again<T>(&self, result: &Result<T, DaemonError>, stops: usize) -> bool {
        matches!(result, Err(DaemonError::Stopping(_) | DaemonError::Closed))
            && stops == self.stops
            && !matches!(self.link, Link::Lost | Link::Refused(_))
    }

    fn mark_saved(&mut self, cx: &mut Context<'_, Self>) {
        if !self.prompted {
            self.prompted = true;
            cx.emit(SessionEvent::Saved);
        }
    }

    /// Whether `prompt` can steer the running turn: the session's runtime
    /// takes input mid-turn, no held message would be overtaken, it runs no
    /// command, which would reach the agent as text, and its attachments,
    /// if any, go to a daemon whose steers carry them.
    fn can_steer(&self, prompt: &Prompt) -> bool {
        self.session.held().is_none()
            && self.session.command_of(prompt.text()).is_none()
            && self.unavailable(Capability::Steer).is_none()
            && (prompt.attachments().is_empty() || self.daemon.info().steers_with_attachments())
    }

    /// Adds `steer` to the running turn. It shows as unread until the
    /// model reads it. The daemon keeps it until then, and would run it next
    /// if the turn doesn't read it. So with a daemon that keeps none, or
    /// behind a settings change that is still here, the view keeps it, and a
    /// refused steer goes back in the composer.
    fn steer(&mut self, steer: Prompt, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.daemon.info().keeps_steers() && self.queues(cx) {
            self.send_prompt(Unsent::new(steer, During::Steer, cx), window, cx);
            return;
        }
        if self.needs_upload(&steer) {
            if let Some(turn) = self.session.running_turn().cloned() {
                self.start_upload(steer, UploadAction::Steer(turn), window, cx);
            } else {
                self.return_upload(steer, &rho_ui_core::RemoteSendError::Busy, window, cx);
            }
            return;
        }
        self.error = None;
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        let sent = self.sent_now();
        let steer = Rc::new(steer);
        self.steers_early(&steer);
        self.in_flight.push(Rc::clone(&steer));
        cx.spawn_in(window, async move |this, cx| {
            let result = daemon
                .steer(&id, &steer, &rho_ui_core::PromptKey::generate(), None)
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.finish_message(&steer) {
                    return;
                }
                let steer = Rc::unwrap_or_clone(steer);
                match result {
                    Ok(accepted) => {
                        this.session.steer_sent(accepted, steer);
                        // The turn may have ended before this answer came.
                        this.send_unread_steers(window, cx);
                    }
                    // The turn is past its last model request, or ended.
                    Err(DaemonError::Busy(error)) => {
                        this.refused_busy(steer, sent, error, window, cx);
                    }
                    Err(error) => {
                        this.error = Some(format!("Couldn't steer the turn: {error}"));
                        this.give_back(steer, window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The daemon, which keeps messages, didn't keep `prompt`, saying `why`.
    fn refused_queue(
        &mut self,
        prompt: Prompt,
        why: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let command = self.session.command_of(prompt.text()).map(str::to_owned);
        self.give_back(prompt, window, cx);
        match command {
            Some(command) => self.refuse_send(SendRefusal::MidTurn(command), cx),
            None => self.error = Some(format!("Couldn't send the message: {why}")),
        }
    }

    /// `prompt` was refused as busy, the daemon saying `why`. A turn this
    /// view knows of, under way or ended since `prompt` was sent, explains
    /// it: `prompt` waits for that turn. Otherwise either the turn's events
    /// have yet to arrive, or the session is busy with no turn at all, as
    /// while it is deleted; the daemon's job list tells which.
    fn refused_busy(
        &mut self,
        prompt: Prompt,
        sent: SentAt,
        why: String,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let queues = self.daemon.info().keeps_queue();
        if queues || self.session.has_turn_since(sent.after.as_ref()) {
            self.hold(prompt, sent, window, cx);
            return;
        }
        let prompt = Rc::new(prompt);
        self.steers_early(&prompt);
        self.in_flight.push(Rc::clone(&prompt));
        let daemon = self.daemon.clone();
        cx.spawn_in(window, async move |this, cx| {
            let jobs = daemon.jobs().await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.finish_message(&prompt) {
                    return;
                }
                let prompt = Rc::unwrap_or_clone(prompt);
                let id = this.session.id();
                // Only a turn under way or waiting for a person refuses one.
                let listed = jobs.is_ok_and(|jobs| {
                    jobs.active
                        .iter()
                        .filter(|job| job.session() == id)
                        .any(|job| {
                            let at_rest = [JobActivity::Background, JobActivity::Resting];
                            !at_rest.contains(&job.activity())
                        })
                });
                // The turn's events may have come in meanwhile.
                if listed || this.session.has_turn_since(sent.after.as_ref()) {
                    this.hold(prompt, sent, window, cx);
                } else {
                    this.error = Some(format!("Couldn't send the message: {why}"));
                    this.give_back(prompt, window, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn sent_now(&self) -> SentAt {
        SentAt {
            after: self.session.ended_turn().cloned(),
            stops: self.stops,
        }
    }

    /// Has `prompt`, which the session's turn could not take, run once that
    /// turn ends: in the daemon's queue, or held here where that can't take
    /// it now; see [`Session::hold`]. If the user
    /// stopped the turn since, it goes back in the composer instead, and so
    /// does a command, sent as the turn began.
    fn hold(
        &mut self,
        prompt: Prompt,
        sent: SentAt,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        cx.notify();
        if sent.stops != self.stops {
            self.give_back(prompt, window, cx);
            return;
        }
        if let Some(command) = self.session.command_of(prompt.text()).map(str::to_owned) {
            self.give_back(prompt, window, cx);
            self.refuse_send(SendRefusal::MidTurn(command), cx);
            return;
        }
        if self.queues(cx) && self.outgoing.is_none() {
            self.submit(prompt, window, cx);
            return;
        }
        if self.session.held().is_none() {
            self.held_since = None;
        }
        self.session.hold(prompt, sent.after);
        self.send_held(window, cx);
    }

    /// Sends the held message as a prompt once it is due, or gives it back
    /// if the session is over by then.
    fn send_held(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        // It waited for a settings change behind the queue's next turn, and
        // the daemon takes both now. One tried before waits for an attach.
        if let Some(Outgoing::Waiting(message)) = &self.outgoing {
            let goes = !message.tried && self.turn_runs() && self.queues(cx);
            if goes && !self.waits_to_send(&message.prompt, cx) {
                self.send_waiting(window, cx);
            }
            return;
        }
        if self.outgoing.is_some() || !self.holds() {
            return;
        }
        let due = if self.queues(cx) {
            self.session.take_held()
        } else {
            self.session.take_due()
        };
        if let Some(prompt) = due {
            self.submit(prompt, window, cx);
        }
    }

    /// Takes back the held message, into the composer.
    fn take_back_held(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(prompt) = self.session.take_held() {
            self.give_back(prompt, window, cx);
        }
        cx.notify();
    }

    /// Asks the daemon to stop background work `work`. Its row says so
    /// until the work ends.
    fn stop_background(
        &mut self,
        work: BackgroundId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.stopping.contains(&work) {
            return;
        }
        self.stopping.push(work.clone());
        cx.notify();
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = daemon.stop_background(&id, &work).await {
                let _ = this.update(cx, |this, cx| {
                    this.stopping.retain(|asked| *asked != work);
                    // Work that ended meanwhile needs no stop; the list
                    // already says how it ended.
                    let work_list = this.session.background();
                    if work_list
                        .iter()
                        .any(|listed| *listed.id() == work && listed.can_stop())
                    {
                        this.error = Some(format!("Couldn't stop it: {error}"));
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Takes the session's runs from a listing of the daemon's jobs, which
    /// says what its background list lacks: where a queued run waits, why
    /// a failed one failed, and a workflow's agent nodes.
    pub(crate) fn set_runs(&mut self, runs: Vec<Run>, cx: &mut Context<'_, Self>) {
        if self.runs != runs {
            self.runs = runs;
            cx.notify();
        }
    }

    /// Takes back a steer the model has not read: into the composer, or for
    /// good.
    fn unsteer(
        &mut self,
        steer: SteerId,
        how: TakeBack,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = daemon.unsteer(&id, &steer).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(Unsteered::Withdrawn) => {
                        let withdrawn = this.session.withdraw_steer(&steer);
                        if let Some(edited) = withdrawn.filter(|_| how == TakeBack::Edit) {
                            this.give_back(edited, window, cx);
                        }
                    }
                    // The model has it; it joins the conversation shortly.
                    Ok(Unsteered::Kept) => {}
                    Err(error) => {
                        this.error = Some(format!("Couldn't take the message back: {error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Stops the running turn. The message held for its end goes back in
    /// the composer, and starts no other.
    fn stop(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.withdraw_follow_up(window, cx) {
            return;
        }
        // Only its parent stops a subagent's run.
        if matches!(self.outgoing, Some(Outgoing::Upload(_) | Outgoing::Fork(_)))
            && !self.session.state().is_busy()
        {
            return;
        }
        if let Some(handoff) = self.handing_off() {
            self.stop_handoff(handoff, cx);
            return;
        }
        if !self.is_busy() || !self.holds() {
            return;
        }
        // A prompt waiting for the daemon to come back hasn't run here: it
        // goes back in the composer.
        if matches!(self.outgoing, Some(Outgoing::Waiting(_))) {
            self.give_back_waiting(window, cx);
            return;
        }
        self.stops += 1;
        if self.preparing() {
            self.cancel_upload(window, cx);
        }
        self.take_back_held(window, cx);
        if self.is_stopping() {
            return;
        }
        // The turn withdraws its open requests as it ends.
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        let turn = self.session.running_turn().cloned();
        self.stopped.clone_from(&turn);
        self.stopping_turn = Some(match turn.clone() {
            Some(turn) => StoppingTurn::Named(turn),
            None => StoppingTurn::Unnamed,
        });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = daemon.cancel(&id, turn.as_ref()).await {
                let _ = this.update(cx, |this, cx| {
                    this.stopping_turn = None;
                    this.stopped = None;
                    this.error = Some(format!("Couldn't stop the turn: {error}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Stops a model change's handoff: the session stays on its model.
    fn stop_handoff(&mut self, id: HandoffId, cx: &mut Context<'_, Self>) {
        if self.is_stopping() {
            return;
        }
        let refuses = self.settings.read(cx).changing();
        self.stopping_turn = Some(StoppingTurn::Handoff { id, refuses });
        cx.notify();
        let daemon = self.daemon.clone();
        let session = self.session.id().clone();
        cx.spawn(async move |this, cx| {
            if let Err(error) = daemon.cancel(&session, None).await {
                let _ = this.update(cx, |this, cx| {
                    this.stopping_turn = None;
                    this.error = Some(format!("Couldn't stop the handoff: {error}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Whether the user's own stop is why the daemon refused `switch`. Only
    /// the first answer after the stop is that one's.
    fn stopped_switch(&mut self, switch: Option<&RefusedSwitch>) -> bool {
        let Some(StoppingTurn::Handoff { refuses, .. }) = &mut self.stopping_turn else {
            return false;
        };
        std::mem::take(refuses) && matches!(switch, Some(RefusedSwitch::Handoff(_)))
    }

    /// Shows the first open request in the card, keeping what the user
    /// filled in while it is the same request. A subagent's session the
    /// view doesn't hold shows none: its questions go to its parent.
    fn sync_card(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let inputs = if self.holds() {
            self.session.inputs()
        } else {
            &[]
        };
        let queue = Queue::of(inputs);
        let shown = self.card.as_ref().map(|(card, _)| card.clone());
        match (inputs.first(), &shown) {
            (Some(request), Some(card)) if card.read(cx).id() == request.id() => {
                card.update(cx, |card, cx| card.set_request(request, queue, cx));
                return;
            }
            (None, None) => return,
            _ => {}
        }
        // Another request takes the card: the keyboard follows it, if it was in
        // the card and no secret there is half typed. A secret's request that
        // closed before its card sent anything, as when another client answered
        // it, takes the keyboard nowhere: what the user goes on typing or
        // pasting would reach the composer, and from there the agent.
        let replaces = shown.is_some();
        let focused = shown
            .as_ref()
            .is_some_and(|card| card.read(cx).contains_focus(window, cx));
        let secret = shown.filter(|card| card.read(cx).asks_secret());
        let half_typed = secret.is_some() && secret_half_typed(cx);
        let unsent_secret = secret.is_some_and(|card| !card.read(cx).is_sending());
        let machine = &self.workspace.read(cx).place().machine;
        let home = self.workspace.table().read(cx).home(machine);
        let machine = self.daemon.info().identity();
        let machine = machine.map(|machine| machine.name.clone().into());
        let links = self.transcript.links().clone();
        self.card = inputs.first().cloned().map(|request| {
            let home = home.as_deref();
            let card =
                cx.new(|cx| InputCard::new(request, queue, home, machine, links, window, cx));
            if replaces {
                card.update(cx, InputCard::take_place);
            }
            let subscription = cx.subscribe_in(&card, window, Self::on_card_event);
            (card, subscription)
        });
        self.name_asker(cx);
        self.name_acted_on(cx);
        if focused && self.card.is_some() && !half_typed {
            self.focus_card(window, cx);
        } else if focused && unsent_secret {
            window.focus(self.focus.quiet(), cx);
            self.error = Some(
                "The request for a secret closed before you saved it; nothing you typed was sent"
                    .to_owned(),
            );
        } else if focused {
            window.focus(&self.focus_target(window, cx), cx);
        }
    }

    /// Has the card name the session its request acts on, as the sidebar does.
    fn name_acted_on(&self, cx: &mut Context<'_, Self>) {
        let (Some((card, _)), Some((sidebar, _))) = (&self.card, &self.session_list) else {
            return;
        };
        let title = card.read(cx).request().control().and_then(|control| {
            let list = sidebar.read(cx).list();
            list.title_acted_on(&self.cwd.machine, control)
        });
        card.update(cx, |card, cx| card.name_session(title, cx));
    }

    /// Moves the keyboard from the card to the composer, leaving the card
    /// as the user filled it in. Says whether it was in the card.
    fn leave_card(&self, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let inside = self
            .card
            .as_ref()
            .is_some_and(|(card, _)| card.read(cx).contains_focus(window, cx));
        if inside {
            window.focus(&self.focus_target(window, cx), cx);
        }
        inside
    }

    /// Moves the keyboard into the card, if one shows.
    fn focus_card(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some((card, _)) = &self.card {
            card.update(cx, |card, cx| card.focus(window, cx));
        }
    }

    fn on_card_event(
        &mut self,
        card: &Entity<InputCard>,
        event: &InputCardEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let secret = card.read(cx).asks_secret();
        let card = card.downgrade();
        match event {
            InputCardEvent::Answer(request, answer) => {
                // The keyboard goes back to the composer now, not when the
                // daemon answers, which may be after the user moved on.
                // With more requests waiting, it stays to follow the next;
                // a secret's stays in its box, should the daemon refuse it.
                if self.session.inputs().len() <= 1 && !secret {
                    window.focus(&self.focus_target(window, cx), cx);
                }
                self.answer(*request, answer.clone(), card, window, cx);
            }
            InputCardEvent::Hold(request) => self.hold_input(*request, card, window, cx),
            InputCardEvent::WriteMessage => self.focus_composer(window, cx),
        }
    }

    /// Sends `answer` to open request `request`, whose card takes no other
    /// answer meanwhile. Once the daemon takes it, or has it open no more,
    /// the request closes; if the daemon refuses it or the send fails, the
    /// card takes an answer again, filled in as it was, but for a secret
    /// ([`InputCard::answer_failed`]).
    fn answer(
        &mut self,
        request: InputId,
        answer: Answer,
        card: WeakEntity<InputCard>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.transcript.moves_on();
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        cx.spawn_in(window, async move |this, cx| {
            let sent = daemon.answer(&id, request, &answer).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match sent {
                    // A request no longer open, as when another client
                    // answered first, is done with here too: the card
                    // closes, as for an answer the daemon took.
                    Ok(Answered::Taken | Answered::NotOpen) => {}
                    Err(error) => {
                        let why = error.to_string();
                        let on_card = card.update(cx, |card, cx| card.answer_failed(&why, cx));
                        if !on_card.unwrap_or(false) {
                            this.error = Some(format!("Couldn't send the answer: {why}"));
                            cx.notify();
                        }
                        return;
                    }
                }
                this.session.close_input(request);
                this.after_change(window, cx);
            });
        })
        .detach();
    }

    /// Stops request `request`'s timeout, as the user started on it. The
    /// daemon's word that it is held drops the countdown.
    fn hold_input(
        &mut self,
        request: InputId,
        card: WeakEntity<InputCard>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = daemon.hold(&id, request).await {
                let _ = card.update(cx, |card, _| card.hold_failed());
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(format!("Couldn't stop the question's timeout: {error}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// What the user did on a surface: the store takes it, and every
    /// surface it changed draws again.
    pub(crate) fn on_surface_event(
        &mut self,
        panel: &Entity<SurfacePanel>,
        event: &SurfaceEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let surface = panel.read(cx).surface().to_owned();
        match event {
            SurfaceEvent::Toggle(target) => {
                self.transcript.hold_still(cx);
                panel.update(cx, |panel, cx| panel.toggle(target, cx));
                return;
            }
            SurfaceEvent::Search(target) => {
                self.transcript.hold_still(cx);
                panel.update(cx, |panel, cx| panel.search(target, cx));
                return;
            }
            SurfaceEvent::ShowAll(target) => {
                self.transcript.hold_still(cx);
                panel.update(cx, |panel, cx| panel.show_all(target, window, cx));
                return;
            }
            SurfaceEvent::Link(url) => return self.open_url(url.clone(), cx),
            SurfaceEvent::Write { binding, value } => {
                self.surfaces.fill_in(&surface, binding, value.clone());
            }
            SurfaceEvent::Act {
                target,
                action,
                carries,
            } => {
                let (acted, unkept) = self.surfaces.act(&surface, target, action, *carries);
                if let Some(error) = acted.error {
                    self.error = Some(format!("Couldn't run the form's action: {error}"));
                }
                if let Some(action) = acted.send {
                    // It sends what the form's secret fields hold.
                    if matches!(carries, Carries::Input) && !self.awaiting_join() {
                        secret_over(cx);
                    }
                    self.send_surface_action(
                        action,
                        (target, unkept),
                        panel.downgrade(),
                        window,
                        cx,
                    );
                }
                for url in acted.open {
                    self.open_url(url, cx);
                }
            }
        }
        self.surfaces.redraw(window, cx);
        cx.notify();
    }

    /// The panel of `surface` changed, and may have changed height.
    pub(crate) fn surface_resized(&self, surface: &str, cx: &mut Context<'_, Self>) {
        if let Some(drawn) = self.loading.drawn(&self.session) {
            self.transcript.surface_changed(surface, drawn, cx);
        }
    }

    /// Sends `action`, of the button `target`, to the session. It took
    /// `unkept` along. A session that no longer has the
    /// surface refuses it: unless a later call showed the surface since,
    /// it then says it is out of date, with what the daemon said, and
    /// takes no more.
    fn send_surface_action(
        &mut self,
        action: SurfaceAction,
        (target, unkept): (&SurfaceTarget, Unkept),
        panel: WeakEntity<SurfacePanel>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.awaiting_join() {
            self.surfaces.finished(&self.session, cx);
            self.surfaces.failed(&action, unkept);
            self.error =
                Some("Select this session in the sidebar before submitting the form.".into());
            return;
        }
        self.transcript.moves_on();
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        let Ok(pending) = panel.update(cx, |panel, cx| {
            panel.sending(target, &mut self.surfaces.receipts, &self.session, cx)
        }) else {
            self.surfaces.finished(&self.session, cx);
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let sent = daemon.surface_action(&id, &action).await;
            let _ = this.update_in(cx, |this, window, cx| {
                pending.finish(sent.as_ref().copied());
                this.surfaces.finished(&this.session, cx);
                let _ = panel.update(cx, |panel, cx| {
                    if sent.is_ok() && panel.has_receipt() {
                        panel.change(this.transcript.surface_motion(cx));
                    }
                    cx.notify();
                });
                match sent {
                    Ok(()) => this.surfaces.taken(&action),
                    Err(SurfaceActionError::Stale(said)) => {
                        this.surfaces.mark_stale(&action, said);
                        this.surfaces.redraw(window, cx);
                    }
                    Err(SurfaceActionError::Failed(error)) => {
                        this.surfaces.failed(&action, unkept);
                        this.error = Some(format!("Couldn't send the form's action: {error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Where the composer's MCP requests go: the session, through the
    /// daemon the view has now.
    fn connect_composer(&self, cx: &mut Context<'_, Self>) {
        if self.awaiting_join() {
            return;
        }
        let link = McpLink {
            daemon: self.daemon.clone(),
            session: self.session.id().clone(),
        };
        self.composer
            .update(cx, |composer, _| composer.set_mcp(link));
    }

    /// Whether the session's settings may change: once it is loaded, and a
    /// subagent's once the view holds it.
    fn settings_allowed(&self) -> Availability {
        // Nothing runs again on the model of a channel's session that is over.
        let over = self
            .bot_session()
            .is_some_and(|bot| matches!(bot.seat, Seat::Channel { over: true, .. }));
        if matches!(self.loading, Loading::Ready) && self.holds() && !over {
            Availability::Enabled
        } else {
            Availability::Disabled
        }
    }

    /// The composer's settings, which Settings changes too for a bot's
    /// channel.
    pub(crate) fn settings(&self) -> &Entity<SessionSettings> {
        &self.settings
    }

    /// Whether a change of the session's settings goes through now: once
    /// attached, and caught up with what it is doing.
    pub(crate) fn takes_changes(&self) -> bool {
        self.link == Link::Following
            && self.pace == Pace::CaughtUp
            && !self.session.is_attaching()
            && !self.session.is_replaying()
            && self.settings_allowed() == Availability::Enabled
    }

    /// Why Rho won't let the view follow the session, if it won't.
    pub(crate) fn unfollowed_why(&self) -> Option<SharedString> {
        match (&self.loading, &self.link) {
            (Loading::Failed(why), _) | (_, Link::Refused(why)) => Some(why.clone().into()),
            _ if self.pace == Pace::PutOff => Some("Open the channel's session first.".into()),
            _ => None,
        }
    }

    /// Either a source event or a sidebar rename can change the link.
    fn sync_started_source(&self, cx: &mut Context<'_, Self>) {
        let source = self.session.started_sessions_source();
        let inherited = source.filter(|source| !source.overridden);
        let title = inherited.and_then(|source| {
            let (sidebar, _) = self.session_list.as_ref()?;
            let key = SessionKey::new(self.cwd.machine.clone(), source.session.clone());
            sidebar.read(cx).session_title(&key)
        });
        self.settings
            .update(cx, |settings, cx| settings.sync_source(source, title, cx));
    }

    /// Shows the session's settings, changeable once the session is open,
    /// and offers its commands and skills in the composer.
    fn sync_settings(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.sync_started_source(cx);
        let allowed = self.settings_allowed();
        let turn = if self.session.state().is_busy() {
            Turn::UnderWay
        } else {
            Turn::Idle
        };
        // A channel's session starts none.
        let started = self.session.started_session_defaults();
        let started = started.filter(|_| !self.in_channel());
        self.settings.update(cx, |settings, cx| {
            settings.sync(self.session.options(), window, cx);
            settings.set_engine(self.session.engine(), window, cx);
            settings.set_agent(self.session.agent(), window, cx);
            settings.sync_started(started, window, cx);
            settings.sync_runtime_options(self.session.runtime_options(), window, cx);
            settings.set_allowed(allowed, window, cx);
            settings.set_turn(turn, window, cx);
        });
        let dirs_refused = self
            .unavailable(Capability::AddDirectory)
            .or_else(|| self.unheld_why());
        self.added_dirs
            .update(cx, |dirs, cx| dirs.set_refused(dirs_refused, cx));
        let attach_refused = self.unavailable(Capability::Attachments);
        self.composer.update(cx, |composer, cx| {
            composer.set_commands(self.session.commands(), cx);
            composer.set_attach_refused(attach_refused, cx);
        });
        self.added_dirs.update(cx, |dirs, cx| {
            dirs.sync(self.session.added_dirs(), cx);
        });
    }

    /// The session's suggested next message, unless a question or a message
    /// waits, which goes first.
    fn suggestion(&self) -> Option<SharedString> {
        let waits = !self.session.inputs().is_empty()
            || self.session.held().is_some()
            || self.session.pending_steers().next().is_some();
        let suggestion = self.session.suggestion().filter(|_| !waits)?;
        Some(suggestion.to_owned().into())
    }

    /// Has the transcript find its paths in the session's added
    /// directories too, as the session lists them: before it syncs, so its
    /// first checks look there.
    fn sync_link_dirs(&self, cx: &mut Context<'_, Self>) {
        self.transcript.links().update(cx, |links, cx| {
            links.set_dirs(self.session.added_dirs(), cx);
        });
    }

    /// Words the empty composer, and the added directories, for the kind
    /// of session this is, which a session opened from the list may only
    /// learn as its replay says its agent.
    fn sync_kind(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let kind = self.kind(cx);
        if kind != self.kind {
            self.kind = kind;
            self.added_dirs
                .update(cx, |dirs, cx| dirs.set_kind(kind, cx));
        }
        let hint = self
            .follow_up_hint()
            .or_else(|| {
                let name = self.bot.session.as_ref()?.name.as_ref()?;
                Some(format!("Message {name}").into())
            })
            .unwrap_or_else(|| kind.placeholder_on(self.session.engine().external()).into());
        self.composer
            .update(cx, |composer, cx| composer.set_hint(hint, window, cx));
    }

    /// Paths the transcript names turned out to be files, or a link was
    /// clicked, or right-clicked for its menu.
    fn on_links_event(
        &mut self,
        _: &Entity<PathLinks>,
        event: &LinksEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match event {
            LinksEvent::Found(found) => {
                // The entries the rows were built from, whose paths it
                // checked: not a replay's, which may hold part of a text.
                let drawn = self.loading.drawn(&self.session).unwrap_or_default();
                self.transcript.links_found(found, drawn, cx);
                cx.notify();
            }
            LinksEvent::Open(target) => {
                cx.emit(SessionEvent::Panel(PanelRequest::File(target.clone())));
            }
            LinksEvent::Url(url) => {
                if let Some(id) = linked_id(url) {
                    let links = self.transcript.links().read(cx);
                    let listed = links.session(id, cx).map(|(_, row)| row.id.clone());
                    let key = listed.or_else(|| self.session_targets(cx)(&named_id(url)?.into()));
                    let unlisted = || SessionKey::new(links.machine().clone(), id.into());
                    cx.emit(key.map_or_else(
                        || SessionEvent::NotListed(unlisted()),
                        SessionEvent::GoToRow,
                    ));
                    return;
                }
                let pr = self.pull_request_at(url, cx);
                match link_menu::left_click(url, pr.as_ref(), self.link_here(cx)) {
                    Some(pick) => self.pick(pick, window, cx),
                    None => self
                        .transcript
                        .links()
                        .update(cx, |links, cx| links.follow(None, url, None, cx)),
                }
            }
            LinksEvent::UrlMenu { url, at } if web_link::web_url(url).is_none() => self
                .transcript
                .links()
                .update(cx, |links, cx| links.follow(None, url, Some(*at), cx)),
            LinksEvent::NoFile {
                at: None,
                why: Some(why),
                ..
            } => failure::tell("Couldn't open the link", why.clone(), window, cx),
            LinksEvent::NoFile { at: None, .. } => {}
            LinksEvent::UrlMenu { url, at }
            | LinksEvent::NoFile {
                url, at: Some(at), ..
            } => {
                let link = MenuLink::Url {
                    url: url.clone(),
                    pull_request: self.pull_request_at(url, cx),
                };
                self.show_link_menu(&link, *at, window, cx);
            }
            LinksEvent::FileMenu { file, at } => {
                self.show_link_menu(&MenuLink::File(file.clone()), *at, window, cx);
            }
        }
    }

    /// Opens web page `url` as a click on a link to it in a message does.
    pub(crate) fn open_url(&self, url: String, cx: &mut Context<'_, Self>) {
        let links = self.transcript.links();
        links.update(cx, |_, cx| cx.emit(LinksEvent::Url(url)));
    }

    /// The links of its messages, whose clicks and menus it answers.
    pub(crate) fn links(&self) -> &Entity<PathLinks> {
        self.transcript.links()
    }

    /// What the session can do with a link: whether its files and
    /// `localhost` are another machine's, and whether its Browser panel
    /// opens pages, and is the person's to open them in.
    fn link_here(&self, cx: &App) -> link_menu::Here {
        let agent_browses = self.browser().is_some_and(|browser| {
            browser.driver == BrowserDriver::Agent && browser.state == BrowserState::Running
        });
        let runs = if keys::in_page(cx) {
            Runs::BehindPage
        } else if self.transcript.links().read(cx).machine().is_local() {
            Runs::Here
        } else {
            Runs::Remote
        };
        link_menu::Here {
            runs,
            browser: self.daemon.info().has_browser(),
            agent_browses,
        }
    }

    /// The pull requests, and the session with those under it, whose own its
    /// panel shows. It walks the list: for a click or a menu, not a draw.
    fn panel_pull_requests<'a>(&self, cx: &'a App) -> Option<(&'a PullRequests, PrTree)> {
        let (prs, _) = self.prs.as_ref()?;
        let (sidebar, _) = self.session_list.as_ref()?;
        let tree = sidebar.read(cx).list().pr_tree(&self.key());
        Some((prs.read(cx), tree))
    }

    /// The pull request at `url`, if the panel shows it.
    fn pull_request_at(&self, url: &str, cx: &App) -> Option<PrLink> {
        let (prs, tree) = self.panel_pull_requests(cx)?;
        prs.at_url(&tree, url, cx)
    }

    /// Shows `link`'s menu at `at`, the pointer.
    fn show_link_menu(
        &self,
        link: &MenuLink,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let mut here = self.link_here(cx);
        here.browser &= !self.awaiting_join();
        let entries = link_menu::entries(link, here);
        let on_pick = Self::link_handler(cx);
        self.link_menu.update(cx, |menu, cx| {
            menu.show(
                at,
                |menu, _, _| link_menu::fill(menu, entries, &on_pick),
                window,
                cx,
            );
        });
    }

    fn link_handler(cx: &Context<'_, Self>) -> link_menu::PickHandler {
        let view = cx.weak_entity();
        Rc::new(move |pick, window, cx| {
            let _ = view.update(cx, |this, cx| this.pick(pick, window, cx));
        })
    }

    /// The actions for a file in the right panel.
    pub(crate) fn file_menu(
        &self,
        source: link_menu::FileMenu,
        folder: &Path,
        path: &str,
        menu: PopupMenu,
        cx: &Context<'_, Self>,
    ) -> PopupMenu {
        let file = self.transcript.links().read(cx).file_in(folder, path);
        let entries = link_menu::file_entries(&file, self.link_here(cx).runs, source);
        link_menu::fill(menu, entries, &Self::link_handler(cx))
    }

    /// Does what a link's click, or its menu, picked.
    fn pick(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<'_, Self>) {
        match pick {
            Pick::Panel(PanelRequest::Page(_)) if self.awaiting_join() => {
                self.error = self.lacks(Surface::Browser).map(String::from);
                cx.notify();
            }
            Pick::Panel(request) => cx.emit(SessionEvent::Panel(request)),
            Pick::Desktop(act) => link_menu::act(act, self.transcript.links(), window, cx),
            Pick::Elsewhere { url, panel } => {
                let host = link_menu::host_of(&url);
                let label = self.machines.read(cx).label(&self.cwd.machine);
                let says = format!("{host} is on {label}, not on this computer.");
                let mut notice =
                    Notification::warning(says).id1::<Pick>(("elsewhere", cx.entity_id()));
                if panel {
                    let view = cx.entity().downgrade();
                    notice = notice.action(move |_, _, cx| {
                        let (view, url) = (view.clone(), url.clone());
                        let open = cx.listener(move |notice, _: &ClickEvent, window, cx| {
                            let pick = Pick::Panel(PanelRequest::Page(url.clone()));
                            let _ = view.update(cx, |this, cx| {
                                // Another session may be on screen by now,
                                // whose browser this would take.
                                let here = cx.entity().downgrade();
                                cx.emit(SessionEvent::Show(here));
                                this.pick(pick, window, cx);
                            });
                            notice.dismiss(window, cx);
                        });
                        Button::new("open-elsewhere")
                            .outline()
                            .label("Open in Browser panel")
                            .on_click(open)
                    });
                }
                window.push_notification(notice, cx);
            }
        }
    }

    /// Names handoffs' models again as the runtimes list them, which the
    /// settings read; a replay names them once done.
    fn on_settings_changed(&mut self, _: Entity<SessionSettings>, cx: &mut Context<'_, Self>) {
        if !self.session.is_replaying() {
            self.follow_model(cx);
        }
    }

    fn on_settings_event(
        &mut self,
        _: &Entity<SessionSettings>,
        event: &SettingsEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // Nothing changed yet: the settings ask first, or send it.
        if let SettingsEvent::Switch(model) = event {
            let switch = self.session.switch_to(model.clone());
            self.settings
                .update(cx, |settings, cx| settings.switch(switch, window, cx));
            return;
        }
        match event {
            SettingsEvent::OpenSource(id) => {
                cx.emit(SessionEvent::GoToSession(id.clone()));
                return;
            }
            SettingsEvent::ChannelModels(bot) => {
                cx.emit(SessionEvent::ChannelModels(bot.clone()));
                return;
            }
            SettingsEvent::Changed(options) => {
                self.stopped_switch(None);
                self.error = None;
                if let Some(options) = options {
                    self.session.set_options(options.clone());
                }
            }
            SettingsEvent::Failed { message, switch } => {
                self.command_refresh.cancel_send();
                if !self.stopped_switch(switch.as_ref()) {
                    self.error = Some(message.clone());
                    self.refused_switch = switch.clone().map(|refused| (message.clone(), refused));
                    self.drop_explained_error();
                }
            }
            // An open session's picker offers another runtime's models as
            // a model change; a prompt that waited for a cleared switch goes
            // below.
            SettingsEvent::Runtime { .. }
            | SettingsEvent::Configure(_)
            | SettingsEvent::Settled
            | SettingsEvent::Switch(_) => {}
        }
        self.after_change(window, cx);
        // A prompt that waited for the settings goes once they're answered,
        // and back in the composer if the daemon refused one: its turn
        // would run on settings the user didn't pick.
        if matches!(event, SettingsEvent::Failed { .. }) {
            self.give_back_waiting(window, cx);
        } else {
            self.send_waiting(window, cx);
        }
        cx.emit(SessionEvent::SettingsAnswered);
    }

    /// Why the session couldn't be opened, with Retry.
    fn render_attach_error(&self, why: &str, cx: &Context<'_, Self>) -> EmptyContent {
        // The parent's rows open a subagent's again.
        let retry = self.is_listed().then(|| {
            Self::alert_button("attach-retry", "Retry")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SessionEvent::OpenAgain)))
        });
        let notice = design::Notice::new("attach-error-notice", Tone::Error, why.to_owned());
        let notice = notice.title("Couldn't open this session").ways(retry);
        EmptyContent::new().max_w(rems(36.)).child(notice)
    }

    /// What shows in place of a transcript with no rows yet.
    fn render_placeholder(&self, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        let placeholder = Empty::new();
        match &self.loading {
            Loading::Attaching | Loading::Replaying { .. } => placeholder.header(
                EmptyHeader::new()
                    .media(EmptyMedia::new().child(Spinner::new()))
                    .description(EmptyDescription::new().child("Loading session…")),
            ),
            Loading::Failed(why) => placeholder.content(self.render_attach_error(why, cx)),
            // Its padding alone would take the room of a request on a phone's
            // short page.
            Loading::Ready if window_fit::is_short(window) && self.card.is_some() => {
                return div().flex_1().into_any_element();
            }
            Loading::Ready => match &self.bot.session {
                // Gives way to the message box in a low window.
                Some(bot) => placeholder.min_h_0().overflow_hidden().header(
                    EmptyHeader::new()
                        .media(
                            EmptyMedia::new().child(
                                div()
                                    .id("empty-chat-face")
                                    .test_support()
                                    .child(face(bot.face, rems(4.5))),
                            ),
                        )
                        .title(EmptyTitle::new().children(bot.name.clone())),
                ),
                None => placeholder,
            },
        }
        .into_any_element()
    }

    /// The messages that wait for a session that has no rows yet, under what
    /// stands in for them.
    fn render_unread_alone(&self, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        let act = Self::waiting_handler(&cx.entity().downgrade());
        let tail = self.transcript.tail_items();
        v_flex()
            .size_full()
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_placeholder(window, cx)),
            )
            .child(
                v_flex()
                    .id("unread-alone")
                    .max_h_full()
                    .overflow_y_scroll()
                    .px_4()
                    .pb_3()
                    .children(
                        tail.map(|item| self.transcript.render_tail(item, &[], &act, window, cx)),
                    ),
            )
            .into_any_element()
    }

    /// What builds the transcript's items.
    fn item_builder(
        &self,
        view: &WeakEntity<Self>,
    ) -> impl Fn(usize, &mut Window, &mut App) -> AnyElement + 'static {
        let handlers = Rc::new(self.transcript_handlers(view));
        let content: ItemContent = {
            let view = view.clone();
            let handlers = Rc::clone(&handlers);
            Rc::new(move |place, window, cx| match view.upgrade() {
                Some(view) => {
                    let this = view.read(cx);
                    this.transcript.render_content(
                        place,
                        this.loading.drawn(&this.session).unwrap_or_default(),
                        &handlers,
                        window,
                        cx,
                    )
                }
                None => div().into_any_element(),
            })
        };
        let act = Self::waiting_handler(view);
        let view = view.clone();
        move |ix, window, cx| match view.upgrade() {
            Some(view) => {
                let this = view.read(cx);
                if this.transcript.is_tail(ix) {
                    return this.transcript.render_tail(
                        ix,
                        this.loading.drawn(&this.session).unwrap_or_default(),
                        &act,
                        window,
                        cx,
                    );
                }
                this.transcript.render_item(
                    ix,
                    this.loading.drawn(&this.session).unwrap_or_default(),
                    &this.surfaces,
                    &handlers,
                    &content,
                    cx,
                )
            }
            None => div().into_any_element(),
        }
    }

    fn render_transcript(&self, window: &Window, cx: &mut Context<'_, Self>) -> AnyElement {
        // A replaying session may have entries already, but no rows yet.
        let drawn = self.loading.drawn(&self.session);
        if drawn.is_none_or(<[Entry]>::is_empty) {
            if !self.transcript.has_tail() {
                return self.render_placeholder(window, cx);
            }
            if drawn.is_none() {
                return self.render_unread_alone(window, cx);
            }
        }

        let view = cx.entity().downgrade();
        let build = self.item_builder(&view);
        let near_top = {
            let view = view.clone();
            move |window: &mut Window, cx: &mut App| {
                let view = view.clone();
                window.defer(cx, move |window, cx| {
                    let _ = view.update(cx, |this, cx| this.fetch_older(window, cx));
                });
            }
        };
        let holder = Holder::new(view.clone(), Rc::clone(&self.held_rows));
        let on_wheel = move |turn: WheelTurn, window: &mut Window, cx: &mut App| {
            let _ = view.update(cx, |this, _| match turn {
                WheelTurn::Begins => this.transcript.let_scroll(),
                WheelTurn::Scrolled => this.surfaces.scrolled(window),
            });
        };
        let id = SharedString::from(format!("transcript-{}", self.session.id()));
        let landed = self.transcript.step_jump(
            self.loading.drawn(&self.session).unwrap_or_default(),
            &self.surfaces,
            window,
            cx,
        );
        if let Some(part) = landed {
            self.focus_landed(part, window, cx);
        }
        let list = self
            .transcript
            .render_list(id, build, holder, on_wheel, near_top, cx);
        let rail = self.render_turn_rail(window, cx);
        div()
            .relative()
            .flex_1()
            .min_h_0()
            // Before the text with the keyboard copies for itself.
            .capture_action(cx.listener(|this, _: &Copy, window, cx| {
                if this.copy_past_view(window, cx) {
                    cx.stop_propagation();
                }
            }))
            // The scrollbar scrolls too.
            .capture_any_mouse_down(cx.listener(|this, _, _, _| this.transcript.let_scroll()))
            .child(self.link_menu.clone())
            .child(
                self.transcript.list(
                    div()
                        .id("transcript")
                        .test_support()
                        .aria_label("Transcript")
                        .size_full()
                        .child(
                            // A press that nothing in it takes brings the
                            // keyboard to the view, not to the list, which
                            // leaves it where it was.
                            div()
                                .size_full()
                                .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                                    this.focus.tapped(window, cx);
                                    if !window.default_prevented() {
                                        window.focus(this.focus.quiet(), cx);
                                    }
                                }))
                                .child(list),
                        ),
                    Self::row_key,
                    self.loading.drawn(&self.session).unwrap_or_default(),
                    window,
                    cx,
                ),
            )
            .children(rail)
            .into_any_element()
    }

    /// Says so while no connection follows the session: what it shows
    /// stays, and comes up to date once one does.
    fn render_link(&self, cx: &Context<'_, Self>) -> Option<impl IntoElement> {
        let (tone, Notice { title, text }) = match &self.link {
            Link::Following => return None,
            // Nothing, too, once the link is back and the session is being
            // followed again.
            Link::Waiting(_) => {
                let machine = self.key().machine;
                let machines = self.machines.read(cx);
                let outage = machines.said_outage(&machine)?;
                let now = cx.background_executor().now();
                let notice = outage.notice(&machines.label(&machine), now);
                (Tone::Info, notice)
            }
            // A restarted daemon holds no session yet.
            Link::Reconnecting => (
                Tone::Info,
                Notice {
                    title: "Reconnecting".to_owned(),
                    text: "Waiting for Rho…".to_owned(),
                },
            ),
            Link::Lost => (
                Tone::Warning,
                Notice {
                    title: "Disconnected from Rho".to_owned(),
                    text: "This session isn't being followed.".to_owned(),
                },
            ),
            Link::Refused(why) => (
                Tone::Error,
                Notice {
                    title: "Couldn't follow this session again".to_owned(),
                    text: why.clone(),
                },
            ),
        };
        let button = match &self.link {
            Link::Following | Link::Reconnecting => None,
            Link::Waiting(_) | Link::Lost => {
                let connect = DaemonAction::Connect(self.key().machine);
                let machines = self.machines.clone();
                let (label, icon) = machines.read(cx).connect_label(&self.key().machine);
                let button = Self::alert_button("link-reconnect", label).icon(icon);
                Some(button.on_click(move |_, _, cx| machines::ask(&machines, connect.clone(), cx)))
            }
            Link::Refused(_) => {
                let follow = cx.listener(|_, _: &ClickEvent, _, cx| {
                    cx.emit(SessionEvent::FollowAgain);
                });
                Some(Self::alert_button("link-retry", "Retry").on_click(follow))
            }
        };
        let notice = design::Notice::new("link-notice", tone, text);
        Some(notice.title(title).ways(button))
    }

    /// The button of a notice that does again, as `label` says, what the
    /// notice says failed.
    fn alert_button(id: &'static str, label: &'static str) -> Button {
        Button::new(id)
            .outline()
            .with_size(TOOL)
            .icon(Lucide::RotateCw)
            .label(label)
    }

    /// Gives the request that waits its shape. In a low page the message has the
    /// room while the user writes it, else the request. Any other focus may be a
    /// control or a menu of the one that shows, which keeps the room for it.
    fn shape_card(&self, window: &Window, cx: &mut Context<'_, Self>) -> Shape {
        let Some((card, _)) = &self.card else {
            return Shape::Whole;
        };
        let opens = self.focus.is_idle(window, cx)
            || card.read(cx).contains_focus(window, cx)
            || (self.find.as_ref()).is_some_and(|bar| bar.is_focused(window, cx));
        let shape = if !window_fit::is_low_for_request(window) {
            Shape::Whole
        } else if self.in_channel() {
            Shape::Alone
        } else if self.composer.focus_handle(cx).is_focused(window) {
            Shape::Folded
        } else if opens {
            Shape::Alone
        } else {
            match card.read(cx).shape() {
                Shape::Whole => Shape::Folded,
                kept @ (Shape::Folded | Shape::Alone) => kept,
            }
        };
        let mode = self.settings.read(cx).shown_mode();
        let composition = if self.in_channel() {
            composer::Composition::ReadOnly
        } else {
            composer::Composition::Editable
        };
        card.update(cx, |card, _| card.show_as(shape, mode, composition));
        shape
    }

    /// Whether a request shows more than its header.
    fn shows_request(&self, cx: &App) -> bool {
        (self.card.as_ref()).is_some_and(|(card, _)| !card.read(cx).minimized())
    }

    /// Errors, approvals and the composer, under the transcript. A
    /// subagent's session shows only how its run failed, its own running
    /// work and the hooks it lacks.
    fn render_footer(&self, window: &Window, cx: &mut Context<'_, Self>) -> AnyElement {
        let shape = self.shape_card(window, cx);
        let alone = matches!(shape, Shape::Alone);
        // The footer shrinks below its content when the window is too
        // short for it: the input card gives up the room, scrolling.
        let inner = v_flex()
            .w_full()
            .min_h_0()
            .max_w(CONTENT_WIDTH)
            .mx_auto()
            .gap(if alone && self.in_channel() {
                space::PART
            } else {
                space::SIBLING
            })
            .children(self.render_link(cx))
            .children(self.render_failure(cx));
        let wrap = |content: gpui_kit::Div| {
            v_flex()
                .min_h_0()
                .w_full()
                .px_4()
                .map(|footer| match Room::of(window) {
                    Room::Sides => footer.pb_3(),
                    Room::Page => footer.pb_2(),
                })
                .child(content)
                .into_any_element()
        };
        if !self.takes_messages() {
            return wrap(
                inner
                    .children(self.render_error(cx))
                    .children(self.render_kept())
                    .children(self.render_background(cx))
                    .children(self.render_hooks_notice(cx).map(|(row, _)| row))
                    .child(self.render_subagent_status(cx)),
            );
        }
        let (mut hooks, mut scrolled) = (self.render_hooks_notice(cx), None);
        // Where the notice may scroll out of sight, the request says it too.
        if window_fit::is_short(window) {
            scrolled = hooks.take().map(|(row, says)| {
                if let Some((card, _)) = &self.card {
                    card.update(cx, |card, _| card.hooks_off = says);
                }
                row
            });
        }
        wrap(
            inner
                .when_some(self.render_error(cx), |bar, error| {
                    if alone && self.in_channel() {
                        bar.child(
                            div()
                                .id("channel-error")
                                .flex_shrink_0()
                                .max_h(window.line_height() * 2.)
                                .overflow_y_scroll()
                                .child(error),
                        )
                    } else {
                        bar.child(error)
                    }
                })
                .children(self.render_history_notice(cx))
                .children(self.sign_in_card(cx))
                .when_some(self.card.as_ref(), |this, (card, _)| {
                    // Usually a share of the view, so the transcript keeps a
                    // strip of what led to the request; its middle scrolls.
                    let most = self.height * card.read(cx).most(window);
                    this.child(
                        v_flex()
                            .min_h_0()
                            .when(
                                matches!(shape, Shape::Whole) && most > Pixels::ZERO,
                                |this| this.max_h(most),
                            )
                            .child(card.clone()),
                    )
                })
                .children(self.render_beside(scrolled, window, cx))
                .children(self.render_not_restored(cx))
                .children(hooks.map(|(row, _)| row))
                .when(!alone || self.in_channel(), |this| {
                    this.child(self.render_message_bar(shape, window, cx))
                }),
        )
    }

    /// Once a draft can go, offer the same send as the send key. Before
    /// the last prompt's answer we don't know whether it will steer or start a turn.
    fn draft_mode(&self, cx: &App) -> ComposerMode {
        let mode = self.composer_mode();
        if mode != ComposerMode::Stop || !self.has_composer() {
            return mode;
        }
        let Some(prompt) = self.composer.read(cx).sendable(cx) else {
            return mode;
        };
        if self.is_busy() && self.session.command_of(prompt.text()).is_some() {
            return mode;
        }
        if self.outgoing.is_some() {
            return if self.awaits_answer()
                && prompt.about().is_none()
                && side_question(prompt.text()).is_none()
            {
                ComposerMode::Send
            } else {
                mode
            };
        }
        if self.instant_chat() {
            ComposerMode::Send
        } else if self.turn_runs() && self.can_steer(&prompt) {
            ComposerMode::During(During::Steer)
        } else {
            ComposerMode::During(During::Wait)
        }
    }

    fn render_message_bar(
        &self,
        shape: Shape,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let send_view = cx.entity().downgrade();
        let stop_view = send_view.clone();
        let stop = move |window: &mut Window, cx: &mut App| {
            let _ = stop_view.update(cx, |this, cx| this.stop(window, cx));
        };
        let composer = Composer::new(
            &self.composer,
            self.draft_mode(cx),
            move |window, cx| {
                let _ = send_view.update(cx, |this, cx| this.send(window, cx));
            },
            stop,
        )
        .on_queue(self.offers_queue().then(|| {
            let view = cx.entity().downgrade();
            move |window: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |this, cx| this.send_after_turn(window, cx));
            }
        }))
        .when(self.shows_request(cx), Composer::under_request)
        .settings(self.settings.clone())
        .usage(Some(self.usage_ring(cx)));
        if let Some(Seat::Channel { url, over, .. }) = self.bot_session().map(|bot| &bot.seat) {
            let actions = h_flex()
                .flex_wrap()
                .justify_center()
                .gap(space::SIBLING)
                .when(*over, |row| {
                    row.child(
                        div()
                            .id("channel-over")
                            .test_support()
                            .child("This session is over"),
                    )
                })
                .when_some(url.clone(), |row, url| {
                    row.child(
                        Button::new("open-in-discord")
                            .outline()
                            .icon(Lucide::ExternalLink)
                            .label("Open in Discord")
                            .on_click(move |_, _, cx| {
                                crate::desktop::hand(
                                    crate::desktop::Handed::Page(url.to_string()),
                                    cx,
                                );
                            }),
                    )
                });
            // It has no MCP servers, and may do less than any permission mode
            // allows.
            return composer.read_only(actions, shape, window, cx);
        }
        composer
            .status(self.mcp.clone())
            .refused(self.send_refusal(cx))
            .suggestion(self.suggestion())
            .on_machine(&self.cwd.machine)
            .into_any_element()
    }

    /// The failed request's error, if one failed outside a turn, which
    /// the user can close.
    fn render_error(&self, cx: &Context<'_, Self>) -> Option<impl IntoElement> {
        let message = self.error.clone()?;
        let bypass = match self.refused_switch() {
            Some(RefusedSwitch::Mode { to, needs }) => {
                Some(self.bypass_button(to.clone(), *needs, cx))
            }
            Some(RefusedSwitch::Handoff(_)) | None => None,
        };
        let close = Button::new("session-error-close").on_click(cx.listener(|this, _, _, cx| {
            this.error = None;
            cx.notify();
        }));
        let notice = design::Notice::new("session-error", Tone::Warning, message);
        Some(notice.close(close).ways(bypass))
    }

    /// The button on the refusal of a switch to `to`, whose runtime runs in
    /// Bypass alone: it asks, then switches in Bypass.
    fn bypass_button(&self, to: ModelRef, needs: NeedsBypass, cx: &Context<'_, Self>) -> Button {
        let view = cx.entity().downgrade();
        needs
            .button(Asker::Session, move |window, cx| {
                let _ = view.update(cx, |this, cx| this.use_in_bypass(to.clone(), window, cx));
            })
            .disabled(self.settings_allowed() == Availability::Disabled)
    }

    /// Switches to `to` in Bypass. The person agreed to its handoff as they
    /// picked it, so it isn't asked again.
    fn use_in_bypass(&mut self, to: ModelRef, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.settings_allowed() == Availability::Disabled {
            return;
        }
        self.error = None;
        let switch = self.session.switch_to(to).agreed();
        self.settings.update(cx, |settings, cx| {
            settings.switch_in_bypass(switch, window, cx);
        });
        cx.notify();
    }

    /// How full the context is, for the composer's footer, which opens the
    /// session's context in the right panel: the only way to open it. A
    /// side chat's opens nothing: the panel it sits in shows the session it
    /// forks.
    fn usage_ring(&self, cx: &Context<'_, Self>) -> UsageRing {
        let ring = UsageRing::new(self.session.usage().cloned());
        // A runtime that reports no context has no Context surface to open.
        if self.is_side() || self.unavailable(Capability::ContextReports).is_some() {
            return ring;
        }
        let view = cx.entity().downgrade();
        ring.on_click(move |_, cx| {
            let _ = view.update(cx, |_, cx| {
                cx.emit(SessionEvent::Panel(PanelRequest::Surface(Surface::Context)));
            });
        })
    }

    /// The running background work; a subagent's session can't stop its
    /// own. A bot's shows in the right panel alone, but its children that
    /// wait for the person stay here.
    fn render_background(&self, cx: &mut Context<'_, Self>) -> Option<BackgroundList> {
        let running: &[BackgroundWork] = match self.bot_session() {
            Some(_) => &[],
            None => self.session.background(),
        };
        let list = BackgroundList::new(
            running,
            &self.listed.put_off,
            &self.sources(cx),
            Self::open_handler(cx.entity().downgrade()),
        )?;
        if !self.holds() {
            return Some(list);
        }
        Some(list.stoppable(&self.stopping, Self::stop_handler(cx.entity().downgrade())))
    }

    /// The running work, the plan and `hooks`, a notice of them. Where the page
    /// is too low, they give way before a request or the message does, down to
    /// one row, and scroll.
    fn render_beside(
        &self,
        hooks: Option<AnyElement>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<impl IntoElement> {
        // Its one row would lie over the request, a Stop on what opens it.
        if self.card.is_some() && window_fit::is_strip(window) {
            return None;
        }
        let view = cx.entity().downgrade();
        let plan = PlanList::new(self.session.plan(), self.plan, move |_, cx| {
            let _ = view.update(cx, |this, cx| {
                this.plan.toggle();
                cx.notify();
            });
        })
        // A bot's is its own notes, not for who reads its chats.
        .filter(|_| self.bot_session().is_none());
        let work = self.render_background(cx);
        let is_any = work.is_some() || plan.is_some() || hooks.is_some();
        let rows = v_flex()
            .gap(space::SIBLING)
            // What scrolls cuts off a focus ring at its edge.
            .p(composer::FOCUS_RING)
            .children(work)
            .children(plan)
            .children(hooks);
        is_any.then(|| {
            scrolls("beside-message", &self.beside, rows)
                .m(-composer::FOCUS_RING)
                .flex_shrink(GIVES_WAY_FIRST)
                .min_h(BESIDE_LEAST)
                // Sixteen two-line process rows fill an 800 px window.
                // Keep half the view for the message and conversation.
                .when(self.height > Pixels::ZERO, |this| {
                    this.max_h(self.height / 2.)
                })
                .child(more_beyond(&self.beside))
        })
    }

    /// What the rows of the session's background work read besides the
    /// work: a side chat's rows open no output, as its panel shows its
    /// session's.
    fn sources<'a>(&'a self, cx: &'a App) -> Sources<'a> {
        Sources {
            runs: &self.runs,
            processes: self.processes.read(cx),
            entity: &self.processes,
            output: if self.is_side() {
                OpensOutput::No
            } else {
                OpensOutput::Yes
            },
        }
    }

    /// Only copy the ended rows that will show, not every command in a
    /// busy session on every tick. A subagent can't stop its own work.
    pub(crate) fn background_surface(view: &Entity<Self>, cx: &App) -> BackgroundSurface {
        let this = view.read(cx);
        let work: Vec<_> = this
            .listed_background(this.session.background())
            .cloned()
            .collect();
        let surface = BackgroundSurface::new(
            &work,
            this.listed_background(this.session.ended_background()),
            this.session.ended_background_dropped(),
            &this.sources(cx),
            Self::open_handler(view.downgrade()),
        );
        if !this.holds() {
            return surface;
        }
        surface.stoppable(&this.stopping, Self::stop_handler(view.downgrade()))
    }

    /// The work of `work` that Background work lists, in the ⋯ menu and the
    /// panel: processes, workflows, and the ended subagents Agents doesn't
    /// show, as rho stops listing a run some time after it ended. One that
    /// runs shows above the composer, or here in a bot's session.
    fn listed_background<'a>(
        &'a self,
        work: &'a [BackgroundWork],
    ) -> impl DoubleEndedIterator<Item = &'a BackgroundWork> {
        let machine = self.key().machine;
        work.iter().filter(move |work| {
            let in_agents = || {
                let id = work.session()?;
                let key = SessionKey::new(machine.clone(), id);
                self.listed.children.get(&key)
            };
            work.kind() != BackgroundKind::Subagent
                || match work.status() {
                    BackgroundStatus::Running => self.bot_session().is_some(),
                    _ => in_agents().is_none(),
                }
        })
    }

    /// Stops a piece of the background work, from its row.
    fn stop_handler(view: WeakEntity<Self>) -> StopHandler {
        Rc::new(move |work, window, cx| {
            let _ = view.update(cx, |this, cx| {
                this.stop_background(work.clone(), window, cx);
            });
        })
    }

    /// What a click in the transcript of `view` calls.
    fn transcript_handlers(&self, view: &WeakEntity<Self>) -> Handlers {
        let act: ActionHandler = {
            let view = view.clone();
            Rc::new(move |action, _, cx| {
                let _ = view.update(cx, |this, cx| this.act(action, cx));
            })
        };
        let open: link::OpenHandler = {
            let view = view.clone();
            Rc::new(move |link, window, cx| {
                let _ = view.update(cx, |this, cx| this.open_link(link.clone(), window, cx));
            })
        };
        let copy_text: CopyText = {
            let view = view.clone();
            Rc::new(move |ix, cx| {
                let text = view.upgrade().and_then(|view| {
                    let this = view.read(cx);
                    let entries = this.loading.drawn(&this.session)?;
                    this.transcript.copied(ix, entries)
                });
                text.unwrap_or_default().into()
            })
        };
        let moves: MoveHandler = {
            let view = view.clone();
            Rc::new(move |action, window, cx| {
                let _ = view.update(cx, |this, cx| this.take_move(&action, window, cx));
            })
        };
        let retry_older: RetryHandler = {
            let view = view.clone();
            Rc::new(move |window, cx| {
                let _ = view.update(cx, |this, cx| this.retry_older(window, cx));
            })
        };
        let retry_outputs: OutputRetry = {
            let view = view.clone();
            Rc::new(move |_, cx| {
                let _ = view.update(cx, SessionView::retry_outputs);
            })
        };
        let whole: WholeText = {
            let view = view.clone();
            Rc::new(move |ix, cut, cx| {
                let whole = view.upgrade().and_then(|view| {
                    let this = view.read(cx);
                    match this.loading.drawn(&this.session)?.get(ix)? {
                        Entry::Tool(tool) => cut.whole(tool).map(|text| text.to_owned().into()),
                        _ => None,
                    }
                });
                whole.unwrap_or_default()
            })
        };
        let view = view.clone();
        let owner = view.clone();
        let retry_handoff: HandoffRetry = Rc::new(move |model, window, cx| {
            let _ = view.update(cx, |this, cx| {
                // The user said yes to this switch before its handoff
                // failed: Retry doesn't ask again.
                let change = this.session.switch_to(model).agreed();
                this.settings.update(cx, |settings, cx| {
                    settings.switch(Switch::Go(change), window, cx);
                });
            });
        });
        Handlers {
            session: self.session.id().clone(),
            chat: if !self.daemon.info().prompt_about() || self.bot_session().is_none() {
                rho_ui_core::chat::Chat::Unsupported
            } else if self.in_channel() {
                rho_ui_core::chat::Chat::Channel
            } else {
                rho_ui_core::chat::Chat::Private
            },
            bot_name: self.bot_session().and_then(|bot| bot.name.clone()),
            message: Rc::new(move |action, window, cx| {
                let _ = owner.update(cx, |this, cx| this.chat_action(action, window, cx));
            }),
            act,
            open,
            copy_text,
            moves,
            retry_older,
            whole,
            retry_outputs,
            retry_handoff,
        }
    }

    /// Opens what a line, a card or a step of the transcript links: a session,
    /// what was said with one, what some news says, a tab of the session's browser in the right
    /// panel, or a pull request there if it shows it, else in the browser.
    pub(crate) fn open_link(
        &mut self,
        link: link::Link,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let event = match link {
            link::Link::PullRequest { id, url } => {
                let Some(link) = self
                    .panel_pull_requests(cx)
                    .and_then(|(prs, tree)| prs.at_card(&tree, &id, &url, cx))
                else {
                    crate::desktop::hand(crate::desktop::Handed::Page(url), cx);
                    return;
                };
                SessionEvent::Panel(PanelRequest::PullRequest(link))
            }
            link::Link::Messages(other, at) => return self.open_messages(other, at, window, cx),
            link::Link::News(at, item) => return self.open_news(at, item, window, cx),
            link::Link::Posts(at) => return self.open_posts(at, window, cx),
            link::Link::Session(id) => SessionEvent::GoToSession(id),
            link::Link::SessionOn(on, id) => SessionEvent::GoToSessionOn(on, id),
            link::Link::BrowserTab(tab) => SessionEvent::Panel(PanelRequest::BrowserTab(tab)),
            link::Link::Subagent { session, title } => {
                SessionEvent::OpenSubagent { session, title }
            }
        };
        cx.emit(event);
    }

    /// Opens what a row of the background work opens: a subagent's
    /// session, or a process's output, in the right panel's Background
    /// surface.
    fn open_handler(view: WeakEntity<Self>) -> OpenHandler {
        Rc::new(move |opens, _, cx| {
            let _ = view.update(cx, |this, cx| match opens {
                Opens::Waiting(id) => cx.emit(SessionEvent::OpenWaiting(id.clone())),
                Opens::Session { session, title } => cx.emit(SessionEvent::OpenSubagent {
                    session: session.clone(),
                    title: title.clone(),
                }),
                Opens::Output(id) => {
                    if this
                        .processes
                        .read(cx)
                        .followed()
                        .is_some_and(|f| f.log.id() == id)
                    {
                        this.unfollow_output(cx);
                        return;
                    }
                    this.processes
                        .update(cx, |processes, cx| processes.follow(id, cx));
                    cx.emit(SessionEvent::Panel(PanelRequest::Surface(
                        Surface::Background,
                    )));
                }
            });
        })
    }

    /// Closes the inline process output.
    pub(crate) fn unfollow_output(&mut self, cx: &mut Context<'_, Self>) {
        self.processes.update(cx, Processes::unfollow);
    }

    /// The folders the session works in, by their index into the
    /// workspaces: its own and those added, or for a subagent, those of the
    /// session it runs under.
    pub(crate) fn folders(&self, cx: &App) -> Vec<usize> {
        if let Some(parent) = self.parent() {
            return parent.read(cx).folders(cx);
        }
        let added = self.added_dirs.read(cx).indices().iter().copied();
        added.chain([self.workspace.index()]).collect()
    }

    /// The folder the session itself works in, as one of
    /// [`Self::folders`].
    pub(crate) fn folder(&self, cx: &App) -> usize {
        self.parent()
            .map_or(self.workspace.index(), |parent| parent.read(cx).folder(cx))
    }

    /// The repositories the session's folder holds, for the title bar's
    /// card; none if the bar doesn't name the folder.
    fn held_repositories<'a>(&self, cx: &'a App) -> Vec<&'a Workspace> {
        let workspaces = self.workspace.table().read(cx);
        let folder = self.folder(cx);
        let projects = self.projects(cx);
        let own = workspaces.get(folder).place();
        if projects.first().is_none_or(|first| first.place() != own) {
            return Vec::new();
        }
        let mut held = workspaces.held(folder);
        // One added to the session as well is named as its project.
        held.retain(|repo| {
            projects
                .iter()
                .all(|project| project.place() != repo.place())
        });
        held
    }

    /// How much of the title bar shows.
    #[cfg(test)]
    pub(crate) fn title_step(&self, cx: &App) -> crate::title_bar::Step {
        self.title_fit.read(cx).step()
    }

    /// The project, which starts a new session in it, the sessions above
    /// this one, each a link to it, and this one's title, with
    /// triggers and ⋯ menu at the right.
    fn render_title_bar(&self, window: &Window, cx: &mut Context<'_, Self>) -> TitleBar {
        let mut above = Vec::new();
        let mut next = self.parent();
        while let Some(view) = next {
            next = view.read(cx).parent();
            above.push(view);
        }
        let machine = self.machines.read(cx).tag(&self.cwd.machine);
        // A bot's folder is no project.
        let bar = match &self.bot.session {
            Some(BotSession {
                name, face, seat, ..
            }) => {
                let named = |name: &Option<SharedString>| {
                    name.clone().unwrap_or_else(|| self.title().into())
                };
                let bar = match seat {
                    Seat::Private => TitleBar::new(&[], named(name), None),
                    Seat::Channel { name: channel, .. } => {
                        TitleBar::new(&[], named(channel), None).bot(*face, name.clone())
                    }
                };
                bar.on_machine(machine)
            }
            None => TitleBar::new(&self.projects(cx), self.title(), machine)
                .holding(&self.held_repositories(cx)),
        };
        let mut bar = bar.runtime(self.session.engine().external());
        let this = cx.entity().downgrade();
        if let Some(back) = self.back(cx) {
            let this = this.clone();
            bar = bar.back(&back.title, move |_, cx| {
                let _ = this.update(cx, |_, cx| cx.emit(SessionEvent::Back));
            });
        }
        if !self.in_no_project(cx) {
            bar = bar.on_project({
                let this = this.clone();
                move |_, cx| {
                    let _ = this.update(cx, |_, cx| cx.emit(SessionEvent::NewSession));
                }
            });
        }
        for view in above.into_iter().rev() {
            let (this, target) = (this.clone(), view.downgrade());
            bar = bar.parent(view.read(cx).title(), move |_, cx| {
                let _ = this.update(cx, |_, cx| cx.emit(SessionEvent::Show(target.clone())));
            });
        }
        let step = self.title_fit.read(cx).step();
        let mut tools = Vec::new();
        tools.extend(self.title_bar.triggers.as_ref().and_then(|(triggers, _)| {
            triggers::title_button(triggers, &self.key(), step, window, cx)
        }));
        tools.push(self.render_header_menu(window, cx));
        bar.mark(self.render_origin(cx))
            .tools(tools)
            .fit(self.title_fit.clone())
    }

    /// "from node0 · grok": the machine tag of a session a linked machine
    /// started for an outside agent there ([`Self::origin`],
    /// [`origin_tag`]), whole.
    fn render_origin(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let origin = self.listed.origin.as_ref()?;
        let machines = self.machines.read(cx);
        let tag = origin_tag("title-from".into(), origin, machines, cx.theme());
        Some(tag.flex_shrink_0().into_any_element())
    }
}

impl SessionView {
    /// The transcript scrolled, or remeasured an item, as a text view does
    /// when its parse lands: find may have been waiting for that parse.
    fn scroller_changed(
        &mut self,
        _: Entity<MessageScrollerState>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let drawn = self.loading.drawn(&self.session).unwrap_or_default();
        let story = self.transcript.found_story(drawn);
        if self.transcript.find_reparsed(drawn, cx) {
            let moved = self.transcript.found_story(drawn) != story;
            self.fetch_outputs(cx);
            if moved {
                self.show_found_story(window, cx);
            }
        }
        self.older_scrolled(cx);
        if !self.transcript.scroller().read(cx).is_scrolled_up() {
            self.ended_above = false;
        }
        cx.notify();
    }

    /// Opens the find bar, or puts the keyboard back in it with its text
    /// selected.
    pub(crate) fn open_find(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.close_messages(window, cx);
        let drawn = self.loading.drawn(&self.session).unwrap_or_default();
        self.transcript.prepare_find(drawn);
        let bar = self.find.get_or_insert_with(|| FindBar::new(window, cx));
        bar.focus(window, cx);
        cx.notify();
    }

    /// Opens the find bar on `query`, as a search across sessions does to
    /// show a match it found: its current match is the first at or after
    /// the entry that shows `at`, once the transcript is built.
    pub(crate) fn find_at(
        &mut self,
        query: &str,
        at: Option<Location>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.close_messages(window, cx);
        let bar = self.find.get_or_insert_with(|| FindBar::new(window, cx));
        bar.set_query(query, window, cx);
        if keys::raises_keyboard(window, cx) {
            window.focus(&self.focus_target(window, cx), cx);
        } else {
            bar.focus(window, cx);
        }
        self.pending_find = Some(PendingFind {
            query: query.to_owned(),
            at,
        });
        self.find_pending(window, cx);
    }

    /// Finds what [`Self::find_at`] asked for, once the transcript is
    /// built and holds its message.
    fn find_pending(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !matches!(self.loading, Loading::Ready) {
            return;
        }
        let Some(pending) = self.pending_find.take() else {
            return;
        };
        let Some(PendingFind { query, at }) = self.seek_hit(pending, window, cx) else {
            return;
        };
        let from = at.and_then(|at| self.session.entry_at(&at)).unwrap_or(0);
        self.transcript
            .find_from(&query, self.session.entries(), from, cx);
        self.fetch_outputs(cx);
        self.show_found_story(window, cx);
        cx.notify();
    }

    /// Finds what the find bar holds now, paging in older history for it.
    fn find_query(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        // The user's own query replaces the one a search opened with.
        self.pending_find = None;
        let Some(bar) = &self.find else {
            return;
        };
        let query = bar.query(cx);
        let drawn = self.loading.drawn(&self.session).unwrap_or_default();
        self.transcript.find(&query, drawn, cx);
        // A match may open its step.
        self.fetch_outputs(cx);
        self.show_found_story(window, cx);
        self.seek_find(window, cx);
        cx.notify();
    }

    /// Moves to the next or previous match.
    fn find_step(&mut self, direction: Direction, window: &mut Window, cx: &mut Context<'_, Self>) {
        let drawn = self.loading.drawn(&self.session).unwrap_or_default();
        self.transcript.find_step(direction, drawn, cx);
        self.fetch_outputs(cx);
        self.show_found_story(window, cx);
        cx.notify();
    }

    /// Closes the find bar and clears its matches; what they opened stays
    /// open.
    fn close_find(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.find.take().is_some() {
            let drawn = self.loading.drawn(&self.session).unwrap_or_default();
            self.transcript.close_find(drawn, cx);
            self.seek_find(window, cx);
            window.focus(&self.focus_target(window, cx), cx);
            cx.notify();
        }
    }
}

#[cfg(test)]
impl SessionView {
    /// What the composer holds, for UI tests.
    pub(crate) fn composer_text(&self, cx: &App) -> String {
        self.composer.read(cx).input().read(cx).value().to_string()
    }

    /// The composer's text box, and the caret in it, for UI tests.
    pub(crate) fn composer_box(
        &self,
        cx: &App,
    ) -> (gpui_kit::Bounds<Pixels>, Option<gpui_kit::Bounds<Pixels>>) {
        let input = self.composer.read(cx).input().read(cx);
        let caret = input.prepaint_caret_geometry();
        (
            input.input_bounds(),
            caret.map(|caret| caret.cursor_bounds()),
        )
    }

    /// Where byte `end` of the composer's text is drawn, for UI tests.
    pub(crate) fn composer_text_end(
        &self,
        end: usize,
        cx: &App,
    ) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        let input = self.composer.read(cx).input().read(cx);
        input.range_to_bounds(&(end..end))
    }

    /// Where the composer's cursor is drawn, for UI tests.
    pub(crate) fn composer_cursor(&self, cx: &App) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        let input = self.composer.read(cx).input().read(cx);
        Some(input.prepaint_caret_geometry()?.cursor_bounds())
    }

    /// The session state behind this view, for UI tests.
    pub(crate) fn session(&self) -> &Session {
        &self.session
    }

    /// The kind of session the empty composer is worded for, for UI tests.
    #[cfg(test)]
    pub(crate) fn composer_placeholder(&self) -> Kind {
        self.kind
    }

    /// Whether the composer is asking for the MCP catalog, for UI tests.
    #[cfg(test)]
    pub(crate) fn composer_is_asking_catalog(&self, cx: &App) -> bool {
        self.composer.read(cx).is_asking_catalog()
    }

    /// Whether the composer still reads an MCP resource, for UI tests.
    #[cfg(test)]
    pub(crate) fn composer_is_reading(&self, cx: &App) -> bool {
        self.composer.read(cx).is_reading()
    }

    /// The message the composer holds, attachments and all, for UI tests.
    pub(crate) fn composer_prompt(&self, cx: &App) -> Prompt {
        self.composer.read(cx).prompt(cx)
    }

    /// The transcript, for UI tests.
    pub(crate) fn transcript(&self) -> &Transcript {
        &self.transcript
    }

    /// How far down the transcript is scrolled: the first of the scroller's
    /// items on screen, and the pixels from its top, for UI tests.
    pub(crate) fn scroll_top(&self, cx: &App) -> (usize, f32) {
        let top = self.transcript.scroller().read(cx).logical_scroll_top();
        (top.item_ix, f32::from(top.offset_in_item))
    }
}

impl Render for SessionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        self.sync_unread(cx);
        let drawn = self.loading.drawn(&self.session).unwrap_or_default();
        self.transcript.say_finished(cx);
        self.transcript.follow_keyboard(drawn, window, cx);
        self.settle_hooks_notice(Conversation::Stays, window, cx);
        v_flex()
            .id("session-view")
            .test_support()
            .track_focus(self.focus.quiet())
            .on_any_mouse_down(cx.listener(|this, _, window, cx| this.focus.tapped(window, cx)))
            .capture_key_up(cx.listener(|this, _, window, cx| this.offer_all_selected(window, cx)))
            // macOS tells of no key let go while Cmd is held.
            .on_modifiers_changed(cx.listener(|this, _, window, cx| {
                this.offer_all_selected(window, cx);
                if this.offers_queue() {
                    cx.notify();
                }
            }))
            .size_full()
            // A side chat's tab names it.
            .when(!self.is_side(), |this| {
                this.child(self.render_title_bar(window, cx))
            })
            .children(self.find.as_ref().map(|bar| {
                let progress = self.find_progress(cx);
                bar.render(self.transcript.found(), progress, window, cx)
            }))
            .child(
                v_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_transcript(window, cx))
                    .children(self.render_messages(cx)),
            )
            .child(self.surfaces.watch_pointer())
            // What was said with a session takes its room, unless a request
            // waits there.
            .when(self.messages.is_none() || self.card.is_some(), |this| {
                this.child(self.render_footer(window, cx))
            })
            .child(self.focus.first_letter())
            .on_prepaint({
                let view = cx.entity().downgrade();
                move |bounds, _, cx| {
                    let height = bounds.size.height;
                    let changed = view.update(cx, |this, _| {
                        std::mem::replace(&mut this.height, height) != height
                    });
                    // A notify while the window is drawn schedules no frame.
                    if changed.unwrap_or_default() {
                        cx.defer(move |cx| {
                            let _ = view.update(cx, |_, cx| cx.notify());
                        });
                    }
                }
            })
    }
}

/// The first entry whose row must be built again over what was built for
/// `shown`: where the replay that replaced it first `differs`
/// ([`Session::keep_arrivals`]), or the first surface before that, whose
/// panel a new store makes again.
fn first_change(shown: &[Entry], differs: usize) -> usize {
    shown[..differs]
        .iter()
        .position(|entry| matches!(entry, Entry::Surface(_)))
        .unwrap_or(differs)
}

/// "explorer · Claude Opus 5.5 · High": the agent a subagent's session runs
/// as, then its [`crate::session_settings::model_summary`]. The default agent goes unnamed, as every
/// session the user starts runs as it. "Subagent" while the daemon has said
/// neither.
fn runs_as(agent: Option<&str>, model: Option<SharedString>) -> SharedString {
    let agent = agent.filter(|agent| *agent != "default");
    match (agent, model) {
        (Some(agent), Some(model)) => format!("{agent} · {model}").into(),
        (Some(agent), None) => SharedString::from(agent.to_owned()),
        (None, Some(model)) => model,
        (None, None) => "Subagent".into(),
    }
}

/// Longest first-prompt title, in characters: rho's `FALLBACK_TITLE_CHARS`,
/// so the header matches the title rho lists for an untitled session.
const PROMPT_TITLE_CHARS: usize = 80;

/// The first prompt's text on one line, cut to [`PROMPT_TITLE_CHARS`]. It
/// runs on every daemon event, so it reads only as far into the prompt as
/// the title needs: one character more tells whether to cut.
fn first_prompt(session: &Session) -> Option<String> {
    let text = session.entries().iter().find_map(|entry| match entry {
        Entry::User(message) => Some(message.words()),
        Entry::Agent(_)
        | Entry::Thought(_)
        | Entry::Tool(_)
        | Entry::Notice(_)
        | Entry::Compaction(_)
        | Entry::Handoff(_)
        | Entry::Surface(_)
        | Entry::Child(_)
        | Entry::Wake(_) => None,
    })?;
    let mut line: String = text
        .split_whitespace()
        .enumerate()
        .flat_map(|(n, word)| (n > 0).then_some(' ').into_iter().chain(word.chars()))
        .take(PROMPT_TITLE_CHARS + 1)
        .collect();
    if line.is_empty() {
        return None;
    }
    if line.chars().count() > PROMPT_TITLE_CHARS {
        let end = line
            .char_indices()
            .nth(PROMPT_TITLE_CHARS - 1)
            .map_or(line.len(), |(at, _)| at);
        line.truncate(end);
        line.push('…');
    }
    Some(line)
}

#[cfg(test)]
mod tests {
    use super::runs_as;

    /// The default agent goes unnamed, and whichever of agent and model the
    /// daemon has said yet shows alone.
    #[test]
    fn a_subagent_names_its_agent_unless_it_is_the_default() {
        let model = || Some("Huge · High".into());
        let cases = [
            (Some("explorer"), model(), "explorer · Huge · High"),
            (Some("default"), model(), "Huge · High"),
            (Some("explorer"), None, "explorer"),
            (None, model(), "Huge · High"),
            (Some("default"), None, "Subagent"),
        ];
        for (agent, model, label) in cases {
            assert_eq!(runs_as(agent, model).as_ref(), label, "agent {agent:?}");
        }
    }
}
