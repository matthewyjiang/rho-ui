//! A session's transcript as rho-ui-core's `Timeline` groups it, as
//! records the app draws as rho-ui's desktop draws it: a row per message,
//! one row per run of tool calls and thoughts between them, and turns,
//! each a prompt and what the agent did with it, whose working folds once
//! the turn ends behind "Worked for 39s". `transcript.rs` keeps the
//! timeline and makes these.
//!
//! Rows and steps carry the stable number of the entry they start at, which stays
//! as entries arrive and older ones change: a fold the app keeps is keyed
//! by it.

mod events;

use std::{
    ops::Range,
    time::{Duration, SystemTime},
};

use rho_ui_core::{
    presentation, summary, worst_ending, Asked, DaemonId, DiscordMessage, Entry, Lead, Notice,
    NoticeTone, NotificationSubject, Origin, OutputKind, RetryReason, RhoNotice, Row, SessionId,
    Step, Summary, ToolBody as CardBody, ToolCall, ToolFact, ToolKind, ToolStatus, Urgency,
};

use crate::{
    handoff::{HandoffRow, ModelNames},
    image::{self, ImageRef},
    snapshot::InputPrompt,
};

/// A session's rows, its turns, what it asks a person, and how its turn
/// stands.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SessionTimeline {
    /// Every row, in order: rho-ui-core's `Timeline::rows`.
    pub rows: Vec<TimelineRow>,
    /// Each turn, oldest first: `Timeline::turns`. The rows before the
    /// first turn's prompt belong to none.
    pub turns: Vec<Turn>,
    /// What it waits on a person for, oldest first.
    pub inputs: Vec<InputPrompt>,
    /// Its turn's state, with the turn that runs, if one does.
    pub state: TurnState,
    /// What the person can send it, and who runs it.
    pub composing: Composing,
    /// Opaque request key for the preceding page, absent at the beginning.
    pub earlier: Option<u64>,
    /// The bot chat this session is, when it is one: its rows as rho-ui
    /// draws a bot's chat, and whether the bot is working or typing.
    /// None for every other session, which draws [`Self::rows`].
    pub bot_chat: Option<BotChat>,
}

/// A bot's private chat or Discord channel, as rho-ui's chat draws it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct BotChat {
    /// The bot from the machine's roster, when it has arrived.
    pub header: Option<BotHeader>,
    /// What shows, in order. Plain chat leaves out what the bot did for
    /// its answers, and a post still sending or refused.
    pub rows: Vec<BotChatRow>,
    /// Working or typing, while a turn runs. None when the chat is idle.
    pub activity: Option<BotChatActivity>,
}

/// The bot and, in a channel, where it answers.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct BotHeader {
    /// The bot's display name.
    pub name: String,
    /// Its selected face.
    pub face: crate::BotFace,
    /// Custom portrait, when supplied.
    pub look: Option<crate::BotLook>,
    /// The channel name, without the leading number sign.
    pub channel: Option<String>,
    /// The validated URL for Open in Discord.
    pub url: Option<String>,
}

/// Whether the bot is working or writing a post.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum BotChatActivity {
    /// Waiting for the machine to identify this conversation.
    Loading,
    /// Internal progress. The mascot shows above the composer.
    Working,
    /// A post is being written or sent. The mascot shows with typing dots.
    Typing,
}

/// One row of a bot chat.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum BotChatRow {
    /// The person's own message.
    Person {
        /// The entry it is.
        entry: u32,
        /// When this message arrived.
        at: Option<SystemTime>,
        /// The message, as Markdown.
        text: String,
        /// The images attached to it.
        images: Vec<ImageRef>,
        /// Attached file names in message order.
        files: Vec<String>,
        /// The bot's reaction on this message, capped for display.
        reaction: Option<BotReaction>,
    },
    /// Messages from Discord that a turn read.
    Discord {
        /// The entry they came in.
        entry: u32,
        /// The messages, oldest first.
        messages: Vec<DiscordChatLine>,
        /// How many of the oldest fold until opened.
        folded: u32,
        /// Whether the bot read only the newest.
        older_left_out: bool,
        /// "Asked for by … on Discord, approved by you", when it does.
        approval: Option<String>,
        /// The bot's reaction on the last message.
        reaction: Option<BotReaction>,
    },
    /// A message the bot sent.
    Post {
        /// The entry of the call that sent it.
        entry: u32,
        /// When this message arrived.
        at: Option<SystemTime>,
        /// The message, as Markdown.
        text: String,
        /// Who it @s, as the model named them.
        mentions: String,
        /// The person’s reaction to this post.
        reaction: Option<BotReaction>,
        /// Whether this delivery just arrived, so it may rise in once.
        arrived: bool,
    },
    /// A row the chat still shows as the session transcript does: a
    /// surface, or how work the bot asked for ended.
    Detail {
        /// The row.
        row: TimelineRow,
    },
    /// How a turn ended that sent nothing, failed, or was cut short.
    Ending {
        /// The entry the turn's last row starts at.
        entry: u32,
        /// The line, as rho-ui's chat says it.
        text: String,
        /// Whether the turn failed.
        failed: bool,
    },
}

