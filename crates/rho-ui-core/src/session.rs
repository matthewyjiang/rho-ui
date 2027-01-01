//! One session's conversation as the UI shows it, rebuilt from the daemon's
//! session events. Pure state: no I/O, no GUI.
//!
//! Messages are keyed by their message ID: a chunk appends, a whole user
//! message replaces. Tool calls are keyed by their call ID and merge field by
//! field.
//!
//! A session starts out holding its events: the daemon sends an attachment's
//! replay right after the attach response, and the two reach the UI on
//! separate paths. [`Session::attached`] takes the response, then the events
//! held so far, so the response always lands first.
//!
//! A session also keeps where its events left off.
//! When the daemon stops sending them, as when the client fell behind or
//! the daemon restarted, [`Session::reattach`] holds them again and gives
//! that cursor for the next attach: a daemon that still has the events
//! after it sends only those, and the session carries on as it was. One
//! that no longer has them, after it unloaded the session or restarted,
//! resumes after the last saved entry the session saw, and the session
//! drops what it showed after that entry; one from before saved entries
//! replays the whole conversation, which replaces what the session showed.

mod children;
mod ending;
mod handoff;
mod history;
mod messages;
mod output;
mod switch;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};

use chrono::{DateTime, Utc};
use web_time::{SystemTime, UNIX_EPOCH};

use rho_protocol::display::{
    NotificationAnswer, NotificationCard, NotificationId, NotificationInfo, NotificationItem,
    NotificationSubject, NotificationUrgency, Presentation, ToolFamily,
};
use rho_protocol::{
    AnswerStop, CardTone, CompactionId, CompactionStatus, CompactionTrigger, DaemonId,
    DiscordMessage, EntryId, JobState, MessageOrigin, MissingHook, ReplayStart, Resolution, Seq,
    SessionActivity, SessionAttachAnswer, SessionBackgroundEndedResponse, SessionCall,
    SessionEvent, SessionEventEnvelope, SessionOptions as WireOptions, SessionPullRequests,
    StreamId, ToolCallUpdate, TurnErrorKind, TurnOutcome,
};

use crate::{
    background::{BackgroundKind, BackgroundStatus, BackgroundWork},
    browser_step::{BrowserMark, BrowserStep},
    daemon::{Location, SessionId, SessionMark},
    input::{InputId, InputRequest},
    options::{
        CommandInfo, Commands, SessionOptions, StartedSessionDefaults, StartedSessionsSource,
    },
    platform,
    prompt::{Attachment, Image, Prompt},
    queue::MessageQueue,
    runtime::Engine,
    streamed_reply::{MissingReply, StreamedReply},
    surface::{PlacedSurface, Sent, SurfaceRef, SurfaceStore},
    tool_card::ToolCard,
    tool_diff,
    turn_clock::TurnInstant,
};

pub use children::{CallLink, ChildCall, ChildResult, Wake};
pub use ending::{CutShort, Recovery};
pub use handoff::{
    Handoff, HandoffId, HandoffMove, HandoffSide, HandoffState, PermissionModeChange,
};
pub use history::{Earlier, HistoryPage};
pub use messages::{said_about, said_with, speaks, Said, Sent as SentMessage, Side};
pub use output::{Deferred, FetchedOutput, OutputKind, OutputRef};
pub use switch::{HandoffAsk, ModelChange, Switch};

/// An opaque event for one session. Only [`Session::apply`] reads it.
#[derive(Clone, Debug)]
pub struct SessionUpdate {
    /// Its place in the session's stream; see [`Session::reattach`].
    pub(crate) seq: Seq,
    pub(crate) event: SessionEvent,
    /// When it happened, when the daemon says: live, and for a saved event
    /// a replay repeats, to the second.
    pub(crate) at: Option<DateTime<Utc>>,
    /// What the event, a notification card, is about, typed.
    pub(crate) notification: Option<Box<NotificationInfo>>,
    /// The saved entry the events before it show the conversation
    /// through, from a daemon that says.
    pub(crate) after_entry: Option<EntryId>,
    /// Who wrote the event, a user message, when the person did not.
    pub(crate) origin: Option<Origin>,
    pub(crate) about: Option<Box<crate::chat::PromptAbout>>,
}

impl SessionUpdate {
    /// What a `rho/session/event` notification carries, with the session
    /// it is for.
    pub(crate) fn from_wire(envelope: SessionEventEnvelope) -> (SessionId, Self) {
        let SessionEventEnvelope {
            params,
            at,
            notification,
            after_entry,
            about,
            origin,
            ..
        } = envelope;
        let update = Self {
            seq: params.seq,
            event: params.event,
            at: at.and_then(unix_millis),
            notification,
            after_entry,
            about,
            origin: origin.map(Origin::from_wire),
        };
        (params.session.into(), update)
    }

    /// The session's pull requests, when this update says they changed:
    /// all of them, to replace what the client holds, never to merge.
    /// [`Session::apply`] ignores them; a session holds no pull requests.
    pub fn pull_requests(&self) -> Option<&SessionPullRequests> {
        match &self.event {
            SessionEvent::PullRequests { pull_requests } => Some(pull_requests.as_ref()),
            _ => None,
        }
    }

    /// The session's mark, when this update says it changed: set by any
    /// client, this one too, or by the daemon itself. `Some(None)` once
    /// cleared, or set to a kind this client does not know. Saved
    /// conversations hold none, so a replay may carry only the changes
    /// since the last save. [`Session::apply`] ignores it; a session holds
    /// no mark.
    pub fn mark_changed(&self) -> Option<Option<SessionMark>> {
        match &self.event {
            SessionEvent::MarkChanged { mark } => {
                Some(mark.as_ref().and_then(SessionMark::from_wire))
            }
            _ => None,
        }
    }
}

/// Where a session's events left off, from [`Session::reattach`]: an
/// attach that sends it back continues from there. It holds at least one
/// of the two.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cursor {
    /// The last event's place in its stream, which lasts as long as the
    /// stream.
    pub(crate) seq: Option<rho_protocol::Cursor>,
    /// The last saved entry the stream marked, which outlasts it.
    pub(crate) entry: Option<EntryId>,
    /// The surfaces the view will keep if the daemon resumes here.
    known_surfaces: Vec<String>,
}

impl Cursor {
    /// What an attach or observe continues from. A fresh view keeps nothing.
    pub(crate) fn parts(
        cursor: Option<&Self>,
    ) -> (Option<rho_protocol::Cursor>, Option<EntryId>, &[String]) {
        cursor.map_or((None, None, &[]), |cursor| {
            (
                cursor.seq.clone(),
                cursor.entry.clone(),
                &cursor.known_surfaces,
            )
        })
    }
}

/// The newest saved entry the session's stream marked, and where the
/// session stood just before the first event that marked it, or just after
/// it when that was a turn's end, whose answer the saved conversation
/// holds. It goes back there when the daemon resumes after that entry.
#[derive(Clone, Debug)]
struct SavedPoint {
    entry: EntryId,
    mark: Mark,
}

/// Where a session's conversation stood: what a replay that starts from
/// there builds on, which [`Session::rewind_to`] goes back to.
#[derive(Clone, Debug)]
struct Mark {
    /// How many entries it had.
    entries: usize,
    turn: LiveTurn,
    reply: StreamedReply,
    opening: TurnOpening,
    plan: Vec<PlanItem>,
    answered: Option<TurnId>,
    start: ending::Start,
}

impl Mark {
    /// The conversation's start, which a replay of all of it builds on.
    fn start() -> Self {
        Self {
            entries: 0,
            turn: LiveTurn::default(),
            reply: StreamedReply::default(),
            opening: TurnOpening::Opened,
            plan: Vec::new(),
            answered: None,
            start: ending::Start::Unseen,
        }
    }
}

/// What [`Session::attached`] did with what the session showed.
#[derive(Clone, Debug, PartialEq)]
pub enum Continuity {
    /// It stands: this was the session's first attach, or the daemon sends
    /// only what came after the session's cursor.
    Kept,
    /// The daemon replays the whole conversation, or all of it after the
    /// last saved entry the session saw, which replaced it: its entries
    /// start over from there, as [`Session::take_removed`] says. A view
    /// can keep drawing the entries it had, `shown`, until the replay is
    /// all there, then rebuild from the first that changed instead. The
    /// first `kept` stay as they were, and what they placed with them,
    /// such as surfaces: a replay of the whole conversation keeps none.
    Replaced {
        /// The entries the session had.
        shown: Vec<Entry>,
        /// How many of them it kept.
        kept: usize,
    },
}

/// What `rho/session/new` or `rho/session/fork` returned. Hand it to
/// [`Session::from_setup`].
#[derive(Clone, Debug, PartialEq)]
pub struct SessionSetup {
    pub(crate) id: SessionId,
    pub(crate) options: WireOptions,
    pub(crate) worktree: Option<Worktree>,
    /// The agent the session was opened as, when the request named one.
    pub(crate) agent: Option<String>,
}

impl SessionSetup {
    /// The session this setup belongs to.
    pub fn id(&self) -> &SessionId {
        &self.id
    }

    /// The worktree the daemon added for the session, for one opened in
    /// [`Checkout::NewWorktree`].
    pub fn worktree(&self) -> Option<&Worktree> {
        self.worktree.as_ref()
    }
}

/// Where a new session works.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Checkout {
    /// In its workspace, as it is.
    #[default]
    Local,
    /// In a git worktree the daemon adds for it, on a new branch from the
    /// repository's `HEAD`, so sessions in one repository never write the
    /// same files. The daemon removes the worktree once it is clean and
    /// merged, and keeps the branch.
    NewWorktree,
}

/// A git worktree the daemon added for a session to work in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    pub(crate) branch: String,
    pub(crate) path: PathBuf,
}

impl Worktree {
    /// The branch checked out in it, new when the session opened.
    pub fn branch(&self) -> &str {
        &self.branch
    }

    /// Its root directory, under the rho home.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// What `rho/session/attach` returned, with the session's ended background
/// work. Hand it to [`Session::attached`].
#[derive(Debug)]
pub struct Attached {
    pub(crate) answer: Box<SessionAttachAnswer>,
    /// The session's ended background work, read just before the attach,
    /// from a daemon that keeps it (`ended_background`); `None` from an
    /// earlier one.
    pub(crate) ended: Option<SessionBackgroundEndedResponse>,
    /// Whether it only watches the session, whose answer may then lack what
    /// the session runs without.
    pub(crate) observed: bool,
}

impl Attached {
    /// Whether the answer names hooks the session runs without.
    pub fn says_missing_hooks(&self) -> bool {
        !self.answer.missing.is_empty()
    }

    /// The directory the session works in: in its worktree, for one that
    /// has one.
    pub fn workspace(&self) -> &Path {
        &self.answer.response.workspace
    }

    /// How long the turn under way had run when the attachment began.
    pub fn turn_elapsed(&self) -> Option<Duration> {
        self.answer
            .response
            .turn_elapsed_ms
            .map(Duration::from_millis)
    }
}

/// Whether rho is working on this session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunState {
    /// Waiting for a prompt.
    Idle,
    /// A turn is in progress, or waits for a slot to run in.
    Running,
    /// The turn waits for a person, such as an approval.
    NeedsAction,
    /// Someone stopped the last turn.
    Cancelled,
    /// The last turn failed.
    Failed(String),
    /// The last turn failed because what runs it isn't signed in, or its
    /// sign-in was refused. Holds the daemon's message.
    Unauthenticated(String),
    /// The last turn failed because the agent of another runtime running
    /// the session couldn't bring back its own copy of the conversation;
    /// every later turn fails the same way, so the session can only be
    /// read, or started afresh. Holds the daemon's message.
    NotRestored(String),
}

impl RunState {
    /// True while a turn is in progress.
    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Running | Self::NeedsAction)
    }
}

/// Context fill and spend, as the daemon last reported them.
#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    used: u64,
    size: Option<u64>,
    cost_usd: Option<f64>,
}

impl Usage {
    /// Context tokens in use.
    pub fn used(&self) -> u64 {
        self.used
    }

    /// Context window size in tokens, when the model's is known.
    pub fn size(&self) -> Option<u64> {
        self.size
    }

    /// What the session has cost so far, in US dollars.
    pub fn cost_usd(&self) -> Option<f64> {
        self.cost_usd
    }
}

/// Where a tool call is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolStatus {
    /// Announced, not started; may be waiting on approval.
    Pending,
    /// Running now.
    Running,
    /// Finished.
    Done,
    /// Finished with an error, or its run ended under it.
    Failed,
    /// A cancel of its turn stopped it before it finished.
    Cancelled,
}

/// What a tool call does, as rho classes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolKind {
    /// Reads files.
    Read,
    /// Edits, deletes or moves files.
    Edit,
    /// Searches files or code.
    Search,
    /// Runs a command.
    Execute,
    /// Planning the agent shows as a tool call.
    Think,
    /// Fetches something from the web.
    Fetch,
    /// Anything else.
    #[default]
    Other,
}

impl ToolKind {
    fn from_wire(kind: rho_protocol::ToolKind) -> Self {
        use rho_protocol::ToolKind as Kind;

        match kind {
            Kind::Read => Self::Read,
            Kind::Edit | Kind::Delete | Kind::Move => Self::Edit,
            Kind::Search => Self::Search,
            Kind::Execute => Self::Execute,
            Kind::Think => Self::Think,
            Kind::Fetch => Self::Fetch,
            _ => Self::Other,
        }
    }
}

/// One piece of a tool card's body.
#[derive(Clone, Debug, PartialEq)]
pub enum ToolContent {
    /// Output text, such as a command's stdout.
    Text(String),
    /// An image the tool produced, such as `read_file`'s preview of one.
    Image(Image),
    /// One changed file, with the change as a patch in git format. A
    /// moved file's patch renames it.
    Diff {
        /// The file the change touches; a moved file's new path.
        path: PathBuf,
        /// The change, from the texts the daemon sent.
        patch: String,
    },
    /// A big text, image or diff the daemon left out, to fetch when it
    /// shows.
    Deferred(Deferred),
}

/// A tool rho ran, shown as a card.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    id: String,
    title: String,
    kind: ToolKind,
    status: ToolStatus,
    content: Vec<ToolContent>,
    card: Option<ToolCard>,
    link: Option<CallLink>,
    file: Option<PathBuf>,
    /// Where a call that moved one file, and did nothing else, put it, from
    /// the workspace.
    moved_to: Option<String>,
    /// What a call of one of rho's browser tools did, boxed: most calls
    /// aren't.
    browser: Option<Box<BrowserStep>>,
    /// What a call of the bot's `message_channel` posts, boxed as the above.
    post: Option<Box<Post>>,
    /// The emoji a call of the bot's `react` names.
    reaction: Option<Box<str>>,
    /// What a `sessions` call says to another session, boxed as the above.
    sending: Option<Box<messages::Sending>>,
    /// When the daemon last sent of it.
    updated: Option<DateTime<Utc>>,
    /// The content as the daemon sent it, while some of it is deferred and
    /// not yet fetched: a fetched item goes back in here, so a move's two
    /// diffs pair up again ([`Session::fill_output`]).
    unfetched: Option<Vec<rho_protocol::ToolContent>>,
}

impl ToolCall {
    /// The daemon's ID for the call.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// What it does, such as the command it runs. Empty until the daemon says.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// What the call does; [`ToolKind::Other`] until the daemon says.
    pub fn kind(&self) -> ToolKind {
        self.kind
    }

    /// Where the call is in its life.
    pub fn status(&self) -> ToolStatus {
        self.status
    }