/// A mark on a chat message.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct BotReaction {
    /// The person reacted, rather than the bot.
    pub mine: bool,
    /// Rho has taken the reaction.
    pub taken: bool,
    /// As much of the emoji as the bubble shows: twelve characters.
    pub shown: String,
    /// "Reacted with …", with the emoji whole.
    pub label: String,
}

/// Who writes a session, and who runs it, as rho-ui's desktop shows a
/// subagent's session (`session_view/subagent.rs`): while its run writes
/// it, no composer, but a line naming the agent, its model and how full
/// its context is, and that it takes a message once its run ends, if rho
/// can continue it; after, the composer again, if it can.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Composing {
    /// The next message waiting on the daemon, if any.
    pub queued: Option<String>,
    /// The person's messages waiting for this turn to read them, oldest first.
    pub waiting: Vec<String>,
    /// Whether a model change writes its summary now. That is no turn, so
    /// [`TurnState`] doesn't say it, but Stop cancels it.
    pub handing_off: bool,
    /// Who writes it, and so what the person can send it.
    pub writer: SessionWriter,
    /// The agent it runs as, as the session says it, `default` included:
    /// the desktop's line leaves `default` unnamed, and its composer's
    /// hint names it.
    pub agent: Option<String>,
    /// Its model's name, as its options give it, once they arrive.
    pub model: Option<String>,
    /// Its reasoning level's name, unless its runtime sets its own.
    pub reasoning: Option<String>,
    /// How full its context is, once its runtime reports it.
    pub context: Option<ContextUse>,
}

/// Who writes a session, as rho-ui's desktop tells it
/// (`session_view/subagent.rs` `Writer`), which says what the person can
/// send it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SessionWriter {
    /// The person: the client attaches to it, and it takes a prompt, a
    /// steer and the rest as [`TurnState`] says. Any session but a
    /// subagent's, and a subagent's once the person's prompt attached it.
    Person,
    /// A subagent's run: the client observes it. Offer no composer, as
    /// the desktop doesn't: it takes no steer, answer or stop, and a
    /// prompt only in the moment its run may have just ended.
    Run {
        /// Whether rho continues it once its run ended, so it takes a
        /// prompt then: the desktop says "Message it once its run ends",
        /// unless `kept`.
        continuable: bool,
        /// Whether the person's prompt was refused as busy, until that run
        /// ends: a run its parent started writes it, as the parent follows
        /// it up. The
        /// desktop keeps the prompt for once that run ended
        /// (`render_kept`); the prompt's error says so here.
        kept: bool,
    },
    /// No one: a subagent's run ended. Observed, it takes a prompt alone,
    /// which attaches it first, and only if rho continues it.
    Ended {
        /// Whether rho continues it, so it takes a prompt.
        continuable: bool,
    },
}

/// How much of a session's context is in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ContextUse {
    /// Tokens in use.
    pub used: u64,
    /// The model's context window, in tokens, when known.
    pub size: Option<u64>,
}

/// Where a tool call is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ToolState {
    /// Not started, as while it waits for an approval.
    Pending,
    /// Running.
    Running,
    /// Finished well.
    Done,
    /// Failed.
    Failed,
    /// Stopped before it finished.
    Cancelled,
}

impl ToolState {
    fn of(status: ToolStatus) -> Self {
        match status {
            ToolStatus::Pending => Self::Pending,
            ToolStatus::Running => Self::Running,
            ToolStatus::Done => Self::Done,
            ToolStatus::Failed => Self::Failed,
            ToolStatus::Cancelled => Self::Cancelled,
        }
    }
}

/// Whether a session's turn runs, and how the last one ended.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum TurnState {
    /// No turn runs: a prompt starts one.
    Idle,
    /// A turn runs: a message steers it, and Stop ends it.
    Running {
        /// The turn.
        turn: RunningTurn,
    },
    /// The turn waits for a person, such as an approval.
    NeedsYou {
        /// The turn.
        turn: RunningTurn,
    },
    /// Someone stopped the last turn.
    Cancelled,
    /// The last turn failed.
    Failed {
        /// Why, as the daemon says.
        message: String,
    },
    /// The session's agent lost its conversation: it can only be read.
    NotRestored {
        /// What happened, in the desktop's words.
        title: String,
        /// Why, as the daemon says; may be empty.
        message: String,
    },
}

/// A prefix joined to a loaded timeline. Entry IDs stay fixed, row
/// positions in the retained turns advance by `rows.len() - replaces`.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TimelinePage {
    /// The loaded window's request key.
    pub key: u64,
    /// The next request key, absent at the beginning.
    pub earlier: Option<u64>,
    /// How many rows at the start to replace, including a joined work run.
    pub replaces: u32,
    /// New rows and any changed rows at the join.
    pub rows: Vec<TimelineRow>,
    /// Only the new turns, already in their final positions.
    pub turns: Vec<Turn>,
    /// The running turn's index can move too.
    pub state: TurnState,
    /// The bot chat as it stands, when the session is one.
    pub bot_chat: Option<BotChat>,
}

/// What changed in an attached session's [`SessionTimeline`]: its rows
/// from `rows_from` on, and its turns from `turns_from` on, are these
/// now. The ones before stay as they were, and those after are gone.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TimelineChange {
    /// The first row that changed, was added, or went.
    pub rows_from: u32,
    /// The rows from `rows_from` on, as they stand.
    pub rows: Vec<TimelineRow>,
    /// The first entry that went or moved, when entries did: what they
    /// showed, such as their images, is to be forgotten from here on.
    pub truncated_entry: Option<u32>,
    /// The first turn that changed, was added, or went.
    pub turns_from: u32,
    /// The turns from `turns_from` on, as they stand.
    pub turns: Vec<Turn>,
    /// The bot chat as it stands, when the session is one.
    pub bot_chat: Option<BotChat>,
}

/// Rows `start..end`, by index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct RowSpan {
    /// The first.
    pub start: u32,
    /// One past the last.
    pub end: u32,
}

/// One turn: a prompt, or a turn the daemon began itself, and what the
/// agent did with it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Turn {
    /// Its rows, its prompt first: `Timeline::turn_rows`.
    pub rows: RowSpan,
    /// What folds behind its "Worked for" line once it ends, from the row
    /// after the prompt through its last work row: `Timeline::working`.
    /// None for a turn with no work.
    pub working: Option<RowSpan>,
    /// The rows of `working` that show though it folds, as compactions,
    /// handoffs, children's cards, answers and surfaces do: those
    /// `Timeline::folds_in_working` keeps out.
    pub pinned: Vec<u32>,
    /// How long it worked, by the daemon's times, once it ended
    /// (`Timeline::worked`): live and replayed alike. None while it runs,
    /// and for a turn the daemon kept no start time for, as one from
    /// before it timed its events, which says "Worked" without a time.
    pub took: Option<Duration>,
}

/// Identifies the turn on screen even if the next one starts before Stop arrives.
#[derive(Debug, PartialEq, Eq, uniffi::Object)]
pub struct TurnKey(pub(crate) rho_ui_core::TurnId);

/// The turn that runs.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct RunningTurn {
    /// Absent when the daemon hasn't identified the turn.
    pub key: Option<std::sync::Arc<TurnKey>>,
    /// Its index in [`SessionTimeline::turns`]; None while it has no row
    /// yet, as before the daemon echoes its prompt, or when its prompt is
    /// older than the rows the daemon replayed.
    pub index: Option<u32>,
    /// When it began, as the app saw, or as the attach said for one under
    /// way when the app attached: "Working for" counts from it.
    pub since: SystemTime,
    /// What holds it up, if anything does.
    pub delay: Option<TurnDelay>,
}

/// What holds up a running turn, as the daemon says: rho-ui-core's
/// `Delay`.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum TurnDelay {
    /// The turn waits for a slot in the daemon's agent budget, before it
    /// starts or, once rho takes slots back, mid-turn.
    Queued,
    /// The turn compacts the context.
    Compacting,
    /// The turn waits to ask the provider again.
    Retrying {
        /// Why the request goes again.
        reason: RetryReason,
        /// When it goes, if the provider said.
        until: Option<SystemTime>,
    },
}