    /// Output and file changes, in order. The output is what the model
    /// read; [`Self::card`] says what to show a person instead.
    pub fn content(&self) -> &[ToolContent] {
        &self.content
    }

    /// How the call looks, once the daemon sent its card. A call cut off
    /// before it finished keeps its last one.
    pub fn card(&self) -> Option<&ToolCard> {
        self.card.as_ref()
    }

    /// The session a `sessions` call acted on, followed or started, such
    /// as one it prompted or waited on, once it finished well: rho names it
    /// for a client to link to. A subagent's is its card's to open
    /// ([`Entry::Child`]).
    pub fn session(&self) -> Option<&SessionId> {
        match self.link.as_ref()? {
            CallLink::Started(session) | CallLink::Named(session) => Some(session),
            CallLink::Subagent { .. } => None,
        }
    }

    /// The run of the subagent an `agent` call started, once it finished.
    pub(crate) fn subagent(&self) -> Option<&str> {
        match self.link.as_ref()? {
            CallLink::Subagent { run, .. } => Some(run),
            CallLink::Started(_) | CallLink::Named(_) => None,
        }
    }

    /// The file a read names, as its one location from the daemon, which
    /// joins the path the model wrote onto the session's folder, with `.`
    /// and `..` taken by name ([`platform::lexical_path`]); `None` for
    /// another kind of call, or a read that names no file, as an MCP
    /// tool's doesn't. It is for telling files apart, not for opening: a
    /// remote machine's path reads by this machine's rules.
    pub(crate) fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// The call in one line: a browser call's own (rho's card for one is
    /// its bare tool name), else its card's header, or else its title.
    pub fn label(&self) -> &str {
        if let Some(step) = &self.browser {
            return step.line();
        }
        self.card
            .as_ref()
            .map(ToolCard::header)
            .filter(|header| !header.is_empty())
            .unwrap_or(&self.title)
    }

    /// Takes what `update` says of a browser call, before the rest of it:
    /// rho marks every card of one, from its first, with the browser
    /// family, and its title is the bare tool name
    /// (`tools/browser/schema.rs`). Another title is another tool, whose
    /// card says again whether it is a browser's; the same one keeps what
    /// the input said.
    fn read_browser_update(&mut self, update: &ToolCallUpdate) {
        let title = update.title.as_deref().unwrap_or(&self.title);
        if title != self.title {
            self.browser = None;
        }
        let browser_card = match &update.display {
            Some(Presentation::Card(card) | Presentation::SummaryCard(card)) => {
                card.family == ToolFamily::Browser
            }
            _ => false,
        };
        if browser_card && self.browser.is_none() {
            self.browser = Some(Box::new(BrowserStep::new(title)));
        }
        if let (Some(step), Some(input)) = (&mut self.browser, &update.raw_input) {
            step.read_input(input);
        }
    }

    /// Takes what `update` says of the bot's `message_channel` or `react`
    /// call, whose title is the bare tool name.
    fn read_post(&mut self, update: &ToolCallUpdate) {
        let title = update.title.as_deref().unwrap_or(&self.title);
        // Another tool may have the name, but not the kind too.
        let kind = update.kind.map_or(self.kind, ToolKind::from_wire);
        let title = if kind == ToolKind::Other { title } else { "" };
        if title == "react" {
            let emoji = (update.raw_input.as_ref()).and_then(|input| input.get("emoji")?.as_str());
            self.reaction = emoji.map(Box::from).or(self.reaction.take());
        } else {
            self.reaction = None;
        }
        if title != "message_channel" {
            self.post = None;
            return;
        }
        let post = self.post.get_or_insert_default();
        let Some(input) = &update.raw_input else {
            return;
        };
        let destination = input.get("destination").and_then(serde_json::Value::as_str);
        post.destination = destination.map(str::to_owned);
        // A channel's session names them in `mention`, the private chat in
        // `mentions`.
        let mentions = input.get("mention").or_else(|| input.get("mentions"));
        let mentions = mentions.and_then(serde_json::Value::as_array);
        let mentions = mentions.into_iter().flatten();
        let names = mentions.filter_map(serde_json::Value::as_str);
        post.mentions = names
            .map(|name| name.trim_start_matches('@').to_owned())
            .collect();
        let text = input.get("text").and_then(serde_json::Value::as_str);
        text.unwrap_or_default().clone_into(&mut post.text);
    }

    /// The emoji the bot reacted with to the message that started its turn,
    /// if the call did that and it was taken.
    pub fn reaction(&self) -> Option<&str> {
        self.reaction
            .as_deref()
            .filter(|_| self.status == ToolStatus::Done)
    }

    /// What the call says as the machine's bot, where the session answers or
    /// in another channel; `None` for any other call.
    pub fn post(&self) -> Option<&Post> {
        self.post.as_deref()
    }

    /// Where Discord has what it posted in another channel, which is what
    /// the call then says.
    pub fn post_url(&self) -> Option<&str> {
        self.post.as_ref()?.destination.as_ref()?;
        self.content.iter().find_map(|content| match content {
            ToolContent::Text(url) => Some(url.trim()).filter(|url| {
                url.starts_with("https://discord.com/channels/")
                    && !url.contains(char::is_whitespace)
            }),
            _ => None,
        })
    }

    /// When the daemon last sent of it.
    pub fn updated(&self) -> Option<DateTime<Utc>> {
        self.updated
    }

    /// What a call of one of rho's browser tools did: one line, the tab it
    /// acted in, and where on the page; `None` for any other call.
    pub fn browser_step(&self) -> Option<&BrowserStep> {
        self.browser.as_deref()
    }
}

/// What a bot says where its session answers, or posts elsewhere.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Post {
    /// The Discord channel, by id, that it goes to from the private chat;
    /// `None` for one said in the session's own place.
    pub destination: Option<String>,
    /// The accounts it @s, by name or id, as the model named them: other
    /// people's text.
    pub mentions: Vec<String>,
    /// Markdown.
    pub text: String,
}

/// A user message: Markdown text and what was attached to it, from the
/// person, or from whoever [`Self::origin`] names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserMessage {
    id: String,
    prompt: Prompt,
    steer: bool,
    arrived: Option<DateTime<Utc>>,
    origin: Option<Origin>,
    /// How its turn ended, if it did and this client knows.
    end: Option<ending::TurnEnd>,
}

/// Who wrote a user message the person did not, as the daemon says. A
/// daemon from before it says so marks no message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Another session sent it, with session control's prompt or steer.
    Session {
        /// The session that sent it.
        id: SessionId,
        /// Its daemon when it sent the message from another machine.
        on: Option<DaemonId>,
        /// Its title when it sent the message, if it had one.
        title: Option<String>,
    },
    /// Someone wrote it on Discord, to the machine's bot. Its text is made
    /// for the model; a person reads this.
    Discord(Asked),
    /// Rho wrote it.
    Rho(RhoNotice),
    /// A sender a newer daemon names that this client doesn't know: not the
    /// person, but no one it can name.
    Other,
}

/// An @ of the machine's bot, with what was written before it, or the work
/// that came of one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    /// The account's name as it was then, which another may share.
    pub name: String,
    /// The channel's name as it was then.
    pub channel: String,
    /// What was written there since the bot last read it, the oldest first
    /// and the account's own message last.
    pub messages: Vec<DiscordMessage>,
    /// Whether the bot read only the newest, as there were too many.
    pub older_left_out: bool,
    /// Whether it starts work the account asked for and the person approved.
    /// Its one message is then the task, which the bot wrote.
    pub approved: bool,
}

impl Asked {
    /// The task the bot wrote for the account, if this is one: its one
    /// message. A bot can ask too, but then the message has its own name.
    pub fn task(&self) -> Option<&DiscordMessage> {
        let is_task = |last: &&DiscordMessage| last.bot && last.name != self.name;
        (self.messages.last()).filter(|last| self.approved || is_task(last))
    }
}

impl Origin {
    /// Who the daemon says wrote a message.
    pub(crate) fn from_wire(origin: MessageOrigin) -> Self {
        match origin {
            MessageOrigin::Session {
                id, title, address, ..
            } => Self::Session {
                id: id.into(),
                on: address.map(|address| address.machine),
                title,
            },
            MessageOrigin::Discord {
                name,
                channel,
                messages,
                older_left_out,
                approved,
                ..
            } => Self::Discord(Asked {
                name,
                channel,
                messages,
                older_left_out,
                approved,
            }),
            MessageOrigin::Rho { notice, .. } => Self::Rho(RhoNotice::from_wire(notice)),
            _ => Self::Other,
        }
    }
}

/// Why rho wrote a user message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RhoNotice {
    /// It continues a turn a daemon restart cut short.
    Restart,
    /// It tells the session of something that happened outside its turns.
    Notification,
    /// A reason a newer daemon gives; still rho's.
    Other,
}

impl RhoNotice {
    fn from_wire(notice: rho_protocol::RhoNotice) -> Self {
        match notice {
            rho_protocol::RhoNotice::Restart => Self::Restart,
            rho_protocol::RhoNotice::Notification => Self::Notification,
            _ => Self::Other,
        }
    }
}

impl UserMessage {
    /// The original message for a reply or reaction.
    pub fn about(&self) -> Option<&crate::chat::PromptAbout> {
        self.prompt.about()
    }

    /// The daemon's ID for the message.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Its text, which may be empty when it is only attachments.
    pub fn text(&self) -> &str {
        self.prompt.text()
    }

    /// What was asked on Discord, if it came from there.
    pub fn asked(&self) -> Option<&Asked> {
        match &self.origin {
            Some(Origin::Discord(asked)) => Some(asked),
            _ => None,
        }
    }

    /// What its writer said, for a person to read: its text, but the
    /// account's own words of one from Discord.
    pub fn words(&self) -> &str {
        match self.asked() {
            Some(asked) => asked.messages.last().map_or("", |last| &last.text),
            None => self.text(),
        }
    }

    /// Its images and files, in order.
    pub fn attachments(&self) -> &[Attachment] {
        self.prompt.attachments()
    }

    /// Whether it is a steer that applied while this client followed the
    /// session live. The daemon's replay of a conversation does not mark
    /// steers, so a replayed one reads as a prompt.
    pub fn is_steer(&self) -> bool {
        self.steer
    }

    /// When it arrived; see [`Notice::arrived`].
    pub fn arrived(&self) -> Option<DateTime<Utc>> {
        self.arrived
    }

    /// Who wrote it, when the person did not; `None` for the person's own.
    pub fn origin(&self) -> Option<&Origin> {
        self.origin.as_ref()
    }
}

/// Text from the agent, as Markdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    id: String,
    text: String,
    arrived: Option<DateTime<Utc>>,
    /// When its latest text arrived.
    updated: Option<DateTime<Utc>>,
}

impl Message {
    /// The daemon's ID for the message.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Everything received so far.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// When its first text arrived; see [`Notice::arrived`].
    pub fn arrived(&self) -> Option<DateTime<Utc>> {
        self.arrived
    }
}

/// Now, from `web-time`'s clock, which works in a browser too.
fn now() -> DateTime<Utc> {
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    DateTime::from_timestamp_millis(i64::try_from(since_epoch.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

/// How a [`Notice`], or one event it tells of, reads, as rho's tone says:
/// the color it shows in. What it asks of the reader is its [`Urgency`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeTone {
    /// Routine news.
    Neutral,
    /// Something went well: work finished, checks passed.
    Success,
    /// Something may need attention.
    Warning,
    /// Something failed.
    Error,
    /// Something to look at, as a question is.
    Accent,
}

impl NoticeTone {
    fn from_wire(tone: CardTone) -> Self {
        match tone {
            CardTone::Success => Self::Success,
            CardTone::Warning => Self::Warning,
            CardTone::Error => Self::Error,
            CardTone::Accent => Self::Accent,
            // Neutral, and a tone a newer daemon adds.
            _ => Self::Neutral,
        }
    }
}

/// What a [`Notice`] asks of the reader, least first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Urgency {
    /// Progress, or work stopped on purpose: safe to fold away.
    Routine,
    /// Worth a look: finished work, a pull request that moved.
    Notable,
    /// A question waits, or something failed that needs a fix.
    NeedsYou,
}

impl Urgency {
    /// What rho says a notification card or item asks; none for a value
    /// this client doesn't know, or an item that doesn't say.
    fn from_wire(urgency: NotificationUrgency) -> Option<Self> {
        match urgency {
            NotificationUrgency::NeedsYou => Some(Self::NeedsYou),
            NotificationUrgency::Notable => Some(Self::Notable),
            NotificationUrgency::Routine => Some(Self::Routine),
            _ => None,
        }
    }

    /// What a card of `tone` asks, read off its tone, for a rho that sends
    /// no urgency: an error or a question needs the reader, finished work
    /// or a warning is worth a look, the rest is routine.
    fn of_tone(tone: NoticeTone) -> Self {
        match tone {
            NoticeTone::Error | NoticeTone::Accent => Self::NeedsYou,
            NoticeTone::Success | NoticeTone::Warning => Self::Notable,
            NoticeTone::Neutral => Self::Routine,
        }
    }
}

/// A message from rho that is not part of the conversation: a card, such
/// as a background result, or a notice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    tone: NoticeTone,
    urgency: Urgency,
    title: String,
    description: Option<String>,
    arrived: Option<DateTime<Utc>>,
    /// Whether it tells news ([`Self::is_card`]).
    card: bool,
    /// What a notification card is about, typed, when rho says.
    notification: Option<Box<NotificationInfo>>,
    /// Whether a child's card shows it instead ([`ChildCall::result`]).
    absorbed: bool,
}