/// One row: a message, or a run of work between messages.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum TimelineRow {
    /// A user message, which opens a turn: the person's prompt or steer,
    /// or one another session or rho sent.
    User {
        /// The entry it is.
        entry: u32,
        /// The message, as Markdown.
        text: String,
        /// The images attached to it, in order.
        images: Vec<ImageRef>,
        /// Attached file names in message order.
        files: Vec<String>,
        /// Who wrote it, when the person did not: rho-ui's desktop draws
        /// such a message as a row on its rail, not as a bubble. None for
        /// the person's own, and for every message from a daemon from
        /// before it says who wrote one.
        origin: Option<Origin>,
    },
    /// A message to another session, not a step in the surrounding work.
    Sent {
        /// The entry of the call.
        entry: u32,
        /// The destination, absent when a new session could not start.
        to: Option<String>,
        /// What the call sent or tried to send.
        text: String,
        /// Recipient title on the call card, even if no longer listed.
        recipient_name: Option<String>,
        /// Whether Rho confirmed delivery.
        delivered: bool,
    },
    /// A reply, as Markdown.
    Agent {
        /// The entry it is.
        entry: u32,
        /// The reply as streamed so far.
        text: String,
    },
    /// A notice, or a card rho sent, such as a session's report to the
    /// session that started it, as rho-ui's rail draws it: a line for each
    /// event it tells of, and its body, which opens under them.
    Notice {
        /// The entry it is.
        entry: u32,
        /// Its lines: one per event a card tells of, or its title from a
        /// rho that doesn't say. None for an entry a replay rewound.
        lines: Vec<NoticeLine>,
        /// Its body, in Markdown, as a card's report or result.
        detail: Option<String>,
    },
    /// The model's context was compacted: what came before reaches the
    /// model only as a summary.
    Compaction {
        /// The entry it is.
        entry: u32,
        /// How many messages the context held before.
        before: u64,
        /// How many it holds after.
        after: u64,
    },
    /// The session's context is handed off, was, or couldn't be.
    Handoff(HandoffRow),
    /// A child a call started, a subagent or a session, shown as its card.
    Child {
        /// The entry it is.
        entry: u32,
        /// What titles it: its run, or the call that started it, in one
        /// line.
        label: String,
        /// The run whose wake refers to this card.
        run: Option<String>,
        /// Its own session on this machine, when known.
        session: Option<String>,
        /// How the run ended, or whether it still runs. Absent for a session start.
        status: Option<ToolState>,
        /// The returned report, when available.
        result: Option<String>,
    },
    /// The daemon began a turn of its own, as to give the model background
    /// work's result or a subagent's: it opens that turn, as a prompt
    /// opens one.
    Wake {
        /// The entry it is.
        entry: u32,
        /// How many subagents' results began it.
        returned: u32,
        /// The agents whose work resumed the turn.
        runs: Vec<String>,
        /// Whether a card right above it says why rho went on, as a
        /// report does: it draws no line of its own, only its turn's
        /// header (rho-ui's `is_explained_wake`).
        explained: bool,
    },
    /// A surface a `ui` call showed. It draws only while the session's
    /// [`crate::Surface`] of that ID names its call: a later call that shows
    /// the surface again draws it instead.
    Surface {
        /// The entry it is.
        entry: u32,
        /// The surface's ID.
        surface: String,
        /// The call that showed it here.
        call: String,
    },
    /// Consecutive tool calls and thoughts.
    Work(WorkRow),
}

/// One line of a [`TimelineRow::Notice`]: an event it tells of, as rho-ui's
/// rail draws it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct NoticeLine {
    /// The full event in plain text, including any newlines in a command.
    pub text: String,
    /// What it asks of the reader: whether its dot is filled.
    pub urgency: Urgency,
    /// How it reads: its dot's color, where its urgency leaves room.
    pub tone: NoticeTone,
    /// Whether the event is about a background process.
    pub is_process: bool,
}

impl NoticeLine {
    fn new(
        text: &str,
        urgency: Urgency,
        tone: NoticeTone,
        subject: Option<&NotificationSubject>,
    ) -> Self {
        Self {
            text: text.to_owned(),
            urgency,
            tone,
            is_process: matches!(subject, Some(NotificationSubject::Process { .. })),
        }
    }
}

/// A run of tool calls and thoughts, which shows as one line.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct WorkRow {
    /// The entry it starts at.
    pub entry: u32,
    /// Its steps, in order.
    pub steps: Vec<WorkStep>,
    /// The row in one line: rho-ui-core's `summary`.
    pub summary: Summary,
    /// How its worst-ended call ended, if any ended badly:
    /// `worst_ending`.
    pub worst_ending: Option<BadEnding>,
}

/// How a tool call ended badly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum BadEnding {
    /// It failed.
    Failed,
    /// A cancel of its turn stopped it.
    Cancelled,
}

/// One step of a work row: rho-ui-core's `Step`.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum WorkStep {
    /// The agent's visible reasoning.
    Thought {
        /// The entry it is.
        entry: u32,
        /// Its first line, or "Thinking" while it has none:
        /// `presentation::step_label`.
        line: String,
        /// The whole of it, as Markdown.
        text: String,
    },
    /// A tool call.
    Tool(ToolStep),
}

/// A tool call, as its step shows it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ToolStep {
    /// Named destination of an unfinished or cancelled session message.
    pub recipient: Option<crate::MessageContact>,
    /// The entry it is.
    pub entry: u32,
    /// The call in one line, such as `read_file(README.md)` or the command
    /// it runs, cut at a line break: `presentation::step_label`.
    pub line: String,
    /// The whole label, where the line may cut it short, as a command's
    /// often is: `presentation::full_title`.
    pub title: Option<String>,
    /// Its icon: `Lead::of`.
    pub lead: Lead,
    /// Where it is in its life.
    pub status: ToolState,
    /// Short facts about it: its card's.
    pub facts: Vec<ToolFact>,
    /// What opens under its line: its card's body, or, for a call without
    /// a card, its text output.
    pub body: ToolBody,
    /// The files it changed, each as a patch.
    pub diffs: Vec<FileDiff>,
    /// The images it returned, in order, as `read_file` returns one it
    /// reads.
    pub images: Vec<ImageRef>,
    /// Output the daemon left out for its size, which the app doesn't
    /// fetch yet. A bridge's daemon leaves none out.
    pub deferred: Vec<DeferredOutput>,
    /// Whether it opens to anything: `presentation::has_details`, or
    /// images, as rho-ui's desktop has it.
    pub has_details: bool,
}

/// What opens under a tool call's line: rho-ui-core's `ToolBody`.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ToolBody {
    /// Nothing.
    None,
    /// Output, verbatim.
    Text {
        /// The output.
        text: String,
    },
    /// Markdown, such as a message from an agent.
    Markdown {
        /// The Markdown.
        text: String,
    },
    /// Source code, such as a script or a file being written.
    Code {
        /// What to highlight it as: a syntax name or file extension, such
        /// as `python` or `rs`.
        language: String,
        /// The code.
        text: String,
    },
    /// What a search found, file by file.
    Search {
        /// Its lines.
        lines: Vec<SearchLine>,
    },
}

/// One line of a search's results: rho-ui-core's `SearchLine`.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SearchLine {
    /// A file the lines after it are in.
    File {
        /// Its path.
        path: String,
    },
    /// A matching line.
    Hit {
        /// Its line number in the file.
        line: u32,
        /// The line, without its indentation.
        text: String,
        /// Where the search's pattern matches `text`.
        matches: Vec<TextRange>,
    },
    /// Anything else rho says, such as `... +4 more in this file`.
    Note {
        /// What it says.
        text: String,
    },
}

/// Part of a text, as UTF-8 byte offsets: `start..end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TextRange {
    /// The first byte.
    pub start: u32,
    /// One past the last byte.
    pub end: u32,
}

/// One changed file.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FileDiff {
    /// The file; a moved file's new path.
    pub path: String,
    /// The change, as a patch in git format.
    pub patch: String,
}

/// Output of a tool call the daemon left out for its size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct DeferredOutput {
    /// What it was.
    pub kind: OutputKind,
    /// Its size.
    pub bytes: u64,
}

/// How long a turn took, as the desktop says it: "850ms", "4.2s", "38s",
/// "1m 20s", "2h 5m".
#[uniffi::export]
pub fn took_text(took: Duration) -> String {
    presentation::took(took)
}

/// How long a running turn has run, in whole seconds so it ticks once a
/// second: "0s", "38s", "1m 20s".
#[uniffi::export]
pub fn running_text(elapsed: Duration) -> String {
    presentation::running(elapsed)
}

// rho-ui-core's types that cross the FFI as themselves, restated for
// UniFFI as `event.rs` says. The docs are rho-ui-core's, word for word.

/// What a tool call does, as rho classes it.
#[uniffi::remote(Enum)]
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
    Other,
}

/// One fact about a tool call.
#[uniffi::remote(Enum)]
pub enum ToolFact {
    /// Lines the call added and removed.
    Changed {
        /// Lines added.
        added: u64,
        /// Lines removed.
        removed: u64,
    },
    /// A short result for the call's line, such as `32 lines`,
    /// `13 matches in 2 files` or `exit 1`.
    Stat(String),
    /// A remark for under the line, such as the command a process runs or
    /// an item of a checklist.
    Note(String),
    /// What went wrong.
    Error(String),
}

/// A kind of action a [`Summary`] names.
#[uniffi::remote(Enum)]
pub enum Lead {
    /// Working with other sessions: calls that name the session they acted
    /// on ([`ToolCall::session`]), counted by session.
    Sessions,
    /// Tool calls of a kind, counted by call; reads by the file each names,
    /// a read that names none as a file of its own.
    Tool(ToolKind),
}

/// A finished work row in one line.
#[uniffi::remote(Record)]
pub struct Summary {
    /// As T3 Code words it: "Ran 3 commands and read 2 files".
    pub text: String,
    /// The first kind of action named, for an icon; `None` for thoughts.
    pub lead: Option<Lead>,
}

/// What a [`Deferred`](rho_ui_core::Deferred) item was.
#[uniffi::remote(Enum)]
pub enum OutputKind {
    /// Output text, such as a command's.
    Text,
    /// An image the tool produced.
    Image,
    /// A file change.
    Diff,
}

/// What a [`Notice`] asks of the reader, least first.
#[uniffi::remote(Enum)]
pub enum Urgency {
    /// Progress, or work stopped on purpose: safe to fold away.
    Routine,
    /// Worth a look: finished work, a pull request that moved.
    Notable,
    /// A question waits, or something failed that needs a fix.
    NeedsYou,
}

/// How a [`Notice`], or one event it tells of, reads, as rho's tone says:
/// the color it shows in. What it asks of the reader is its [`Urgency`].
#[uniffi::remote(Enum)]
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

// A session's ID: the string the app opens a session by.
uniffi::custom_type!(SessionId, String, {
    remote,
    lower: |id| id.as_str().to_owned(),
    try_lift: |text| Ok(SessionId::from(text.as_str())),
});