/// What the person answered, as a [`Notice`] says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnswerText<'a> {
    /// Each question with its answer, in plain text.
    Each(&'a [NotificationAnswer]),
    /// All of it in Markdown, from a rho before 3.39.
    Whole(&'a str),
}

impl Notice {
    /// A plain notice, routine: its first line is its title, and the rest,
    /// such as a provider's diagnostic under "provider diagnostic:", its
    /// detail.
    fn text(text: &str, arrived: Option<DateTime<Utc>>) -> Self {
        let (title, description) = match text.split_once('\n') {
            Some((title, rest)) if !rest.trim().is_empty() => {
                (title.to_owned(), Some(rest.trim().to_owned()))
            }
            _ => (text.trim().to_owned(), None),
        };
        Self {
            tone: NoticeTone::Neutral,
            urgency: Urgency::Routine,
            title,
            description,
            arrived,
            card: false,
            notification: None,
            absorbed: false,
        }
    }

    /// A card. Its detail is the first of its bodies that isn't empty,
    /// Markdown then plain. It is as urgent as its `notification` says (a
    /// value a newer rho adds reads as routine, as the protocol says), or,
    /// from a rho that sends none, as its tone reads.
    fn card(
        title: String,
        texts: [String; 2],
        shown: Option<&NotificationCard>,
        tone: CardTone,
        notification: Option<Box<NotificationInfo>>,
        arrived: Option<DateTime<Utc>>,
    ) -> Self {
        let bodies = Self::bodies(texts, shown, notification.as_deref());
        let is_reminder = (notification.as_ref())
            .is_some_and(|info| matches!(info.subject, NotificationSubject::Reminder));
        let tone = NoticeTone::from_wire(tone);
        let urgency = notification.as_ref().map_or_else(
            || Urgency::of_tone(tone),
            |info| Urgency::from_wire(info.urgency).unwrap_or(Urgency::Routine),
        );
        Self {
            tone,
            urgency,
            title,
            description: bodies.into_iter().find(|body| !body.is_empty()),
            arrived,
            card: !is_reminder,
            notification,
            absorbed: false,
        }
    }

    /// What a card with these `texts` says. Rho's text begins with a line of
    /// the card's subtitle, or of who sent it to whom, by their IDs. The
    /// latter tells a reader nothing: the typed card, `shown`, has the body
    /// alone. So does the former of an answer, the ID of a surface.
    ///
    /// The body for an answer to a question the session asked itself is what
    /// the model reads, JSON: it is the answers, or nothing from a rho that
    /// doesn't say them.
    fn bodies(
        texts: [String; 2],
        shown: Option<&NotificationCard>,
        info: Option<&NotificationInfo>,
    ) -> [String; 2] {
        let answer = info.filter(|info| matches!(info.subject, NotificationSubject::Answer));
        if let Some(info) = answer.filter(|info| is_own_question(info)) {
            // The title is the question of one alone.
            let several = info.answers.len() > 1;
            let answers = info.answers.iter().map(|answer| {
                let reply = escaped(&answer.reply);
                match answer.question.as_ref().filter(|_| several) {
                    Some(question) => format!("**{}**\\\n{reply}", escaped(question)),
                    None => reply,
                }
            });
            return [answers.collect::<Vec<_>>().join("\n\n"), String::new()];
        }
        match shown {
            Some(shown) if answer.is_some() || shown.subtitle.is_none() => {
                [shown.markdown_body(), String::new()]
            }
            _ => texts,
        }
    }

    /// Whether it tells of something that happened, such as the result that
    /// woke the session, as every card of rho's does but its reminder to a
    /// bot that it sent nothing: that comes within a turn, which goes on. A
    /// plain notice, the daemon's or rho-ui's own, doesn't.
    pub fn is_card(&self) -> bool {
        self.card
    }

    /// What the notification card as a whole is about, when rho says.
    fn subject(&self) -> Option<&NotificationSubject> {
        self.notification.as_ref().map(|info| &info.subject)
    }

    /// Whether it says that the session skipped its project's hooks, as
    /// nobody chose to trust them.
    pub fn says_hooks_are_off(&self) -> bool {
        matches!(self.subject(), Some(NotificationSubject::ProjectHooks))
    }

    /// Whether it says how something the bot asked its person ended, which
    /// is part of what they said to each other.
    pub fn ends_bot_approval(&self) -> bool {
        matches!(
            self.subject(),
            Some(NotificationSubject::BotApproval { .. })
        )
    }

    /// Whether it is part of the conversation, not news of something else.
    pub fn is_said(&self) -> bool {
        self.ends_bot_approval() || self.is_answer()
    }

    /// Whether it says what the person answered, such as on a surface.
    pub fn is_answer(&self) -> bool {
        self.answered().is_some()
    }

    /// What the person answered, if it says so. Another session's answer, or
    /// one of nobody knows who, is news.
    pub fn answered(&self) -> Option<AnswerText<'_>> {
        let info = (self.notification.as_ref())
            .filter(|info| matches!(info.subject, NotificationSubject::Answer))?;
        if !info.answers.is_empty() {
            // How it was settled, if not by the person.
            let by_person = info.resolution.is_none();
            return by_person.then_some(AnswerText::Each(&info.answers));
        }
        let text = || self.description().unwrap_or(&self.title);
        (!is_own_question(info)).then(|| AnswerText::Whole(text()))
    }

    /// The session of the work it says was started, and the linked machine
    /// that is on, unless it is on this one's.
    pub fn started_work(&self) -> Option<(SessionId, Option<&DaemonId>)> {
        match self.subject()? {
            NotificationSubject::BotApproval { session, machine } => {
                Some((session.clone()?.into(), machine.as_ref()))
            }
            _ => None,
        }
    }

    /// Whether something else shows it instead: the card of the child it is
    /// about, for a subagent's result, which still opens the turn that reads
    /// it, or the app's own notice that the project's hooks don't run.
    pub fn is_absorbed(&self) -> bool {
        self.absorbed || self.says_hooks_are_off()
    }

    /// How it reads.
    pub fn tone(&self) -> NoticeTone {
        self.tone
    }

    /// What it asks of the reader.
    pub fn urgency(&self) -> Urgency {
        self.urgency
    }

    /// The notification card's id, the same however often rho sends it,
    /// when rho says.
    pub fn id(&self) -> Option<&NotificationId> {
        self.notification.as_ref().map(|info| &info.id)
    }

    /// One per event the notification card tells of, in its order, each
    /// with its subject and its line; none from a rho that doesn't say,
    /// which only titles the card.
    pub fn items(&self) -> &[NotificationItem] {
        self.notification
            .as_ref()
            .map_or(&[][..], |info| info.items.as_slice())
    }

    /// What `item`, one of [`Self::items`], asks of the reader: what rho
    /// says of it, so a card that bundles routine news with a failure
    /// tells them apart. An item from a rho that doesn't say, or that says
    /// a value this client doesn't know, is as urgent as its card, as the
    /// protocol says.
    pub fn item_urgency(&self, item: &NotificationItem) -> Urgency {
        Urgency::from_wire(item.urgency).unwrap_or(self.urgency)
    }

    /// When it happened, as the daemon says. From a daemon that says no
    /// time, when this client saw it arrive live, and none if it was
    /// replayed: now would be when the conversation was read again.
    pub fn arrived(&self) -> Option<DateTime<Utc>> {
        self.arrived
    }

    /// One line.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// More detail, if any, in Markdown: a card's body, such as the whole
    /// result a subagent returned, which can run long.
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }
}

/// Whether an answer's card is to a question the session asked itself: that
/// is finished work, and an answer on a surface is routine.
fn is_own_question(info: &NotificationInfo) -> bool {
    info.urgency == NotificationUrgency::Notable
}

/// `text` as Markdown that shows it as it is.
fn escaped(text: &str) -> String {
    let mut markdown = String::with_capacity(text.len());
    for letter in text.trim().chars() {
        // At the end of a line a backslash breaks it.
        if letter.is_ascii_punctuation() || letter == '\n' {
            markdown.push('\\');
        }
        markdown.push(letter);
    }
    markdown
}

/// A compaction that finished: the model's context before and after it.
/// One that removed nothing has the same size on both sides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Compaction {
    /// The context it compacted.
    pub before: ContextSize,
    /// The context it left.
    pub after: ContextSize,
}

impl Compaction {
    pub(crate) fn from_wire(counts: &rho_protocol::CompactionCounts) -> Self {
        Self {
            before: ContextSize {
                messages: counts.previous_messages,
                tokens: counts.previous_tokens,
            },
            after: ContextSize {
                messages: counts.current_messages,
                tokens: counts.current_tokens,
            },
        }
    }
}

/// The size of the model's context, as rho counts it: messages, and the
/// tokens it estimates locally.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContextSize {
    /// Messages in the context.
    pub messages: u64,
    /// Tokens, as rho estimates them.
    pub tokens: u64,
}

/// One row of the transcript.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// What the user sent.
    User(UserMessage),
    /// The agent's reply.
    Agent(Message),
    /// The agent's visible reasoning.
    Thought(Message),
    /// A tool call.
    Tool(Box<ToolCall>),
    /// A notice from the agent.
    Notice(Notice),
    /// The model's context was compacted: what came before it reaches the
    /// model only as a summary.
    Compaction(Compaction),
    /// A compaction that moves the session onto another model or runtime,
    /// so what came before it reaches the next one only as a summary:
    /// running, done or failed. A model change's handoff opens no turn:
    /// rho runs it between turns, as it applies any settings change.
    Handoff(Handoff),
    /// A surface a `ui` tool call showed, placed after the call. Its
    /// messages wait in [`Session::take_placed_surfaces`]. It draws only
    /// while the [`SurfaceStore`](crate::surface::SurfaceStore) says the
    /// surface is drawn under its call: a later call that shows the
    /// surface again draws it instead, and a deleted surface draws
    /// nowhere.
    Surface(SurfaceRef),
    /// A child a call started, placed after the call: a subagent, or a
    /// session a `sessions` call started, as its
    /// [`rho_protocol::SessionRef::call`] says. Its card shows it.
    Child(ChildCall),
    /// The daemon began a turn of its own, as it does when the session's
    /// background work finishes or a subagent asks its parent to act, to
    /// give the model the result. It opens that turn, as a prompt opens one,
    /// before the turn's first model output. The turn's start marks it, or,
    /// since a replay of saved turns marks no turn starts or ends, the
    /// result's card after the agent's reply does, live or replayed alike:
    /// rho delivers every result as a card.
    Wake(Wake),
}

impl Entry {
    /// When a message or notice arrived, if this client saw it come live
    /// or the daemon said.
    pub fn arrived(&self) -> Option<DateTime<Utc>> {
        match self {
            Self::User(message) => message.arrived,
            Self::Agent(message) | Self::Thought(message) => message.arrived,
            Self::Notice(notice) => notice.arrived,
            Self::Tool(_)
            | Self::Compaction(_)
            | Self::Handoff(_)
            | Self::Surface(_)
            | Self::Child(_)
            | Self::Wake(_) => None,
        }
    }

    /// Whether both are the same message, by the daemon's ID, though it may
    /// have changed.
    fn is_same_message(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::User(a), Self::User(b)) => a.id == b.id,
            (Self::Agent(a), Self::Agent(b)) | (Self::Thought(a), Self::Thought(b)) => a.id == b.id,
            _ => false,
        }
    }

    /// When the turn it opens began, as the daemon says: a prompt's or a
    /// steer's when it arrived, a wake's when the daemon began the turn.
    /// `None` for an entry that opens no turn.
    pub(crate) fn began(&self) -> Option<DateTime<Utc>> {
        match self {
            Self::User(message) => message.arrived,
            Self::Wake(wake) => wake.began,
            _ => None,
        }
    }

    /// When the daemon last sent of the work it shows: a message's latest
    /// text, a call's latest change. `None` for an entry that is no work of
    /// the model's, such as a notice, which may come between turns.
    pub(crate) fn worked_until(&self) -> Option<DateTime<Utc>> {
        match self {
            Self::Agent(message) | Self::Thought(message) => message.updated,
            Self::Tool(tool) => tool.updated,
            _ => None,
        }
    }

    /// Every time of when the daemon sent the entry.
    fn stamps(&self) -> Stamps {
        match self {
            Self::User(message) => Stamps {
                first: message.arrived,
                last: None,
            },
            Self::Agent(message) | Self::Thought(message) => Stamps {
                first: message.arrived,
                last: message.updated,
            },
            Self::Notice(notice) => Stamps::first(notice.arrived),
            Self::Tool(tool) => Stamps {
                first: None,
                last: tool.updated,
            },
            Self::Wake(wake) => Stamps {
                first: wake.began,
                last: None,
            },
            Self::Compaction(_) | Self::Handoff(_) | Self::Surface(_) | Self::Child(_) => {
                Stamps::default()
            }
        }
    }

    fn set_stamps(&mut self, Stamps { first, last }: Stamps) {
        match self {
            Self::User(message) => message.arrived = first,
            Self::Agent(message) | Self::Thought(message) => {
                message.arrived = first;
                message.updated = last;
            }
            Self::Notice(notice) => notice.arrived = first,
            Self::Tool(tool) => tool.updated = last,
            Self::Wake(wake) => wake.began = first,
            Self::Compaction(_) | Self::Handoff(_) | Self::Surface(_) | Self::Child(_) => {}
        }
    }
}

/// When the daemon sent an entry: its first event, and its latest.
#[derive(Clone, Copy, Debug, Default)]
struct Stamps {
    first: Option<DateTime<Utc>>,
    last: Option<DateTime<Utc>>,
}

impl Stamps {
    fn first(first: Option<DateTime<Utc>>) -> Self {
        Self {
            first,
            ..Self::default()
        }
    }

    /// The same entry's stamps, as this client saw it and as a replay has
    /// it: the first this client saw, maybe to the millisecond, and the
    /// later last.
    fn merge(self, replayed: Self) -> Self {
        Self {
            first: self.first.or(replayed.first),
            last: self.last.max(replayed.last),
        }
    }
}

/// Progress on one [`PlanItem`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanStatus {
    /// Not started.
    Pending,
    /// Being worked on.
    InProgress,
    /// Finished.
    Done,
}

/// One line of the agent's checklist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanItem {
    text: String,
    status: PlanStatus,
}

impl PlanItem {
    /// The task.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Its progress.
    pub fn status(&self) -> PlanStatus {
        self.status
    }
}

/// Why a turn asks the provider again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryReason {
    /// The provider limited the rate of requests.
    RateLimit,
    /// A failure that may pass, such as a server error.
    ProviderError,
    /// The provider's response was malformed.
    InvalidResponse,
    /// The request overflowed the model's context.
    ContextOverflow,
    /// One request failed and goes again.
    RequestFailed,
    /// A reason a newer daemon sends.
    Other,
}

/// What holds up a running turn's answer, as the daemon says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delay {
    /// The turn waits for a slot in the daemon's agent budget, before it
    /// starts or, once rho takes slots back, mid-turn.
    Queued,
    /// The turn compacts the context.
    Compacting,
    /// The turn waits to ask the provider again: until `until`, when the
    /// provider said how long to wait.
    Retrying {
        /// Why the request goes again.
        reason: RetryReason,
        /// When it goes, if the provider said: [`TurnInstant::remaining`]
        /// counts down to it, a sleep of this device included, as a
        /// remote daemon's wait goes on through it. A daemon on this
        /// machine sleeps too, so after a sleep its retry may come later
        /// than the countdown says.
        until: Option<TurnInstant>,
    },
}

/// A steer the turn accepted that has not reached the conversation yet;
/// see [`Session::pending_steers`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingSteer {
    id: SteerId,
    prompt: Prompt,
    /// The provider already took it mid-request: it applies at the turn's
    /// next model request, and can't be withdrawn.
    delivered: bool,
}

impl PendingSteer {
    /// Its ID, for [`crate::Daemon::unsteer`].
    pub fn id(&self) -> &SteerId {
        &self.id
    }

    /// What it says, and what it carries.
    pub fn prompt(&self) -> &Prompt {
        &self.prompt
    }

    /// Whether it can still be withdrawn: the provider hasn't taken it.
    pub fn can_withdraw(&self) -> bool {
        !self.delivered
    }
}

/// A message held until the turn that could not take it ends.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Held {
    prompt: Prompt,
    /// The turn that had ended last when it was sent. Once a later one
    /// ended and none runs, it is due.
    after: Option<TurnId>,
}

/// A session's transcript and status.
#[derive(Clone, Debug)]
pub struct Session {
    id: SessionId,
    title: Option<String>,
    /// Appended to or changed in place, so an index names one entry,
    /// except where a discarded response or a cancelled handoff leaves:
    /// see [`Self::take_removed`].
    entries: Vec<Entry>,
    /// The first entry changed by a removal since the last
    /// [`Self::take_removed`].
    removed: Option<usize>,
    /// What the turn under way has shown so far, cleared when it ends.
    turn: LiveTurn,
    /// What the stream showed of the turn's reply, which the turn's answer
    /// completes where its chunks went missing. Not part of `turn`: an
    /// attach's idle state clears that before its catch-up's turn end.
    reply: StreamedReply,
    state: RunState,
    /// See [`Self::cut_short`].
    cut: Option<CutShort>,
    /// See [`Self::never_began`].
    never_began: bool,
    /// What the session saw of how the turn under way opened, or the next.
    start: ending::Start,
    last_turn: ending::LastTurn,
    /// How the turn ended whose opener is in older history not loaded yet.
    older_end: Option<ending::ToldEnd>,
    usage: Option<Usage>,
    options: Option<SessionOptions>,
    /// The agent the session runs as, by id, as the daemon last said.
    agent: Option<String>,
    /// What runs the session, and what it can't do, as the daemon last
    /// said.
    engine: Engine,
    /// What the sessions it starts open with, as the daemon last said.
    started_defaults: Option<StartedSessionDefaults>,
    // NEXT_MAJOR(rho-protocol): the source can arrive with the choice.
    started_source: Option<StartedSessionsSource>,
    /// The options its agent opens it with, as the daemon last said.
    runtime_options: Option<BTreeMap<String, String>>,
    commands: Commands,
    /// The directories the session's tools reach besides its workspace.
    added_dirs: Vec<PathBuf>,
    plan: Vec<PlanItem>,
    /// Open requests, oldest first.
    inputs: Vec<InputRequest>,
    /// Steers waiting to apply, oldest first.
    steers: Vec<PendingSteer>,
    /// Background work, as the daemon last listed it.
    background: Vec<BackgroundWork>,
    /// The session's browser, as its latest `browser` event said; `None`
    /// while its browser tools never ran.
    browser: Option<rho_protocol::SessionBrowser>,
    /// See [`Self::suggestion`].
    suggestion: Option<String>,
    /// See [`Self::queue`].
    queue: MessageQueue,
    /// Whether the session is settled, as its `activity` event last said;
    /// unknown until it says, as from a daemon that doesn't.
    activity: SessionActivity,
    /// Background work seen to end, in the order it first ended. See
    /// [`Self::ended_background`].
    ended_background: Vec<BackgroundWork>,
    /// See [`Self::ended_background_dropped`].
    ended_background_dropped: u64,
    /// Background work seen running before [`Self::reattach`], until the
    /// new attachment catches up.
    remembered_running: Vec<BackgroundWork>,
    /// A message the turn could not take; see [`Self::hold`].
    held: Option<Held>,
    /// Steers a turn dropped when it ended, joined in order; see
    /// [`Self::take_dropped_steers`].
    dropped_steers: Option<Prompt>,
    /// IDs of steers that reached the conversation and that
    /// [`Self::steer_sent`] has not recorded. One sent from here lands in
    /// it when its event beats the daemon's answer to the steer; another
    /// client's steers land in it too, and stay. Emptied when the next
    /// turn starts, by when every answer to this turn's steers is in.
    early_steers: Vec<SteerId>,
    /// IDs of steers the provider took that [`Self::steer_sent`] has not
    /// recorded, as [`Self::early_steers`] holds those that applied.
    early_deliveries: Vec<SteerId>,
    running_turn: Option<TurnId>,
    /// The turn that last ended, so [`Self::turn_began`] can tell an answer
    /// that arrives after its whole turn.
    ended_turn: Option<TurnId>,
    /// The turn whose end the entries show, with any of its answer that
    /// its chunks didn't: a resume after its saved entry may end it again.
    answered: Option<TurnId>,
    /// How far the next turn, or the one under way, has opened.
    opening: TurnOpening,
    /// The directory the session works in, once attached. Diffs name their
    /// files relative to it.
    workspace: Option<PathBuf>,
    /// What it runs without; see [`Self::missing_hooks`].
    missing_hooks: Vec<MissingHook>,
    /// A late attach reply still settles replay, but cannot revive a
    /// subscription the daemon has already ended. Survives draft promotion.
    detached: bool,
    sync: Sync,
    /// The stream the latest attach answered with, once one did.
    stream: Option<StreamId>,
    /// The highest seq applied from that stream: where its events left
    /// off.
    seq: Seq,
    /// Where its events left off in the saved conversation, which a resume
    /// after an entry keeps: see [`Self::reattach`].
    saved: Option<SavedPoint>,
    /// The surfaces placed since [`Self::take_placed_surfaces`], with
    /// their messages.
    placed_surfaces: Vec<PlacedSurface>,
    /// The surfaces shown since a replay cut short by a window: the daemon
    /// sends any other whole with the first call that shows it. `None` after
    /// any other replay.
    shown_since_cut: Option<HashSet<String>>,
    /// The newest saved entry before the ones shown, from a reset that
    /// opened with only the newest: see [`Self::prepend_history`].
    earlier: Option<Earlier>,
    /// The deferred items fetched so far ([`Self::fill_output`]).
    fetched: output::Fetched,
    /// The calls a page of history splits: see [`history::SplitCalls`].
    split: history::SplitCalls,
}

/// What [`Session`] follows of the turn under way, all of which goes when
/// the turn ends.
#[derive(Clone, Debug, Default)]
struct LiveTurn {
    /// How many entries there were when the turn's latest provider request
    /// went: what its response streams comes after them.
    attempt: Option<usize>,
    /// What holds up the turn's answer, if anything does, besides a wait
    /// for a slot.
    delay: Option<Delay>,
    /// The turn waits for a slot, as the job's state says: apart from
    /// [`Self::delay`], which compaction and retries set and clear as they
    /// go.
    queued: bool,
    /// The turn is a `/compact` or `/handoff` command's, whose reply only
    /// says again what its compaction did, which [`Entry::Compaction`] or
    /// [`Entry::Handoff`] shows.
    compacts: bool,
}

/// What [`Session::note_ended`] does with a piece of ended work already
/// known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Known {
    /// Takes the new outcome: the daemon's list of ended work says best.
    Replace,
    /// Keeps the outcome first seen.
    Keep,
}

/// What arrived for a session before its attach answered.
#[derive(Clone, Debug, Default)]
struct Early {
    /// The settings the latest change was answered with. The attach's
    /// answer may hold those from before it.
    options: Option<SessionOptions>,
    events: Vec<SessionUpdate>,
}

/// How far the session's attachment has come.
#[derive(Clone, Debug)]
enum Sync {
    /// The attach has not answered. What arrives is kept until it does.
    Attaching(Early),
    /// The attach answered, and this many events of its replay are still
    /// to come.
    Replaying(u64),
    /// Every event is something happening now.
    Live,
    /// A page of older history, reduced on its own: every event is
    /// replayed, and it never catches up.
    Older,
}

/// The time `at`, in Unix milliseconds, as rho stamps events.
fn unix_millis(at: u64) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_millis(i64::try_from(at).ok()?)
}

/// Where `update`'s call moved a file, from the workspace, if it says it did
/// that alone: a call that only moves files names each one's old path, then
/// its new one. A replay can send the call's card later, without them.
fn moved_to(update: &ToolCallUpdate, workspace: Option<&Path>) -> Option<String> {
    match (update.kind, update.locations.as_deref()) {
        (Some(rho_protocol::ToolKind::Move), Some([_, to])) => {
            let to = tool_diff::shown_path(&to.path, workspace);
            Some(to.to_string_lossy().into_owned())
        }
        _ => None,
    }
}

impl Session {
    /// An empty session for `id`, holding its events until
    /// [`Self::attached`]. Create it before attaching, so the replay has
    /// somewhere to go.
    pub fn new(id: SessionId) -> Self {
        Self {
            id,
            title: None,
            entries: Vec::new(),
            removed: None,
            turn: LiveTurn::default(),
            reply: StreamedReply::default(),
            state: RunState::Idle,
            cut: None,
            never_began: false,
            start: ending::Start::Unseen,
            last_turn: ending::LastTurn::Unknown,
            older_end: None,
            usage: None,
            options: None,
            agent: None,
            engine: Engine::default(),
            started_defaults: None,
            started_source: None,
            runtime_options: None,
            commands: Commands::default(),
            added_dirs: Vec::new(),
            plan: Vec::new(),
            inputs: Vec::new(),
            steers: Vec::new(),
            background: Vec::new(),
            browser: None,
            suggestion: None,
            queue: MessageQueue::default(),
            activity: SessionActivity::Unknown,
            ended_background: Vec::new(),
            ended_background_dropped: 0,
            remembered_running: Vec::new(),
            held: None,
            dropped_steers: None,
            early_steers: Vec::new(),
            early_deliveries: Vec::new(),
            running_turn: None,
            ended_turn: None,
            answered: None,
            opening: TurnOpening::Opened,
            workspace: None,
            missing_hooks: Vec::new(),
            detached: false,
            sync: Sync::Attaching(Early::default()),
            stream: None,
            seq: Seq(0),
            saved: None,
            placed_surfaces: Vec::new(),
            shown_since_cut: None,
            fetched: output::Fetched::new(),
            split: history::SplitCalls::default(),
            earlier: None,
        }
    }

    /// The session `rho/session/new` opened, with the settings it answered
    /// with, so they show before the session's attachment answers. Like
    /// [`Self::new`], it holds its events until [`Self::attached`].
    pub fn from_setup(setup: SessionSetup) -> Self {
        let mut session = Self::new(setup.id);
        session.apply_options(setup.options);
        session.agent = setup.agent;
        session
    }

    /// Records the attach response, then applies the settings and events held
    /// for it. The transcript may have grown. Nothing in it changed before this,
    /// unless the daemon replays the whole conversation, or what came after
    /// a saved entry, to a session that was attached before
    /// ([`Continuity::Replaced`]).
    pub fn attached(&mut self, attached: Attached) -> Continuity {
        let answer = *attached.answer;
        let followed = self.stream.is_some();
        self.shown_since_cut = None;
        let rewind = match answer.start() {
            ReplayStart::Tail => None,
            ReplayStart::AfterEntry(entry) => Some(self.saved_through(entry)),
            ReplayStart::Reset { earlier } => {
                self.earlier = earlier.cloned().map(Earlier::new);
                self.shown_since_cut = self.earlier.is_some().then(HashSet::new);
                Some(Mark::start())
            }
        };
        // An observe says it only from a daemon that tells who watches, and
        // of a session at work: its hooks report has the last word.
        if !attached.observed || !answer.missing.is_empty() {
            self.missing_hooks = answer.missing;
        }
        let response = answer.response;
        // A new stream is a new daemon, or the session reloaded: a turn
        // that was under way lost the steers it had not read, and what it
        // had of those the daemon keeps is told anew.
        let was = self.stream.as_ref();
        if was.is_some_and(|was| *was != response.stream) {
            self.drop_steers();
            self.early_steers.clear();
            self.early_deliveries.clear();
        }
        self.queue = answer.queue.map_or_default(MessageQueue::from_wire);
        self.settle_queue();
        let continuity = match rewind {
            None => Continuity::Kept,
            Some(mark) => {
                let kept = mark.entries;
                let shown = self.rewind_to(mark);
                if followed {
                    Continuity::Replaced { shown, kept }
                } else {
                    Continuity::Kept
                }
            }
        };
        self.stream = Some(response.stream);
        self.workspace = Some(response.workspace);
        if response.title.is_some() {
            self.title = response.title;
        }
        self.apply_options(response.options);
        // The replay ends with the session's activity, from a daemon that
        // reports it.
        self.activity = SessionActivity::Unknown;
        // The attach's state is no turn starting or ending: the replay
        // after it marks its own, from the conversation's beginning or from
        // where the session left off.
        self.running_turn = response.turn.as_ref().map(TurnId::from_wire);
        self.settle(response.state);
        for request in response.inputs {
            self.open_input(InputRequest::from_wire(request));
        }
        if let Some(ended) = attached.ended {
            self.keep_ended(ended);
        }
        self.set_background(response.background, None);
        let replay = match response.replay_events {
            0 => Sync::Live,
            events => Sync::Replaying(events),
        };
        let caught_up = matches!(replay, Sync::Live);
        let held = std::mem::replace(&mut self.sync, replay);
        // The events held so far all came after the response.
        if caught_up {
            self.settle_remembered();
        }
        if let Sync::Attaching(early) = held {
            if early.options.is_some() {
                self.options = early.options;
            }
            for update in early.events {
                self.apply_event(update);
            }
        }
        continuity
    }

    /// Holds the session's events again until the next
    /// [`Self::attached`], once the daemon stopped sending them: it fell
    /// behind, or the connection that followed it ended. Returns where
    /// they left off, for that attach ([`crate::Daemon::attach`]): in the
    /// stream, and in the saved conversation, which outlasts the stream.
    /// `None` before any arrived, which replays the whole conversation.
    /// Pass the store the view will keep, or `None` if it will start over.
    pub fn reattach(&mut self, retained: Option<&SurfaceStore>) -> Option<Cursor> {
        self.detached = false;
        // Work seen running that the daemon no longer lists once the new
        // attachment caught up ended while nothing followed it.
        let running = self
            .background
            .iter()
            .filter(|work| work.status() == BackgroundStatus::Running)
            .cloned();
        self.remembered_running.extend(running);
        // What an attach that never answered held is replayed anew.
        self.sync = Sync::Attaching(Early::default());
        self.cursor(retained)
    }

    /// Where the session's events left off: the highest seq applied from
    /// the stream of its latest attach, once above 0, which the protocol
    /// says is always one to resume from, and the last saved entry it
    /// marked.
    fn cursor(&self, retained: Option<&SurfaceStore>) -> Option<Cursor> {
        let seq = self
            .stream
            .clone()
            .filter(|_| self.seq > Seq(0))
            .map(|stream| rho_protocol::Cursor {
                stream,
                seq: self.seq,
            });
        let entry = self.saved.as_ref().map(|saved| saved.entry.clone());
        (seq.is_some() || entry.is_some()).then(|| Cursor {
            seq,
            entry,
            known_surfaces: retained
                .into_iter()
                .flat_map(SurfaceStore::retained)
                .map(str::to_owned)
                .collect(),
        })
    }

    /// Where the session stood just before the first event that marked
    /// `entry`, which the daemon resumes after. The session sent it as the
    /// last it saw ([`Self::cursor`]) and holds events from the attach on,
    /// so it is always that one. Were it not, the replay holds only what
    /// followed the entry, and the session shows that alone until it is
    /// followed again.
    fn saved_through(&self, entry: &EntryId) -> Mark {
        match &self.saved {
            Some(saved) if saved.entry == *entry => saved.mark.clone(),
            other => {
                debug_assert!(
                    false,
                    "resumed after {entry}, which the session didn't send: {other:?}"
                );
                Mark::start()
            }
        }
    }

    /// Where the session's conversation stands now.
    fn mark(&self) -> Mark {
        Mark {
            entries: self.entries.len(),
            turn: self.turn.clone(),
            reply: self.reply.clone(),
            opening: self.opening.clone(),
            plan: self.plan.clone(),
            answered: self.answered.clone(),
            start: self.start.clone(),
        }
    }

    /// Takes the session's conversation back to `mark`, for a replay of
    /// what came after it, and returns the entries it had; what only this
    /// client knows, such as a held message or work seen ending, stays.
    /// The replay starts with the state a replay starts with, such as the
    /// questions open now, the browser and the suggested message.
    fn rewind_to(&mut self, mark: Mark) -> Vec<Entry> {
        let Mark {
            entries: kept,
            turn,
            reply,
            opening,
            plan,
            answered,
            start,
        } = mark;
        let shown = std::mem::take(&mut self.entries);
        self.entries = shown[..kept.min(shown.len())].to_vec();
        if kept < shown.len() {
            self.mark_removed(kept);
        }
        self.turn = turn;
        self.reply = reply;
        self.opening = opening;
        self.plan = plan;
        self.answered = answered;
        self.start = start;
        if kept == 0 {
            self.split = history::SplitCalls::default();
            // Until the replay ends a turn: the conversation may have moved
            // to before the one that failed.
            self.last_turn = ending::LastTurn::Nothing;
            self.older_end = None;
        }
        self.inputs.clear();
        // A view draws placements only once caught up: those the entries
        // kept show are still to draw, as the replay won't place them.
        let entries = &self.entries;
        self.placed_surfaces.retain(|placed| {
            entries.iter().any(
                |entry| matches!(entry, Entry::Surface(shown) if shown.call == placed.shown.call),
            )
        });
        self.browser = None;
        self.suggestion = None;
        // Both a reset and a resume after a saved entry omit a lost source.
        self.started_source = None;
        self.seq = Seq(0);
        // The replay marks its entries again.
        self.saved = None;
        shown
    }