// A daemon's ID: the string a linked machine names itself by.
uniffi::custom_type!(DaemonId, String, {
    remote,
    lower: |id| id.as_str().to_owned(),
    try_lift: |text| DaemonId::new(text).map_err(Into::into),
});

/// Who wrote a user message the person did not, as the daemon says. A
/// daemon from before it says so marks no message.
#[uniffi::remote(Enum)]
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
#[uniffi::remote(Record)]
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

/// One message from Discord inside an [`Asked`].
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct DiscordChatLine {
    /// Rho identified the writer by account, never by display name.
    pub owner: bool,
    /// The name of whoever wrote it, as it was then.
    pub name: String,
    /// Its text.
    pub text: String,
    /// Whether a bot wrote it, or a webhook, which takes any name.
    pub bot: bool,
    /// The writer's global Discord CDN picture.
    pub avatar_url: Option<String>,
    /// The writer's picture for this server.
    pub member_avatar_url: Option<String>,
}

impl From<DiscordMessage> for DiscordChatLine {
    fn from(msg: DiscordMessage) -> Self {
        let valid = |url: &String| rho_ui_core::discord::is_avatar_url(url);
        Self {
            owner: msg.owner,
            name: msg.name,
            text: msg.text,
            bot: msg.bot,
            avatar_url: msg.avatar_url.filter(valid),
            member_avatar_url: msg.member_avatar_url.filter(valid),
        }
    }
}

uniffi::custom_type!(DiscordMessage, DiscordChatLine, {
    remote,
    lower: |msg| msg.into(),
    try_lift: |line| {
        let mut msg = DiscordMessage::new(line.name, line.text, line.bot);
        msg.owner = line.owner;
        msg.avatar_url = line.avatar_url;
        msg.member_avatar_url = line.member_avatar_url;
        Ok(msg)
    },
});

/// Why rho wrote a user message.
#[uniffi::remote(Enum)]
pub enum RhoNotice {
    /// It continues a turn a daemon restart cut short.
    Restart,
    /// It tells the session of something that happened outside its turns.
    Notification,
    /// A reason a newer daemon gives; still rho's.
    Other,
}

/// Why a turn asks the provider again.
#[uniffi::remote(Enum)]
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

impl TimelineRow {
    /// `row`, under the rows `above` it, from `entries`, its models named
    /// by `names`.
    pub(crate) fn of(
        row: &Row,
        above: &[Row],
        entries: &[Entry],
        base: usize,
        names: &ModelNames,
    ) -> Self {
        match row {
            Row::Message(ix) => Self::message(*ix, above, entries, base, names),
            Row::Work(run) => Self::Work(WorkRow::of(
                base + run.start,
                entries.get(run.clone()).unwrap_or_default(),
            )),
        }
    }

    /// The row of message `entry`, entry `ix`. A row built before the
    /// session's entries were rewound, as for a replay, may outlive its
    /// entry until the replay catches up: it shows as an empty notice.
    fn message(
        ix: usize,
        above: &[Row],
        entries: &[Entry],
        base: usize,
        names: &ModelNames,
    ) -> Self {
        let at = index(base + ix);
        match entries.get(ix) {
            Some(Entry::User(message)) => Self::User {
                entry: at,
                text: message.text().to_owned(),
                images: image::attached(base + ix, message),
                files: image::file_names(message),
                origin: message.origin().cloned(),
            },
            Some(Entry::Agent(message)) => Self::Agent {
                entry: at,
                text: message.text().to_owned(),
            },
            Some(Entry::Notice(notice)) => Self::Notice {
                entry: at,
                lines: lines(notice),
                detail: detail(notice).map(str::to_owned),
            },
            Some(Entry::Compaction(compaction)) => Self::Compaction {
                entry: at,
                before: compaction.before.messages,
                after: compaction.after.messages,
            },
            Some(Entry::Handoff(handoff)) => Self::Handoff(HandoffRow::of(
                base + ix,
                handoff,
                &entries[ix + 1..],
                names,
            )),
            Some(Entry::Child(child)) => events::child(at, child),
            Some(Entry::Wake(wake)) => events::wake(at, wake, entries, above),
            Some(Entry::Surface(shown)) => Self::Surface {
                entry: at,
                surface: shown.surface().to_owned(),
                call: shown.call().to_owned(),
            },
            Some(step @ Entry::Tool(tool)) => {
                use rho_ui_core::SentMessage;
                let (to, delivered) = match tool.sent() {
                    Some(SentMessage::To(id)) => (Some(id), true),
                    Some(SentMessage::Failed(id)) => (id, false),
                    None => return Self::Work(WorkRow::of(base + ix, std::slice::from_ref(step))),
                };
                Self::Sent {
                    entry: at,
                    to: to.map(|id| id.as_str().to_owned()),
                    text: step.said().unwrap_or_default().to_owned(),
                    recipient_name: crate::client::conversation::name(tool),
                    delivered,
                }
            }
            Some(step @ Entry::Thought(_)) => {
                Self::Work(WorkRow::of(base + ix, std::slice::from_ref(step)))
            }
            None => Self::Notice {
                entry: at,
                lines: Vec::new(),
                detail: None,
            },
        }
    }
}