    /// Gives the entries a replay rebuilt the times their twins in `shown`,
    /// the entries it replaced ([`Continuity::Replaced`]), had, and returns
    /// the first that differs from its twin, times aside: so only what
    /// changed is new. A twin
    /// that has no time, as from an older daemon, which sends none, leaves
    /// the replay's; one that has, which this client may have seen arrive
    /// to the millisecond, is kept, but for when the entry last changed,
    /// the later of the two. The first that differs keeps its twin's time
    /// too if it is the same message, such as a reply that went on
    /// streaming. What else a replay leaves out, whether a message was a
    /// steer and when a turn ended, each user message keeps wherever
    /// the replay has it. Call it once the replay caught up.
    pub fn keep_arrivals(&mut self, shown: &[Entry]) -> usize {
        self.keep_unreplayed(shown);
        for (at, (entry, was)) in self.entries.iter_mut().zip(shown).enumerate() {
            let replayed = entry.stamps();
            entry.set_stamps(was.stamps());
            if let (Entry::Wake(wake), Entry::Wake(was)) = (&mut *entry, was) {
                wake.end = was.end.clone().or(wake.end.take());
            }
            let same = entry == was;
            if same || entry.is_same_message(was) {
                entry.set_stamps(was.stamps().merge(replayed));
            } else {
                entry.set_stamps(replayed);
            }
            if !same {
                return at;
            }
        }
        shown.len().min(self.entries.len())
    }

    /// Gives each user message what its twin in `shown` had that a replay
    /// doesn't say, by its ID: the replay may start later, or read older
    /// history that `shown` had loaded.
    fn keep_unreplayed(&mut self, shown: &[Entry]) {
        let known: HashMap<&str, &UserMessage> = (shown.iter())
            .filter_map(|entry| match entry {
                Entry::User(was) if was.steer || was.end.is_some() => Some((&*was.id, was)),
                _ => None,
            })
            .collect();
        for entry in &mut self.entries {
            if let Entry::User(message) = entry {
                if let Some(was) = known.get(&*message.id) {
                    message.steer |= was.steer;
                    message.end = was.end.clone().or(message.end.take());
                }
            }
        }
    }

    /// Replaces the settings after [`crate::Daemon::set_option`].
    pub fn set_options(&mut self, options: SessionOptions) {
        if let Sync::Attaching(early) = &mut self.sync {
            early.options = Some(options.clone());
        }
        self.options = Some(options);
    }

    /// Sets the title, such as one from [`crate::SessionSummary::title`].
    pub fn set_title(&mut self, title: Option<String>) {
        self.title = title;
    }

    /// Sets the agent the session runs as, such as one from
    /// [`crate::SessionSummary::agent`], until the daemon says it.
    pub fn set_agent(&mut self, agent: Option<String>) {
        self.agent = agent;
    }

    /// Marks a prompt that the daemon refused before its turn began. Only
    /// for a session at rest: a refusal says nothing about a turn another
    /// client has under way.
    pub fn fail(&mut self, error: String) {
        self.cut = Some(CutShort::Failed {
            reason: Some(error.clone()),
        });
        self.state = RunState::Failed(error);
        self.never_began = true;
        self.prompt_returned();
    }

    /// Whether the failure the session rests on is of a prompt that no turn
    /// began for, so that no entry tells of it.
    pub fn never_began(&self) -> bool {
        self.never_began
    }

    /// Turn to bind a prepared steer to, when the daemon has identified it.
    pub fn running_turn(&self) -> Option<&TurnId> {
        self.running_turn.as_ref().filter(|_| self.state.is_busy())
    }

    /// Records that the daemon took a prompt and began `turn`. The turn's
    /// own events arrive on another path, before or after this: if none
    /// has yet, the session is running from now. Nothing changes if the
    /// turn already ended. `sent_after` is [`Self::ended_turn`] as it was
    /// when the prompt was sent: if one ended since, a late answer's turn
    /// may have ended before it, so the events alone say what runs.
    pub fn turn_began(&mut self, turn: &TurnId, sent_after: Option<&TurnId>) {
        let ended = self.ended_turn.as_ref();
        if ended == sent_after && ended != Some(turn) && !self.state.is_busy() {
            self.running_turn = Some(turn.clone());
            self.state = RunState::Running;
        }
    }

    /// The ID rho knows this session by.
    pub fn id(&self) -> &SessionId {
        &self.id
    }

    /// Ends attachment-bound operations without changing the saved replay.
    /// Only a new follow can make the workspace current again.
    pub fn detached(&mut self) {
        self.detached = true;
    }

    /// The workspace as sent by the daemon for the current, caught-up attachment.
    pub fn attached_workspace(&self) -> Option<&Path> {
        self.workspace
            .as_deref()
            .filter(|_| !self.detached && !self.is_replaying())
    }

    /// The hooks the session, or one it started, runs without because
    /// something in a hooks file is wrong, as its attach or its latest
    /// hooks report said; none from a daemon older than the list.
    pub fn missing_hooks(&self) -> &[MissingHook] {
        &self.missing_hooks
    }

    /// Takes the [`Self::missing_hooks`] of a hooks report read since.
    pub fn set_missing_hooks(&mut self, missing: Vec<MissingHook>) {
        self.missing_hooks = missing;
    }

    /// rho's title for the session, once it has one.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Transcript rows in the order they first appeared.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The entry that shows the message at `at`, as a search found it;
    /// `None` while the session hasn't shown it, as before its replay
    /// reaches it.
    pub fn entry_at(&self, at: &Location) -> Option<usize> {
        self.entries.iter().position(|entry| match (entry, at) {
            (Entry::User(message), Location::Message(id)) => message.id() == id,
            (Entry::Agent(message) | Entry::Thought(message), Location::Message(id)) => {
                message.id() == id
            }
            (Entry::Tool(call), Location::ToolCall(id)) => call.id() == id,
            _ => false,
        })
    }

    /// Whether rho is working.
    pub fn state(&self) -> &RunState {
        &self.state
    }

    /// Why the turn that last ended was cut short, if it was: it tells a
    /// refusal or a limit from an error, which [`RunState::Failed`] doesn't.
    pub fn cut_short(&self) -> Option<&CutShort> {
        self.cut.as_ref()
    }

    /// Whether the attach that follows the session has yet to answer.
    pub fn is_attaching(&self) -> bool {
        matches!(self.sync, Sync::Attaching(_))
    }

    /// Whether the attachment is still catching up: its response or part of
    /// its replay has yet to arrive. State changes until then are history,
    /// not something happening now.
    pub fn is_replaying(&self) -> bool {
        !matches!(self.sync, Sync::Live)
    }

    /// Context fill and spend, once reported.
    pub fn usage(&self) -> Option<&Usage> {
        self.usage.as_ref()
    }

    /// Settings the user can change, such as mode and model, once known.
    pub fn options(&self) -> Option<&SessionOptions> {
        self.options.as_ref()
    }

    /// The id of the agent the session runs as, such as `worker`, or
    /// `default` for the default agent. A session opened as a named agent,
    /// as [`crate::Daemon::new_lead`] opens one, knows it from the start,
    /// and a saved one knows what [`Self::set_agent`] said. The daemon says
    /// it at the start of every replay, and again when an `/agent:` first
    /// prompt changes it; a daemon older than rho-protocol 1.4 never does.
    pub fn agent(&self) -> Option<&str> {
        self.agent.as_deref()
    }

    /// What runs the session, and what it can't do and why. The daemon
    /// says it at the start of every replay; one before rho 3.10 never
    /// does, and runs every session on rho's loop, which can do anything.
    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// What a person chose for the sessions this one starts through session
    /// control, which [`crate::Daemon::set_started_session_default`]
    /// changes. The daemon says it in every replay, after the agent, and
    /// again whenever it changes; `None` until it has.
    pub fn started_session_defaults(&self) -> Option<&StartedSessionDefaults> {
        self.started_defaults.as_ref()
    }

    /// The source of the choice for child sessions, absent without a
    /// starter on this machine or on daemons without live inheritance.
    pub fn started_sessions_source(&self) -> Option<&StartedSessionsSource> {
        self.started_source.as_ref()
    }

    /// The options the agent of a session on another runtime than rho's
    /// opens it with, such as Devin's `platform`, by id: every one, an
    /// option left out keeping the agent's default. The daemon says them in
    /// every replay, after its engine, and again when
    /// [`crate::Daemon::set_runtime_options`] changes them; `None` until it
    /// has, as for a session on rho's own loop, which has none.
    pub fn runtime_options(&self) -> Option<&BTreeMap<String, String>> {
        self.runtime_options.as_ref()
    }

    /// The auth profile the session's model runs on, once its settings
    /// are known. The session opens whether or not it has credentials; the
    /// daemon's [`crate::Daemon::auths`] says whether it is signed in.
    pub fn auth(&self) -> Option<&str> {
        self.options.as_ref().map(|options| options.model().auth())
    }

    /// Slash commands and skills on offer.
    pub fn commands(&self) -> &[CommandInfo] {
        self.commands.offered()
    }

    /// Whether a prompt runs slash command `name`: the session lists it,
    /// for a person's composer or not.
    pub fn lists_command(&self, name: &str) -> bool {
        self.commands.lists(name)
    }

    /// The slash command prompt `text` runs, named as the session lists it.
    pub fn command_of(&self, text: &str) -> Option<&str> {
        self.commands.command_of(text)
    }

    /// Takes the session's commands as a read of them answered, ahead of
    /// the options event that tells of the change.
    pub fn set_commands(&mut self, commands: Commands) {
        self.commands = commands;
    }

    /// The directories the session's tools reach besides its workspace:
    /// those [`crate::Daemon::new_lead`] opened it with, and those
    /// [`crate::Daemon::add_directory`] added.
    pub fn added_dirs(&self) -> &[PathBuf] {
        &self.added_dirs
    }

    /// The agent's current checklist.
    pub fn plan(&self) -> &[PlanItem] {
        &self.plan
    }

    /// What holds up the running turn's answer, if anything does: first a
    /// wait for a slot, which nothing else goes on through.
    pub fn delay(&self) -> Option<Delay> {
        if self.turn.queued {
            Some(Delay::Queued)
        } else {
            self.turn.delay
        }
    }

    /// The first index whose entry went or changed since the last call,
    /// as when the provider discarded a response it was streaming: a view
    /// drops what it built from there on and builds it again.
    pub fn take_removed(&mut self) -> Option<usize> {
        self.removed.take()
    }

    /// Notes that entry `ix` on went or changed, for [`Self::take_removed`].
    fn mark_removed(&mut self, ix: usize) {
        self.removed = Some(self.removed.map_or(ix, |earlier| earlier.min(ix)));
    }

    /// The surfaces placed since the last call, in order, with the
    /// messages that show them: a view gives each to its
    /// [`SurfaceStore`](crate::surface::SurfaceStore), which then draws
    /// them. Each call's surface is placed once.
    pub fn take_placed_surfaces(&mut self) -> Vec<PlacedSurface> {
        std::mem::take(&mut self.placed_surfaces)
    }

    /// The session's background work: what still runs, and what ended
    /// whose result the model has yet to be given, with how it ended.
    pub fn background(&self) -> &[BackgroundWork] {
        &self.background
    }

    /// The session's browser, as the daemon last said: its state, tabs,
    /// the agent's current tab, and who drives it. `None` for a session
    /// whose browser tools never ran, or a daemon without a browser.
    pub fn browser(&self) -> Option<&rho_protocol::SessionBrowser> {
        self.browser.as_ref()
    }

    /// What rho guesses the person types next, until it withdraws it, as
    /// when a turn starts: a line of plain text, only ever to offer.
    pub fn suggestion(&self) -> Option<&str> {
        self.suggestion.as_deref()
    }