// rho-ui-core: a card's rows are rho-ui's (`rail.rs`, `Card::of_notice`),
// restated here: asked for as `Notice::lines`, for both clients.
/// `notice`'s lines, as rho-ui's rail's `Card::of_notice` makes them: one
/// per event it tells of, each as urgent and in the tone rho says of it,
/// or its title alone from a rho that doesn't say.
fn lines(notice: &Notice) -> Vec<NoticeLine> {
    let items = notice.items().iter().map(|item| {
        NoticeLine::new(
            &item.text,
            notice.item_urgency(item),
            notice.tone(),
            Some(&item.subject),
        )
    });
    let lines: Vec<NoticeLine> = items.collect();
    if lines.is_empty() {
        return vec![NoticeLine::new(
            notice.title(),
            notice.urgency(),
            notice.tone(),
            None,
        )];
    }
    lines
}

// rho-ui-core: a card's Markdown opens with rho's routing line,
// "<session> → parent · <session>", which the typed card's own body
// (`display`'s `markdown_body`) leaves out; rho-ui-core keeps that body only
// for a child's card that absorbs it. Until it gives every card its body,
// the line goes here, where it names the session the card is about.
/// `notice`'s body, without the routing line a card about a session opens
/// with: the session's id, sent to its starter.
fn detail(notice: &Notice) -> Option<&str> {
    let detail = notice.description()?;
    let body = notice
        .items()
        .iter()
        .find_map(|item| match &item.subject {
            NotificationSubject::Session { id } => without_routing(detail, id.as_str()),
            _ => None,
        })
        .unwrap_or(detail);
    Some(body).filter(|body| !body.trim().is_empty())
}

/// `detail` past its first line, when that line routes it from session
/// `id`: `<id> → …`.
fn without_routing<'a>(detail: &'a str, id: &str) -> Option<&'a str> {
    let (first, rest) = detail.split_once('\n').unwrap_or((detail, ""));
    first
        .strip_prefix(id)
        .is_some_and(|after| after.starts_with(" → "))
        .then(|| rest.trim_start_matches('\n'))
}

/// A work run can grow across the join. A wake can gain an explanation
/// through an initial run of cards and messages from other sessions.
pub(crate) fn joined_rows(rows: &[Row], entries: &[Entry]) -> usize {
    if matches!(rows.first(), Some(Row::Work(_))) {
        return 1;
    }
    let rail = rows
        .iter()
        .take_while(|row| railed(row, entries).is_some())
        .count();
    if matches!(rows.get(rail), Some(Row::Message(ix)) if matches!(entries.get(*ix), Some(Entry::Wake(_))))
    {
        return rail + 1;
    }
    0
}

fn railed(row: &Row, entries: &[Entry]) -> Option<bool> {
    match row {
        Row::Message(ix) => match entries.get(*ix) {
            Some(Entry::Notice(notice)) => Some(notice.is_card()),
            Some(Entry::User(message)) if message.origin().is_some() => Some(false),
            _ => None,
        },
        Row::Work(_) => None,
    }
}

// rho-ui-core: whether a wake is explained is rho-ui's
// (`transcript.rs`, `is_explained_wake`, over `rail.rs`'s `Railed`),
// restated here: asked for on rho-ui-core's `Timeline`.
/// Whether a card in the run of rail rows right above a wake, `above`'s
/// last rows, says why rho went on: rho-ui's `is_explained_wake`. The run
/// holds notices and the messages someone other than the person sent; a
/// plain notice says nothing of why rho went on.
fn explained(above: &[Row], entries: &[Entry]) -> bool {
    above
        .iter()
        .rev()
        .map_while(|row| railed(row, entries))
        .any(|explains| explains)
}

impl WorkRow {
    /// The row of `run`, the entries from `start` on.
    fn of(start: usize, run: &[Entry]) -> Self {
        Self {
            entry: index(start),
            steps: run
                .iter()
                .enumerate()
                .filter_map(|(offset, entry)| Some(WorkStep::of(start + offset, entry.as_step()?)))
                .collect(),
            summary: summary(run),
            worst_ending: worst_ending(run).and_then(|status| match status {
                ToolStatus::Failed => Some(BadEnding::Failed),
                ToolStatus::Cancelled => Some(BadEnding::Cancelled),
                ToolStatus::Pending | ToolStatus::Running | ToolStatus::Done => None,
            }),
        }
    }
}

impl WorkStep {
    fn of(ix: usize, step: Step<'_>) -> Self {
        let line = presentation::step_label(step);
        match step {
            Step::Thought(thought) => Self::Thought {
                entry: index(ix),
                line,
                text: thought.text().to_owned(),
            },
            Step::Tool(tool) => Self::Tool(ToolStep::of(ix, line, tool)),
        }
    }
}

impl ToolStep {
    fn of(ix: usize, line: String, tool: &ToolCall) -> Self {
        // A call without a card shows its text output, as the model read
        // it.
        let body = tool
            .card()
            .map_or_else(|| ToolBody::output(tool), |card| ToolBody::of(card.body()));
        let images = image::returned(ix, tool);
        Self {
            entry: index(ix),
            line,
            recipient: tool
                .intended_recipient()
                .filter(|_| {
                    matches!(
                        tool.status(),
                        ToolStatus::Pending | ToolStatus::Running | ToolStatus::Cancelled
                    )
                })
                .map(|id| crate::MessageContact {
                    id: id.as_str().to_owned(),
                    name: crate::client::conversation::name(tool),
                }),
            title: presentation::full_title(tool).map(str::to_owned),
            lead: Lead::of(tool),
            status: ToolState::of(tool.status()),
            facts: tool
                .card()
                .map_or_else(Vec::new, |card| card.facts().to_vec()),
            body,
            diffs: presentation::shown_patches(tool)
                .map(|(path, patch)| FileDiff {
                    path: path.display().to_string(),
                    patch: patch.to_owned(),
                })
                .collect(),
            deferred: presentation::shown_deferred(tool)
                .map(|deferred| DeferredOutput {
                    kind: deferred.kind(),
                    bytes: deferred.bytes(),
                })
                .collect(),
            // rho-ui-core: `has_details` counting a call's images, which
            // rho-ui's desktop adds itself (`work.rs`).
            has_details: presentation::has_details(tool) || !images.is_empty(),
            images,
        }
    }
}

impl ToolBody {
    /// The text output a call without a card shows, joined.
    fn output(tool: &ToolCall) -> Self {
        let texts: Vec<&str> = presentation::shown_texts(tool).collect();
        if texts.is_empty() {
            Self::None
        } else {
            Self::Text {
                text: texts.join("\n"),
            }
        }
    }

    fn of(body: &CardBody) -> Self {
        match body {
            CardBody::None | CardBody::Diff(_) => Self::None,
            CardBody::Text(text) => Self::Text { text: text.clone() },
            CardBody::Markdown(text) => Self::Markdown { text: text.clone() },
            CardBody::Code { language, text } => Self::Code {
                language: language.clone(),
                text: text.clone(),
            },
            CardBody::Search(lines) => Self::Search {
                lines: lines.iter().map(SearchLine::of).collect(),
            },
        }
    }
}

impl SearchLine {
    fn of(line: &rho_ui_core::SearchLine) -> Self {
        use rho_ui_core::SearchLine as Line;
        match line {
            Line::File(path) => Self::File { path: path.clone() },
            Line::Hit {
                line,
                text,
                matches,
            } => Self::Hit {
                line: *line,
                text: text.clone(),
                matches: matches
                    .iter()
                    .map(|range| TextRange {
                        start: index(range.start),
                        end: index(range.end),
                    })
                    .collect(),
            },
            Line::Note(text) => Self::Note { text: text.clone() },
        }
    }
}

/// `range` of rows.
pub(crate) fn span(range: Range<usize>) -> RowSpan {
    RowSpan {
        start: index(range.start),
        end: index(range.end),
    }
}

/// An index or count for the app, which a session never outgrows.
pub(crate) fn index(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::{without_routing, NoticeLine, NoticeTone, NotificationSubject, Urgency};

    #[test]
    fn only_a_process_subject_marks_a_command() {
        let text = "Completed · set -e;\nprint tally";
        let line = |subject| NoticeLine::new(text, Urgency::Notable, NoticeTone::Success, subject);
        let process = NotificationSubject::Process { id: "p".to_owned() };
        let workflow = NotificationSubject::Workflow {
            run: "w".to_owned(),
        };
        let command = line(Some(&process));
        assert!(command.is_process);
        assert_eq!(command.text, text);
        assert!(!line(Some(&workflow)).is_process);
        assert!(!line(None).is_process);
    }

    /// A card about a session opens with rho's routing line, which names
    /// the session by its id: its body starts after it. A body that opens
    /// otherwise, as one routed from elsewhere, stays whole.
    #[test]
    fn a_reports_body_leaves_out_its_routing_line() {
        let id = "7e50be2f-3e29-42e6-9750-be2a3260604e";
        let detail = format!("{id} → parent · {id}\n**Where it stands:** green.");
        assert_eq!(
            without_routing(&detail, id),
            Some("**Where it stands:** green.")
        );
        assert_eq!(without_routing("github → session\nMerged.", id), None);
        assert_eq!(without_routing(&format!("{id} is done.\nMore."), id), None);
    }
}