    /// Where the session's newest browser call acted on its page, if rho
    /// says: the panel marks it until the next browser call, as the page
    /// may have changed since.
    pub fn browser_mark(&self) -> Option<BrowserMark<'_>> {
        let (tool, step) = self.entries.iter().rev().find_map(|entry| match entry {
            Entry::Tool(tool) => Some((tool, tool.browser_step()?)),
            _ => None,
        })?;
        // Only a call that runs, or finished well, which rho says by its tab:
        // a failed call's point, or a replayed one's from hours ago, would
        // mark a page it may never have acted on.
        let running = matches!(tool.status(), ToolStatus::Pending | ToolStatus::Running);
        (running || step.tab().is_some()).then_some(())?;
        step.mark(self.browser.as_ref()?)
    }

    /// Whether background work the session waits on runs: some of its
    /// work runs and the daemon doesn't say the session settled, as it
    /// does when all that runs is a service it keeps running, such as a dev
    /// server. From a daemon that doesn't say, all running work counts.
    pub fn waits_on_background(&self) -> bool {
        !self.activity.is_settled()
            && self
                .background
                .iter()
                .any(|work| work.status() == BackgroundStatus::Running)
    }

    /// Background work that ended, with how it ended, in the order it
    /// ended. It starts with what the daemon kept of the session's ended
    /// work when the session attached, from a daemon that keeps it, then
    /// adds what this session sees end. Unlike [`Self::background`], it
    /// keeps work the daemon stopped listing once the model had its result,
    /// so how each piece ended can still be looked up. Work that ended out
    /// of sight is here as [`BackgroundStatus::Ended`]. With an earlier
    /// daemon, work that started and ended before the attach is not here.
    /// A piece stays where it first ended; only the daemon's list of ended
    /// work changes how it ended.
    pub fn ended_background(&self) -> &[BackgroundWork] {
        &self.ended_background
    }

    /// How many older pieces of the session's ended work the daemon no
    /// longer keeps, past its limit, so [`Self::ended_background`] lacks
    /// them; as of the latest attach.
    pub fn ended_background_dropped(&self) -> u64 {
        self.ended_background_dropped
    }

    /// The turn that ended last, as far as this session has heard. Take it
    /// when sending a message, for [`Self::hold`] and [`Self::turn_began`].
    pub fn ended_turn(&self) -> Option<&TurnId> {
        self.ended_turn.as_ref()
    }

    /// Whether a turn runs now, or one ended after `ended`, an earlier
    /// [`Self::ended_turn`].
    pub fn has_turn_since(&self, ended: Option<&TurnId>) -> bool {
        self.state.is_busy() || self.ended_turn.as_ref() != ended
    }

    /// The messages the daemon keeps, for turns of their own or for the turn
    /// under way to read.
    pub fn queue(&self) -> &MessageQueue {
        &self.queue
    }

    /// Whether this session saw the queued message start a turn or reach a
    /// running one. A replay without steer IDs cannot confirm the latter.
    pub fn took_queued(&self, turn: &TurnId) -> bool {
        self.running_turn() == Some(turn)
            || self.ended_turn() == Some(turn)
            || self
                .early_steers
                .iter()
                .chain(&self.early_deliveries)
                .any(|id| id.0 == turn.0)
    }

    /// Drops what the conversation has by now from the queue: the daemon
    /// shows a message that the turn read, as a steer named by the turn that
    /// message would have started, before it says that it left the queue.
    fn settle_queue(&mut self) {
        let names = |ids: &[SteerId], turn: &TurnId| ids.iter().any(|id| id.0 == turn.0);
        let messages = &mut self.queue.messages;
        messages.retain(|message| !names(&self.early_steers, &message.turn));
        for message in messages {
            message.delivered = names(&self.early_deliveries, &message.turn);
        }
    }

    /// Holds `prompt`, a message sent while a turn was under way that the
    /// turn refused, or that a steer can't carry (attachments, for a daemon
    /// that steers with text alone), or that would overtake one already
    /// held. It goes as a prompt once that turn ends; see [`Self::take_due`].
    /// One sent before the daemon answered the prompt before it is held too,
    /// until its sender takes it to send on ([`Self::take_held`]).
    /// `sent_after` is [`Self::ended_turn`] as it was when `prompt` was
    /// sent: the refusing turn is a later one, which may have ended already,
    /// or whose events may not have arrived yet. A second message joins the
    /// first. A daemon that [`crate::DaemonInfo::keeps_queue`] keeps what
    /// waits for the turn itself, in [`Self::queue`].
    pub fn hold(&mut self, prompt: Prompt, sent_after: Option<TurnId>) {
        self.held = Some(match self.held.take() {
            Some(mut held) => {
                held.prompt.append(prompt);
                held
            }
            None => Held {
                prompt,
                after: sent_after,
            },
        });
    }

    /// The held message, if any.
    pub fn held(&self) -> Option<&Prompt> {
        self.held.as_ref().map(|held| &held.prompt)
    }

    /// Takes the held message back, as when the user withdraws it.
    pub fn take_held(&mut self) -> Option<Prompt> {
        self.held.take().map(|held| held.prompt)
    }

    /// Takes the held message once it is due: a turn ended after it was
    /// sent, and none runs.
    pub fn take_due(&mut self) -> Option<Prompt> {
        let due = self
            .held
            .as_ref()
            .is_some_and(|held| !self.state.is_busy() && self.ended_turn != held.after);
        if due {
            self.take_held()
        } else {
            None
        }
    }

    /// What waits on a person in the session, oldest first, but what the
    /// bot asks ([`InputRequest::from_bot`]) last: a turn waits on the
    /// others, and some of them time out.
    pub fn inputs(&self) -> &[InputRequest] {
        &self.inputs
    }

    /// Whether any open request waits on a person
    /// ([`InputRequest::for_person`]), rather than on a session that holds
    /// it.
    pub fn waits_on_person(&self) -> bool {
        self.inputs.iter().any(InputRequest::for_person)
    }

    /// Takes request `id` out, as the UI does once the daemon took its
    /// answer. The daemon's own word that it closed is then a no-op.
    pub fn close_input(&mut self, id: InputId) -> Option<InputRequest> {
        let at = self.inputs.iter().position(|request| request.id() == id)?;
        Some(self.inputs.remove(at))
    }

    /// Adds an open request, replacing one of the same ID: an attach
    /// response and its replay may both carry it.
    fn open_input(&mut self, request: InputRequest) {
        match self.input_mut(request.id()) {
            Some(open) => *open = request,
            None if request.from_bot() => self.inputs.push(request),
            None => {
                let at = self.inputs.iter().position(InputRequest::from_bot);
                self.inputs.insert(at.unwrap_or(self.inputs.len()), request);
            }
        }
    }

    /// Open request `id`, if it is open.
    fn input_mut(&mut self, id: InputId) -> Option<&mut InputRequest> {
        self.inputs.iter_mut().find(|open| open.id() == id)
    }

    /// Records a steer the running turn accepted, as `id`. It shows in
    /// [`Self::pending_steers`] until it reaches the conversation.
    pub fn steer_sent(&mut self, id: SteerId, steer: Prompt) {
        if let Some(at) = self.early_steers.iter().position(|early| *early == id) {
            self.early_steers.swap_remove(at);
        } else if self.state.is_busy() {
            let delivered = self.early_deliveries.contains(&id);
            self.steers.push(PendingSteer {
                id,
                prompt: steer,
                delivered,
            });
        } else {
            // The turn ended before this answer arrived, and with it the
            // steer the model never read.
            self.drop_steer(steer);
        }
    }

    /// Steers the turn accepted that the model has not read yet, oldest
    /// first.
    pub fn pending_steers(&self) -> impl Iterator<Item = &PendingSteer> {
        self.steers.iter()
    }

    /// The provider took steer `id`: it can no longer be withdrawn. It
    /// changes no entry, so it returns `None` for [`Self::apply_change`].
    fn steer_delivered(&mut self, id: &rho_protocol::SteerId) -> Option<usize> {
        let id = SteerId(id.as_str().to_owned());
        if let Some(steer) = self.steers.iter_mut().find(|steer| steer.id == id) {
            steer.delivered = true;
        } else {
            self.early_deliveries.push(id);
            self.settle_queue();
        }
        None
    }

    /// Steer `id` reached the conversation.
    fn steer_applied(&mut self, id: SteerId) {
        if self.withdraw_steer(&id).is_none() {
            self.early_steers.push(id);
            self.settle_queue();
        }
    }

    /// Forgets pending steer `id`, once the daemon withdrew it, and returns
    /// its text and attachments.
    pub fn withdraw_steer(&mut self, id: &SteerId) -> Option<Prompt> {
        let at = self.steers.iter().position(|steer| steer.id == *id)?;
        Some(self.steers.remove(at).prompt)
    }

    /// Steers a turn dropped because it ended before reading them, joined
    /// as one message, so the UI can hand them back. Each is returned once.
    pub fn take_dropped_steers(&mut self) -> Option<Prompt> {
        self.dropped_steers.take()
    }

    /// Drops every pending steer, as a turn that ended unread does.
    fn drop_steers(&mut self) {
        for pending in std::mem::take(&mut self.steers) {
            self.drop_steer(pending.prompt);
        }
    }

    /// Keeps `steer`, which its turn dropped, for
    /// [`Self::take_dropped_steers`].
    fn drop_steer(&mut self, steer: Prompt) {
        self.dropped_steers
            .get_or_insert_with(Prompt::default)
            .append(steer);
    }

    /// Applies one event from [`crate::DaemonEvent::Update`]. Returns the
    /// index of the entry it added or changed, so a view can redraw just
    /// that row. Before [`Self::attached`] it keeps the event and returns
    /// `None`.
    pub fn apply(&mut self, update: SessionUpdate) -> Option<usize> {
        match &mut self.sync {
            Sync::Attaching(early) => {
                early.events.push(update);
                None
            }
            Sync::Replaying(_) | Sync::Live | Sync::Older => self.apply_event(update),
        }
    }

    fn apply_event(&mut self, update: SessionUpdate) -> Option<usize> {
        let SessionUpdate {
            seq,
            event,
            at,
            notification,
            after_entry,
            about,
            origin,
        } = update;
        self.seq = self.seq.max(seq);
        // The entries so far show the saved conversation through it, but
        // for a turn end's answer, which the saved conversation holds and
        // the turn end shows. rho marks an entry again after a save that
        // saved no row, as a `/compact` turn's: a resume after it starts
        // at the first mark.
        let marks = after_entry.filter(|entry| {
            self.saved
                .as_ref()
                .is_none_or(|saved| saved.entry != *entry)
        });
        let ends_turn = matches!(event, SessionEvent::TurnEnded { .. });
        let (before, after) = match marks {
            Some(entry) if ends_turn => (None, Some(entry)),
            entry => (entry, None),
        };
        if let Some(entry) = before {
            self.saved = Some(SavedPoint {
                entry,
                mark: self.mark(),
            });
        }
        // When the entry it makes happened, for the transcript to show: as
        // the daemon says, live or replayed. A daemon that says no time
        // leaves now, if it came live, and none for one from a replay, or
        // from the events a reattach caught up on: now would be when the
        // conversation was read again, not when it happened.
        let arrival = match self.sync {
            Sync::Live => Arrival::Live(at.unwrap_or_else(now)),
            Sync::Attaching(_) | Sync::Replaying(_) | Sync::Older => Arrival::Replayed(at),
        };
        let mut caught_up = false;
        if let Sync::Replaying(left) = &mut self.sync {
            *left -= 1;
            if *left == 0 {
                self.sync = Sync::Live;
                caught_up = true;
            }
        }
        let shown = self.entries.len();
        let changed = self.apply_change(event, arrival, notification, origin, about);
        if let Some(entry) = after {
            self.saved = Some(SavedPoint {
                entry,
                mark: self.mark(),
            });
        } else if ends_turn {
            self.include_turn_end(shown);
        }
        if caught_up {
            self.settle_remembered();
            self.start.caught_up(&self.state);
        }
        changed
    }

    /// Moves the saved point past the turn end just applied, when no entry
    /// came between them: rho saves a turn, then may say what changed, as
    /// the background list, before the turn end. The stamp lands on the
    /// first of those, yet the turn's answer is in the saved entry, and a
    /// resume sends those changes again. `shown` is how many entries
    /// there were before the turn end.
    fn include_turn_end(&mut self, shown: usize) {
        let mark = self.mark();
        if let Some(saved) = self
            .saved
            .as_mut()
            .filter(|saved| saved.mark.entries == shown)
        {
            saved.mark = mark;
        }
    }

    /// Takes in what the daemon kept of the session's ended work, in the
    /// order it ended. The daemon knows best how each piece ended: its
    /// outcome replaces one already known, such as one that ended out of
    /// this client's sight, or the first run of a workflow resumed under
    /// the same ID. A piece whose result the model has yet to be given is
    /// in the attach's list too. A status a newer daemon sends ended all
    /// the same.
    fn keep_ended(&mut self, ended: SessionBackgroundEndedResponse) {
        self.ended_background_dropped = ended.dropped;
        for work in ended.work {
            let mut item = BackgroundWork::from_wire(work.work);
            item.ended_at = work
                .ended_at
                .and_then(|at| DateTime::from_timestamp(i64::try_from(at).ok()?, 0));
            item.process_title = work.process_title;
            let work = item;
            let work = if work.status() == BackgroundStatus::Running {
                work.ended_unseen()
            } else {
                work
            };
            self.note_ended(work, Known::Replace);
        }
    }

    /// Adds `work`, which ended, to [`Self::ended_background`]; for a piece
    /// already there, does as `known` says. A kind this client doesn't know
    /// equals nothing, so it is left out: it would be added again each time.
    fn note_ended(&mut self, work: BackgroundWork, known: Known) {
        if work.kind() == BackgroundKind::Other {
            return;
        }
        let seen = self
            .ended_background
            .iter_mut()
            .find(|seen| seen.id() == work.id());
        match (seen, known) {
            (Some(seen), Known::Replace) => *seen = work,
            (Some(_), Known::Keep) => {}
            (None, _) => self.ended_background.push(work),
        }
    }

    /// Settles the background work seen running before
    /// [`Self::reattach`], once the new attachment caught up: what the
    /// daemon no longer lists, and the replay did not show end, ended
    /// unseen.
    fn settle_remembered(&mut self) {
        for work in std::mem::take(&mut self.remembered_running) {
            self.lose(&work);
        }
    }

    /// Adds `work`, seen running and no longer listed, to the ended work as
    /// [`BackgroundStatus::Ended`], unless how it ended is known.
    fn lose(&mut self, work: &BackgroundWork) {
        let known = self
            .background
            .iter()
            .chain(&self.ended_background)
            .any(|seen| seen.id() == work.id());
        if !known {
            self.ended_background.push(work.ended_unseen());
        }
    }

    /// [`Self::apply_event`] once the attachment's place in the replay is
    /// counted, with how it arrived and what the daemon sent beside it:
    /// what a notification card is about, and who wrote a user message the
    /// person did not.
    fn apply_change(
        &mut self,
        event: SessionEvent,
        arrival: Arrival,
        notification: Option<Box<NotificationInfo>>,
        origin: Option<Origin>,
        about: Option<Box<crate::chat::PromptAbout>>,
    ) -> Option<usize> {
        let arrived = arrival.time();
        self.open_turn(&event, arrived);
        let missing = self.reply.observe(&event);
        if matches!(self.turn.delay, Some(Delay::Retrying { .. })) && ends_retry(&event) {
            self.turn.delay = None;
        }
        match event {
            SessionEvent::UserMessage {
                message,
                content,
                steer,
            } => {
                let is_steer = steer.is_some();
                if let Some(steer) = steer {
                    self.steer_applied(SteerId(steer.as_str().to_owned()));
                }
                let mut prompt = Prompt::from_wire(&content);
                prompt.about = about;
                Some(self.put_user(UserMessage {
                    id: message.as_str().to_owned(),
                    prompt,
                    steer: is_steer,
                    arrived,
                    origin,
                    end: None,
                }))
            }
            SessionEvent::AgentMessageChunk { .. } if self.turn.compacts => None,
            SessionEvent::AgentMessageChunk { message, text } => {
                Some(self.append_message(message.as_str(), &text, Entry::Agent, arrived))
            }
            SessionEvent::ThoughtChunk { message, text } => {
                Some(self.append_message(message.as_str(), &text, Entry::Thought, arrived))
            }
            SessionEvent::ToolCall(update) => Some(self.update_tool(*update, arrived)),
            SessionEvent::Notice { text } => Some(self.push_notice(Notice::text(&text, arrived))),
            SessionEvent::Card {
                title,
                markdown,
                plain,
                tone,
                display,
            } => {
                let (texts, shown) = ([markdown, plain], display.as_deref());
                let mut card = Notice::card(title, texts, shown, tone, notification, arrived);
                // rho gives a card the same id wherever it sends it again,
                // as a catch-up after a reattach may.
                if self.has_card(&card) {
                    return None;
                }
                // A result delivered after the agent answered starts model
                // work of its own: the next turn, or the rest of this one
                // once the model reads it, which a replay can't tell apart.
                if card.card && (self.answered() || self.is_between_told_turns()) {
                    self.unopen(arrived);
                }
                // Joined to its child's card, it changes that card.
                let joined = self.absorb_result(&mut card);
                let pushed = self.push_notice(card);
                Some(joined.unwrap_or(pushed))
            }
            SessionEvent::State { state, turn } => {
                self.change_state(state, turn.as_ref());
                None
            }
            SessionEvent::TurnEnded { turn, outcome } => {
                self.end_turn(&turn, outcome, missing, arrival.live())
            }
            event @ SessionEvent::PastTurnEnd { .. } => self.close_told(event, arrived),
            event @ (SessionEvent::Plan { .. }
            | SessionEvent::OptionsChanged { .. }
            | SessionEvent::TitleChanged { .. }
            | SessionEvent::Agent { .. }
            | SessionEvent::Activity { .. }
            | SessionEvent::StartedSessionDefaults(_)
            | SessionEvent::StartedSessionsSource(_)
            | SessionEvent::Engine { .. }
            | SessionEvent::RuntimeOptions { .. }
            | SessionEvent::Browser { .. }
            | SessionEvent::Suggestion { .. }
            | SessionEvent::Queue(_)
            | SessionEvent::Usage { .. }) => {
                self.track_settings(event);
                None
            }
            event @ (SessionEvent::InputRequested { .. }
            | SessionEvent::InputResolved { .. }
            | SessionEvent::InputHeld { .. }
            | SessionEvent::InputHolderChanged { .. }
            | SessionEvent::InputTimeoutStarted { .. }) => self.track_input(event, arrived),
            SessionEvent::Background { work } => {
                self.set_background(work, arrived);
                None
            }
            SessionEvent::SteeringDelivered { id } => self.steer_delivered(&id),
            SessionEvent::Compaction { id, status } => self.track_compaction(&id, &status),
            event @ SessionEvent::Handoff { .. } => self.track_handoff(event, arrival),
            event @ (SessionEvent::ProviderRequest
            | SessionEvent::ResponseDiscarded
            | SessionEvent::ProviderRetry { .. }) => {
                self.track_provider(&event, arrival);
                None
            }
            // Cache warming, and what a newer daemon adds, is not shown.
            _ => None,
        }
    }

    /// Keeps what the session says of itself beside its transcript: its
    /// plan, options, title, agent, activity, the choice for the sessions
    /// it starts, what runs it and its agent's options, its browser, the
    /// message it suggests, the messages that wait, and its usage.
    fn track_settings(&mut self, event: SessionEvent) {
        match event {
            SessionEvent::Plan { entries } => {
                self.plan = entries.into_iter().map(plan_item).collect();
            }
            SessionEvent::OptionsChanged { options } => self.apply_options(*options),
            SessionEvent::TitleChanged { title } => self.title = Some(title),
            SessionEvent::Agent { id } => self.agent = Some(id),
            SessionEvent::Activity { state } => self.activity = state,
            SessionEvent::Suggestion { text } => self.suggestion = text,
            SessionEvent::Queue(queue) => {
                self.queue = MessageQueue::from_wire(*queue);
                self.settle_queue();
            }
            SessionEvent::StartedSessionsSource(source) => {
                self.started_source = source.session.map(|session| StartedSessionsSource {
                    session: session.into(),
                    overridden: source.overridden,
                });
            }
            SessionEvent::StartedSessionDefaults(defaults) => {
                self.started_defaults = Some(StartedSessionDefaults::from_wire(&defaults));
            }
            SessionEvent::Engine {
                engine,
                capabilities,
            } => self.engine = Engine::from_wire(engine, &capabilities),
            SessionEvent::RuntimeOptions { options } => self.runtime_options = Some(options),
            SessionEvent::Browser { browser } => self.browser = Some(*browser),
            SessionEvent::Usage {
                used_tokens,
                window_tokens,
                cost_usd_micros,
            } => {
                self.usage = Some(Usage {
                    used: used_tokens,
                    size: window_tokens,
                    cost_usd: cost_usd_micros.map(usd),
                });
            }
            _ => {}
        }
    }

    /// Follows the turn's requests to the provider: where each response
    /// begins, a response the provider discarded, and a retry that holds
    /// the turn up. A replayed retry holds the turn up too, unless a later
    /// event of the replay ends it; its wait runs from when it was sent.
    fn track_provider(&mut self, event: &SessionEvent, sent: Arrival) {
        match *event {
            SessionEvent::ProviderRequest => self.turn.attempt = Some(self.entries.len()),
            SessionEvent::ResponseDiscarded => self.discard_attempt(),
            SessionEvent::ProviderRetry {
                reason,
                retry_after_ms,
            } => {
                let until = retry_after_ms.and_then(|ms| retry_at(sent, ms));
                self.turn.delay = Some(Delay::Retrying {
                    reason: retry_reason(reason),
                    until,
                });
            }
            _ => {}
        }
    }

    /// Follows compaction `id`: it holds the turn up from its start to its
    /// end, and one that finished is an entry, whose index this returns. A
    /// `/compact` or `/handoff` turn's reply only says again what it did,
    /// so is left out.
    /// A handoff's end ends its entry instead, whatever the end.
    fn track_compaction(&mut self, id: &CompactionId, status: &CompactionStatus) -> Option<usize> {
        self.turn.delay = None;
        if let CompactionStatus::Started { trigger } = status {
            self.turn.delay = Some(Delay::Compacting);
            self.turn.compacts |= *trigger == Some(CompactionTrigger::Command);
            return None;
        }
        if let Some(ix) = self.handoff_of(id) {
            return self.end_handoff(ix, status);
        }
        match status {
            CompactionStatus::Completed { counts } => {
                self.entries
                    .push(Entry::Compaction(Compaction::from_wire(counts)));
                Some(self.entries.len() - 1)
            }
            _ => None,
        }
    }

    /// Drops what the response the provider discarded had streamed: its
    /// messages, thoughts, and tool calls that never ran. The retry
    /// streams new ones.
    fn discard_attempt(&mut self) {
        let Some(start) = self
            .turn
            .attempt
            .filter(|&start| start < self.entries.len())
        else {
            return;
        };
        let streamed = |entry: &Entry| match entry {
            Entry::Agent(_) | Entry::Thought(_) => true,
            Entry::Tool(tool) => tool.status == ToolStatus::Pending,
            Entry::User(_)
            | Entry::Notice(_)
            | Entry::Compaction(_)
            | Entry::Handoff(_)
            | Entry::Surface(_)
            | Entry::Child(_)
            | Entry::Wake(_) => false,
        };
        let Some(first) = self.entries[start..].iter().position(streamed) else {
            return;
        };
        let first = start + first;
        let mut ix = 0;
        self.entries.retain(|entry| {
            let keep = ix < first || !streamed(entry);
            ix += 1;
            keep
        });
        self.mark_removed(first);
    }

    /// Follows the session's open requests: one opened, closed, held, which
    /// drops its timeout, moved to another holder, or whose queued clock
    /// started. A request nobody
    /// answered by its deadline leaves a notice of the answer the agent
    /// continued with, the entry this returns: the user may have been about
    /// to answer it.
    fn track_input(
        &mut self,
        event: SessionEvent,
        arrived: Option<DateTime<Utc>>,
    ) -> Option<usize> {
        match event {
            SessionEvent::InputRequested { request } => {
                self.open_input(InputRequest::from_wire(*request));
            }
            SessionEvent::InputResolved { id, resolution } => {
                let closed = self.close_input(InputId(id.0))?;
                let timeout = closed
                    .timeout()
                    .filter(|_| resolution == Resolution::TimedOut)?;
                // It asks for the user's look, as the question did, so they
                // can correct what the agent assumed. The answer can run
                // long, so the detail says it whole.
                let fallback = timeout.fallback();
                let assumed = timeout
                    .assumption()
                    .map_or_default(|assumption| format!("\nIt assumed: {assumption}"));
                return Some(self.push_notice(Notice {
                    tone: NoticeTone::Accent,
                    urgency: Urgency::NeedsYou,
                    title: format!("Timed out; continued with {fallback}"),
                    description: Some(format!("{}{assumed}", closed.title())),
                    arrived,
                    card: false,
                    notification: None,
                    absorbed: false,
                }));
            }
            SessionEvent::InputHeld { id } => {
                if let Some(request) = self.input_mut(InputId(id.0)) {
                    request.hold();
                }
            }
            SessionEvent::InputHolderChanged { id, held_by } => {
                if let Some(request) = self.input_mut(InputId(id.0)) {
                    request.move_to(held_by.map(SessionId::from));
                }
            }
            SessionEvent::InputTimeoutStarted { id, deadline_ms } => {
                if let Some(request) = self.input_mut(InputId(id.0)) {
                    request.start_clock(deadline_ms);
                }
            }
            _ => {}
        }
        None
    }

    /// Opens the unopened turn, if `event` is the first of it that
    /// [`opening`] reads: with an [`Entry::Wake`], unless it is a user
    /// message. A handoff's end opens none: it ran between turns.
    fn open_turn(&mut self, event: &SessionEvent, arrived: Option<DateTime<Utc>>) {
        let Some(opening) = opening(event) else {
            return;
        };
        if matches!(event, SessionEvent::Compaction { id, .. } if self.handoff_of(id).is_some()) {
            return;
        }
        if opening == Opening::Compaction && self.compacts_between_turns() {
            return;
        }
        if let Some(wake) = self.open(opening, arrived) {
            self.entries.push(Entry::Wake(wake));
        }
    }

    /// Marks the next turn unopened as a turn ends: results that came in
    /// it, after its reply, opened nothing, as it ended before any output.
    fn ended_opening(&mut self) {
        // A result that came after the reply still starts the next wake, as
        // it does in a replay, which marks no turn ends.
        let since = match &self.opening {
            TurnOpening::Unopened { since, .. } => *since,
            TurnOpening::Opened | TurnOpening::Compacting => None,
        };
        self.opening = TurnOpening::Unopened {
            returned: Vec::new(),
            since,
        };
    }

    /// Marks the next turn unopened: a turn began, or a result came after
    /// the agent's reply, at `at`, when the turn's wake begins: the latest
    /// result's, as one that came long before may have woken nothing.
    /// Results that came for it already stay.
    fn unopen(&mut self, at: Option<DateTime<Utc>>) {
        match &mut self.opening {
            TurnOpening::Unopened { since, .. } => *since = at.or(*since),
            TurnOpening::Opened | TurnOpening::Compacting => {
                self.opening = TurnOpening::Unopened {
                    returned: Vec::new(),
                    since: at,
                };
            }
        }
    }

    /// Opens the turn with `opening`, whose event came at `at`. Returns the
    /// wake that opens it, if the turn was unopened and the daemon began
    /// it.
    fn open(&mut self, opening: Opening, at: Option<DateTime<Utc>>) -> Option<Wake> {
        self.start.open(opening, self.running_turn.as_ref());
        let was = std::mem::replace(&mut self.opening, TurnOpening::Opened);
        let opened = matches!(was, TurnOpening::Opened);
        let wake = match was {
            TurnOpening::Unopened { returned, since } if opening != Opening::Prompt => Some(Wake {
                returned,
                began: since.or(at),
                end: None,
            }),
            _ => None,
        };
        if opening == Opening::Compaction && !opened {
            self.opening = TurnOpening::Compacting;
        }
        wake
    }

    /// Whether the agent's reply is the conversation's latest entry but for
    /// notices, compactions and handoffs: the model answered, and nothing
    /// of its own came since. A replay shows a `/compact` turn as its
    /// compaction alone.
    fn answered(&self) -> bool {
        let latest = self.entries.iter().rfind(|entry| {
            !matches!(
                entry,
                Entry::Notice(_) | Entry::Compaction(_) | Entry::Handoff(_)
            )
        });
        matches!(latest, Some(Entry::Agent(_)))
    }

    fn set_background(
        &mut self,
        work: Vec<rho_protocol::BackgroundWork>,
        at: Option<DateTime<Utc>>,
    ) {
        let listed = work.into_iter().map(BackgroundWork::from_wire).collect();
        let before = std::mem::replace(&mut self.background, listed);
        let ended: Vec<_> = self
            .background
            .iter()
            .filter(|work| work.status() != BackgroundStatus::Running)
            .cloned()
            .collect();
        for mut work in ended {
            work.ended_at = at;
            self.note_ended(work, Known::Keep);
        }
        // Work a list drops while it ran ended, and the model had its
        // result, between two lists. A replay's lists are of the past, and
        // replace the attach's newer one, so only live lists say so.
        if matches!(self.sync, Sync::Live) {
            let dropped = before.iter().filter(|work| {
                work.status() == BackgroundStatus::Running && work.kind() != BackgroundKind::Other
            });
            for work in dropped {
                self.lose(work);
            }
        }
    }

    fn apply_options(&mut self, options: WireOptions) {
        self.options = Some(SessionOptions::from_wire(&options));
        self.commands = Commands::from_wire(options.commands);
        self.added_dirs = options.added_dirs;
    }

    /// Follows the job's state for whether a turn runs. How a turn ended
    /// comes from its own event ([`Self::end_turn`]), which arrives first
    /// and says why; a state alone only clears a turn that left none, as
    /// one the daemon's restart cut short does.
    fn settle(&mut self, state: JobState) {
        match state {
            JobState::Running | JobState::Queued => {
                if !self.state.is_busy() {
                    self.early_steers.clear();
                    self.early_deliveries.clear();
                }
                self.state = RunState::Running;
                self.turn.queued = state == JobState::Queued;
            }
            JobState::WaitingForInput => self.state = RunState::NeedsAction,
            JobState::Idle
            | JobState::Completed
            | JobState::Failed
            | JobState::Cancelled
            | JobState::TimedOut
            | JobState::Interrupted
                if self.state.is_busy() =>
            {
                self.state = RunState::Idle;
                self.turn = LiveTurn::default();
            }
            // Already settled, or a state a newer daemon added.
            _ => {}
        }
    }

    /// Applies the session's new state: a turn began or ended, or waits.
    fn change_state(&mut self, state: JobState, turn: Option<&rho_protocol::TurnId>) {
        self.running_turn = turn.map(TurnId::from_wire);
        if !state.in_progress() {
            // A turn the daemon's restart cut short ends here, with no
            // `turn_ended` before it.
            if let Some(turn) = turn {
                self.ended_turn = Some(TurnId::from_wire(turn));
            }
        }
        let was_busy = self.state.is_busy();
        self.settle(state);
        // The attach may have said already that the turn runs. A replay's
        // saved conversation carries no states, so one starts a turn.
        let unseen = self.start.is_saved();
        let runs = matches!(state, JobState::Running | JobState::Queued);
        if self.state.is_busy() != was_busy || (unseen && runs) {
            self.start = ending::Start::Unopened;
        }
        if self.state.is_busy() != was_busy {
            if was_busy {
                self.ended_opening();
            } else {
                // Not the wake's start: a replay of saved turns marks none,
                // so a wake begins with the result it delivered, live too,
                // to read the same.
                self.unopen(None);
            }
        }
    }

    /// Turn `turn` ended, its answer saying `missing` that its chunks
    /// didn't: shows that ([`Self::show_missing`]), unless a resume after
    /// the turn's saved entry ends it again, as the entries showed it all.
    /// Returns the first entry that changed.
    fn answer(
        &mut self,
        turn: &rho_protocol::TurnId,
        missing: Option<MissingReply>,
        arrived: Option<DateTime<Utc>>,
    ) -> Option<usize> {
        let ended = TurnId::from_wire(turn);
        self.ended_turn = Some(ended.clone());
        let again = self.answered.as_ref() == Some(&ended);
        self.answered = Some(ended);
        missing
            .filter(|_| !again)
            .map(|missing| self.show_missing(turn, &missing, arrived))
    }

    /// Shows `missing`, what turn `turn`'s answer said that its chunks
    /// didn't: the rest of the message it finishes, or a message of its
    /// own. A turn the daemon began itself opens with it, as with any of
    /// its model output. Returns the first entry that changed.
    fn show_missing(
        &mut self,
        turn: &rho_protocol::TurnId,
        missing: &MissingReply,
        arrived: Option<DateTime<Utc>>,
    ) -> usize {
        let woke = self.open(Opening::Wake, arrived).map(|wake| {
            self.entries.push(Entry::Wake(wake));
            self.entries.len() - 1
        });
        let id = match &missing.continues {
            Some(message) => message.as_str().to_owned(),
            None => format!("{turn}-answer"),
        };
        let shown = self.append_message(&id, &missing.text, Entry::Agent, arrived);
        woke.unwrap_or(shown)
    }

    /// Turn `turn` ended with `outcome`, `at` if this client saw it, its
    /// answer saying `missing` that its chunks didn't. Returns the first
    /// entry that changed.
    fn end_turn(
        &mut self,
        turn: &rho_protocol::TurnId,
        outcome: TurnOutcome,
        missing: Option<MissingReply>,
        at: Option<DateTime<Utc>>,
    ) -> Option<usize> {
        let again = self.answered.as_ref() == Some(&TurnId::from_wire(turn));
        // A saved turn's answer is in the saved conversation.
        let missing = missing.filter(|_| !self.start.is_told());
        let shown = self.answer(turn, missing, at);
        let end = ending::TurnEnd {
            cut: CutShort::from_outcome(&outcome),
            answered: matches!(&outcome, TurnOutcome::Answered { stop, .. } if *stop != AnswerStop::Command),
            at,
        };
        self.cut.clone_from(&end.cut);
        self.settle_outcome(outcome);
        // Ended again, it is marked already.
        let cut = (!again)
            .then(|| self.close_turn(&TurnId::from_wire(turn), end))
            .flatten();
        shown.or(cut)
    }

    /// Settles the session at rest, as a turn that ended with `outcome`
    /// leaves it.
    fn settle_outcome(&mut self, outcome: TurnOutcome) {
        self.never_began = false;
        self.turn = LiveTurn::default();
        self.state = match outcome {
            TurnOutcome::Answered { stop, .. } => match stop {
                AnswerStop::Refusal => RunState::Failed("the model refused".to_owned()),
                AnswerStop::MaxTokens => RunState::Failed("hit the output token limit".to_owned()),
                _ => RunState::Idle,
            },
            TurnOutcome::MaxSteps { .. } => {
                RunState::Failed("stopped at the model-step limit".to_owned())
            }
            TurnOutcome::Cancelled => RunState::Cancelled,
            TurnOutcome::TimedOut { timeout_ms } => RunState::Failed(format!(
                "timed out after {:?}",
                Duration::from_millis(timeout_ms)
            )),
            TurnOutcome::Failed { error } => match error.kind {
                TurnErrorKind::ConversationNotRestored => RunState::NotRestored(error.message),
                TurnErrorKind::Authentication => RunState::Unauthenticated(error.message),
                _ => RunState::Failed(error.message),
            },
            _ => RunState::Idle,
        };
        self.ended_opening();
        // The daemon drops a steer its turn never read.
        self.drop_steers();
    }

    fn push_notice(&mut self, notice: Notice) -> usize {
        self.entries.push(Entry::Notice(notice));
        self.entries.len() - 1
    }

    /// Whether the session has notification card `card` already, by its
    /// id; one without an id never matches.
    fn has_card(&self, card: &Notice) -> bool {
        card.id().is_some_and(|id| {
            self.entries
                .iter()
                .any(|entry| matches!(entry, Entry::Notice(was) if was.id() == Some(id)))
        })
    }

    /// Puts `message` in place of the user message with its ID, or after
    /// the rest if it is new, and returns its index: a user message always
    /// comes whole. One put again keeps the time it first arrived.
    fn put_user(&mut self, mut message: UserMessage) -> usize {
        let found = self
            .entries
            .iter()
            .rposition(|entry| matches!(entry, Entry::User(user) if user.id == message.id));
        if let Some(at) = found {
            if let Entry::User(was) = &self.entries[at] {
                message.arrived = was.arrived.or(message.arrived);
                message.end.clone_from(&was.end);
            }
            self.entries[at] = Entry::User(message);
            at
        } else {
            self.entries.push(Entry::User(message));
            self.entries.len() - 1
        }
    }

    /// The agent message `id` and its index, appending `make(empty)` if it
    /// is new, as arrived at `arrived`. Searches from the end: updates
    /// almost always touch the newest rows.
    fn message_mut(
        &mut self,
        id: &str,
        make: fn(Message) -> Entry,
        arrived: Option<DateTime<Utc>>,
    ) -> (usize, &mut Message) {
        let found = self.entries.iter().rposition(|entry| {
            matches!(entry, Entry::Agent(message) | Entry::Thought(message) if message.id == id)
        });
        let at = found.unwrap_or_else(|| {
            self.entries.push(make(Message {
                id: id.to_owned(),
                text: String::new(),
                arrived,
                updated: None,
            }));
            self.entries.len() - 1
        });
        match &mut self.entries[at] {
            Entry::Agent(message) | Entry::Thought(message) => (at, message),
            _ => unreachable!("entry {at} was found or made as a message"),
        }
    }

    fn append_message(
        &mut self,
        id: &str,
        text: &str,
        make: fn(Message) -> Entry,
        arrived: Option<DateTime<Utc>>,
    ) -> usize {
        let (at, message) = self.message_mut(id, make, arrived);
        message.text.push_str(text);
        message.updated = message.updated.max(arrived);
        at
    }

    /// The tool call `id` and its index, appending a pending one if it is new.
    fn tool_mut(&mut self, id: &str) -> (usize, &mut ToolCall) {
        let found = self
            .entries
            .iter()
            .rposition(|entry| matches!(entry, Entry::Tool(tool) if tool.id == id));
        let at = found.unwrap_or_else(|| {
            let tool = self.split.opened.get(id).cloned().unwrap_or_else(|| {
                Box::new(ToolCall {
                    id: id.to_owned(),
                    title: String::new(),
                    kind: ToolKind::Other,
                    status: ToolStatus::Pending,
                    content: Vec::new(),
                    card: None,
                    link: None,
                    file: None,
                    moved_to: None,
                    browser: None,
                    post: None,
                    reaction: None,
                    sending: None,
                    unfetched: None,
                    updated: None,
                })
            });
            self.entries.push(Entry::Tool(tool));
            self.entries.len() - 1
        });
        match &mut self.entries[at] {
            Entry::Tool(tool) => (at, tool),
            _ => unreachable!("entry {at} was found or made as a tool call"),
        }
    }

    fn update_tool(&mut self, update: ToolCallUpdate, arrived: Option<DateTime<Utc>>) -> usize {
        use rho_protocol::ToolStatus as Status;

        let moved_to = moved_to(&update, self.workspace.as_deref());
        if update.title.is_none() {
            self.keep_unopened(&update, arrived);
        }
        let (at, tool) = self.tool_mut(update.id.as_str());
        let was_step = tool.sent().is_none();
        tool.updated = tool.updated.max(arrived);
        if moved_to.is_some() {
            tool.moved_to = moved_to;
        }
        tool.read_browser_update(&update);
        tool.read_post(&update);
        if let Some(input) = &update.raw_input {
            tool.sending = messages::Sending::read(input).map(Box::new);
        }
        if let Some(title) = update.title {
            tool.title = title;
        }
        if let Some(kind) = update.kind {
            tool.kind = ToolKind::from_wire(kind);
        }
        if let Some(status) = update.status {
            tool.status = match status {
                Status::Pending => ToolStatus::Pending,
                Status::InProgress => ToolStatus::Running,
                Status::Completed => ToolStatus::Done,
                Status::Failed => ToolStatus::Failed,
                Status::Cancelled => ToolStatus::Cancelled,
                _ => tool.status,
            };
        }
        if let Some(locations) = update.locations.filter(|_| tool.kind == ToolKind::Read) {
            tool.file = match locations.as_slice() {
                [one] => Some(platform::lexical_path(&one.path)),
                _ => None,
            };
        }
        let mut surface = None;
        // What a subagent's call showed as, which titles its card while
        // the sidebar has no title for it.
        let mut shown_as = None;
        let mut content_sent = None;
        if let Some(content) = update.content {
            let mut kept = Vec::new();
            let mut link = None;
            let (mut browser_tab, mut element) = (None, None);
            for content in content {
                match content {
                    rho_protocol::ToolContent::Surface {
                        surface: id,
                        messages,
                    } => surface = Some((id, messages)),
                    rho_protocol::ToolContent::Session(named) => {
                        shown_as = None;
                        let session = named.session.into();
                        link = Some(match named.call {
                            Some(SessionCall::Started) => CallLink::Started(session),
                            // A kind a newer rho sends, or none from one
                            // before 3.10, starts no child as far as rho-ui
                            // knows.
                            _ => CallLink::Named(session),
                        });
                    }
                    rho_protocol::ToolContent::Browser { tab } => browser_tab = Some(tab),
                    rho_protocol::ToolContent::BrowserElement(acted_on) => element = Some(acted_on),
                    rho_protocol::ToolContent::Subagent(child) => {
                        shown_as = child.title;
                        link = Some(CallLink::Subagent {
                            run: child.run,
                            session: child.session.map(SessionId::from),
                        });
                    }
                    content => kept.push(content),
                }
            }
            content_sent = Some(kept);
            // Content replaces the call's whole content, its link included.
            tool.link = link;
            if let Some(step) = &mut tool.browser {
                step.finished(browser_tab, element);
            }
        }
        if let Some(display) = update.display {
            tool.card = Some(ToolCard::from_wire(display, tool.moved_to.clone()));
        }
        if let Some(content) = content_sent {
            self.set_content(at, content);
        }
        if let Some((surface, messages)) = surface {
            self.show_surface(update.id.as_str(), surface, messages);
        }
        let linked = match &self.entries[at] {
            Entry::Tool(tool) => tool
                .link
                .clone()
                .map(|link| (link, shown_as.unwrap_or_else(|| tool.label().to_owned()))),
            _ => None,
        };
        if let Some((link, label)) = linked {
            self.place_child(link, label);
        }
        // A step until the message went: it takes a row of another kind.
        if was_step && matches!(&self.entries[at], Entry::Tool(tool) if tool.sent().is_some()) {
            self.mark_removed(at);
        }
        at
    }

    /// Places the surface call `call` carries after it. Every update of
    /// the call repeats the surface; only the first places it.
    fn show_surface(&mut self, call: &str, surface: String, messages: Vec<serde_json::Value>) {
        let placed = self
            .entries
            .iter()
            .any(|entry| matches!(entry, Entry::Surface(shown) if shown.call == call));
        if placed {
            return;
        }
        let first =
            (self.shown_since_cut.as_mut()).is_some_and(|shown| shown.insert(surface.clone()));
        let shown = SurfaceRef {
            call: call.to_owned(),
            surface,
        };
        self.placed_surfaces.push(PlacedSurface {
            shown: shown.clone(),
            messages,
            sent: if first && matches!(self.sync, Sync::Live) {
                Sent::MaybeWhole
            } else {
                Sent::AsCalled
            },
        });
        self.entries.push(Entry::Surface(shown));
    }
}

#[cfg(test)]
impl Session {
    /// A session past its attach response, for tests that only feed events.
    pub(crate) fn following(id: SessionId) -> Self {
        let mut session = Self::new(id);
        session.sync = Sync::Live;
        session
    }
}

/// How far a turn has opened ([`Session::open_turn`]).
#[derive(Clone, Debug, PartialEq, Eq)]
enum TurnOpening {
    /// Its prompt or wake came, and model output after a wake.
    Opened,
    /// A turn began or ended, as the session's state says, or a card came
    /// after the agent's reply, and nothing [`opening`] reads has arrived
    /// since. Its prompt opens it, or else an [`Entry::Wake`] that names
    /// the subagent runs whose results came meanwhile, `returned`, and
    /// began `since`: when its latest result came, which a replay of saved
    /// turns, marking no turn starts, has too.
    Unopened {
        returned: Vec<String>,
        since: Option<DateTime<Utc>>,
    },
    /// A wake opened it with a compaction and no model output came since:
    /// a result that comes now is that wake's, as rho compacts before it
    /// delivers.
    Compacting,
}

/// What opens an unopened turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opening {
    /// A user message: its prompt, which the daemon echoes, or a steer,
    /// which opens a turn of its own as it does in a replay, where steers
    /// read as prompts.
    Prompt,
    /// Model output before any user message: the daemon began the turn
    /// itself.
    Wake,
    /// A compaction before any user message, which opens a turn the daemon
    /// began as model output does, before it delivers what the turn reads.
    Compaction,
}

/// Whether `event` opens an unopened turn, and how. A notice or card does
/// not: the daemon may send one before a prompt's echo, as a settings
/// change does, and a card that delivers a result comes before the model
/// output it leads to.
fn opening(event: &SessionEvent) -> Option<Opening> {
    match event {
        SessionEvent::UserMessage { .. } => Some(Opening::Prompt),
        SessionEvent::AgentMessageChunk { .. }
        | SessionEvent::ThoughtChunk { .. }
        | SessionEvent::ToolCall(_) => Some(Opening::Wake),
        SessionEvent::Compaction {
            status: CompactionStatus::Completed { .. },
            ..
        } => Some(Opening::Compaction),
        _ => None,
    }
}

/// A turn's ID, from [`crate::Daemon::prompt`]; pass it to
/// [`Session::turn_began`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TurnId(String);

impl TurnId {
    pub(crate) fn to_wire(&self) -> rho_protocol::TurnId {
        rho_protocol::TurnId::new(self.0.as_str())
    }

    pub(crate) fn from_wire(id: &rho_protocol::TurnId) -> Self {
        Self(id.as_str().to_owned())
    }
}

/// A steer's ID, from [`crate::Daemon::steer`]; pass it to
/// [`Session::steer_sent`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SteerId(pub(crate) String);

/// Whether `event` is the next step of a turn waiting to retry, which ends
/// the wait: the request going again, what it streams, or the turn's state
/// changing. What the session reports around the turn, such as its
/// activity, which ends every replay, leaves the wait alone.
fn ends_retry(event: &SessionEvent) -> bool {
    matches!(
        event,
        SessionEvent::ProviderRequest
            | SessionEvent::AgentMessageChunk { .. }
            | SessionEvent::ThoughtChunk { .. }
            | SessionEvent::ToolCall(_)
            | SessionEvent::State { .. }
            | SessionEvent::TurnEnded { .. }
    )
}

/// How an event reached the session, live or in a replay, with when it
/// happened (see [`Session::apply_event`]).
#[derive(Clone, Copy)]
enum Arrival {
    Live(DateTime<Utc>),
    Replayed(Option<DateTime<Utc>>),
}

impl Arrival {
    /// When the event happened, for the transcript to show.
    fn time(self) -> Option<DateTime<Utc>> {
        match self {
            Self::Live(at) => Some(at),
            Self::Replayed(at) => at,
        }
    }

    /// When the event happened, if it came live: a replayed turn end may
    /// carry when the daemon loaded the session, not when the turn ended.
    fn live(self) -> Option<DateTime<Utc>> {
        match self {
            Self::Live(at) => Some(at),
            Self::Replayed(_) => None,
        }
    }
}

/// When a retry `sent` with a wait of `wait_ms` goes, on this machine's
/// clock: unknown for a replayed one that doesn't say when it was sent.
/// A replayed one's wait is counted on the daemon's clock, so a remote
/// machine's skew moves it, never past the whole wait.
fn retry_at(sent: Arrival, wait_ms: u64) -> Option<TurnInstant> {
    let wait = Duration::from_millis(wait_ms);
    let left = match sent {
        Arrival::Live(_) => wait,
        Arrival::Replayed(at) => {
            let goes = at?.checked_add_signed(chrono::TimeDelta::from_std(wait).ok()?)?;
            (goes - now()).to_std().unwrap_or_default().min(wait)
        }
    };
    TurnInstant::now().checked_add(left)
}

fn retry_reason(reason: rho_protocol::RetryReason) -> RetryReason {
    use rho_protocol::RetryReason as Wire;
    match reason {
        Wire::RateLimit => RetryReason::RateLimit,
        Wire::ProviderError => RetryReason::ProviderError,
        Wire::InvalidResponse => RetryReason::InvalidResponse,
        Wire::ContextOverflow => RetryReason::ContextOverflow,
        Wire::RequestFailed => RetryReason::RequestFailed,
        _ => RetryReason::Other,
    }
}

fn plan_item(entry: rho_protocol::PlanEntry) -> PlanItem {
    PlanItem {
        text: entry.content,
        status: match entry.status {
            rho_protocol::PlanStatus::InProgress => PlanStatus::InProgress,
            rho_protocol::PlanStatus::Completed => PlanStatus::Done,
            _ => PlanStatus::Pending,
        },
    }
}

/// Millionths of a US dollar as dollars, for display.
fn usd(micros: u64) -> f64 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "a displayed amount: f64 holds every whole micro-dollar up to $9 billion"
    )]
    let micros = micros as f64;
    micros / 1e6
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
