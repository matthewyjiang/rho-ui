//! The session list as the app takes it: records of rho-ui-core's
//! [`SessionList`] laid out in sections ([`SessionListing`]), and the
//! conversion that lays it out.

use std::collections::HashMap;

use rho_ui_core::{
    session_list::{
        shelf, AskLine, BotSeat, Check, Counts, Fold, Item, Named, Note, Origin, Part, PrState,
        Progress, Rollup, Row, Says, Section, SectionLine, SessionList, Status, Stream, StreamKind,
        SHELF_PAGE,
    },
    Kind, PullRequestState, PullRequestSummary, RunEnd, SessionKey, SessionPullRequests,
};

use super::moves::{self, SessionMove};
use crate::bot::BotFace;

/// The session list as the app draws it: its sections, in order, and the
/// sessions their lines point at.
#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct SessionListing {
    /// What the list shows, top to bottom, as rho-ui's sidebar lays it
    /// out: leads, the active sessions, then each shelf.
    pub sections: Vec<ListSection>,
    /// Every listed session, whatever the search, the filter and the folds
    /// show, but the subagents the list hides: [`ListItem`]s point into
    /// it.
    pub rows: Vec<ListRow>,
}

/// Leads, active sessions or one of the shelves.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ListSection {
    /// Stable section identity across list refreshes.
    pub id: String,
    /// What heads it, if anything.
    pub header: Option<SectionHeader>,
    /// What it shows, in order.
    pub lines: Vec<ListLine>,
}

/// What heads a section.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SectionHeader {
    /// The header over the active leads, which come first; it folds their
    /// cards.
    Leads {
        /// The leads the search and the filter show.
        count: u32,
        /// Those whose family waits for the person.
        waiting: u32,
        /// The others whose own turn ended since a person last saw it.
        done: u32,
        /// Whether their cards show.
        fold: ListFold,
        /// What a tap on it toggles.
        toggle: ListToggle,
    },
    /// The header over the active sessions that follow the leads.
    Sessions,
    /// A shelf's header: it opens and folds the shelf.
    Shelf {
        /// Which.
        shelf: Part,
        /// What it says, as rho-ui-core's `Part::label` words it.
        label: String,
        /// The families on it the search and the filter show.
        count: u32,
        /// Whether it shows its sessions.
        fold: ListFold,
        /// What a tap on it toggles.
        toggle: ListToggle,
    },
}

/// One line of a section, under an ID that stays as the list changes.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ListLine {
    /// Unique in the listing: what it is, and the session it is of.
    pub id: String,
    /// What it shows.
    pub item: ListItem,
}

/// One session in the list.
#[expect(
    clippy::struct_excessive_bools,
    reason = "the row is a UniFFI view model; pinned, away, heard-only and finished are independent row states"
)]
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ListRow {
    /// The machine it runs on, as the app named it in
    /// [`crate::Machine::id`].
    pub machine: String,
    /// The session's ID on that machine's daemon.
    pub id: String,
    /// rho's title for it, or until it has one, "Untitled".
    pub title: String,
    /// The title as a child's line and a workstream show it, without the
    /// Markdown a first prompt may open with.
    pub plain_title: String,
    /// The projects it works in, by folder name: its own folder, or a
    /// lead's projects; none for a lead given none.
    pub projects: Vec<String>,
    /// Root of the first project on this machine, used for its badge.
    pub first_project_root: Option<String>,
    /// [`Self::projects`] in words, as rho-ui's sidebar names them: one
    /// alone, two as `rho-ui + rho`, more as `rho-ui + 2 more`; empty with
    /// none.
    pub project_names: String,
    /// What it is doing, as its row says it at its right; `None` when the
    /// row says only its age.
    pub status: Option<Mark>,
    /// The person pinned it: it stays on top of the active list.
    pub pinned: bool,
    /// When a snoozed session wakes, or woke, in Unix seconds.
    pub wakes: Option<i64>,
    /// Under a session that started it, it is settled or snoozed apart
    /// from that one's family: its line is muted.
    pub away: bool,
    /// Only a machine rho doesn't reach lists it, through one it does:
    /// its row shows what was last heard, but opens nothing.
    pub heard_only: bool,
    /// rho or the person marked it Done, and nothing ran since: as a
    /// workstream, its line is muted.
    pub finished: bool,
    /// When it last changed, in Unix seconds; `None` when unknown.
    pub updated: Option<i64>,
    /// The moves its row offers, as rho-ui's sidebar offers them: a pin or
    /// an unpin, the snoozes, then Settle or Restore. No snooze, Settle or
    /// Restore while it, or its family, is busy or pinned, and nothing for
    /// one its daemon saved nothing of.
    pub moves: Vec<SessionMove>,
    /// What the machine that started it last heard of it, when a session
    /// of another machine started it: rho-ui's sidebar tags such a row with
    /// the machine it runs on, "on mac", by the app's name for
    /// [`Self::machine`], else this one's, and says when the two machines
    /// were unlinked.
    pub heard: Option<Heard>,
    /// Where it came from, when a linked machine started it for an outside
    /// agent there, such as an MCP client: rho-ui's sidebar tags such a
    /// row "from node0 · grok" while it folds under nothing.
    pub origin: Option<SessionOrigin>,
    /// Whether this row belongs to a machine's bot: its pinned private chat
    /// (with face) or a Discord channel session folded under it.
    pub bot: Option<ListBotKind>,
}

/// How a session list row belongs to a machine's bot.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ListBotKind {
    /// The bot's pinned private chat row at the head of the list.
    Chat {
        /// The bot's selected face.
        face: BotFace,
        /// Custom portrait, when supplied.
        look: Option<crate::BotLook>,
        /// The selected bot on a machine that supports several.
        id: Option<String>,
        /// The bot needs attention or left an unread message.
        unread: bool,
        /// True when the chat has never been opened (`id == "bot:"`) and
        /// opens through `Client::open_bot`.
        stand_in: bool,
    },
    /// A Discord channel session folded under the bot's row.
    Channel {
        /// Channel id when the row stands in and opens through
        /// `Client::open_bot_channel`; `None` when the session opens directly.
        open_channel_id: Option<String>,
        /// Bot to open the channel through on a multi-bot daemon.
        owner: Option<String>,
    },
}

/// What the machine whose session started a session on another machine
/// last heard of it: rho-ui-core's `session_list::Heard`, whose `only` is
/// [`ListRow::heard_only`].
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Heard {
    /// What the starting machine calls the session's machine.
    pub machine: String,
    /// Since when, in Unix seconds, the starting machine hears no more of
    /// it, as the two machines were unlinked; `None` while they are linked.
    pub detached_since: Option<i64>,
}

/// Where a session a linked machine started for an outside agent there
/// came from: rho-ui-core's `session_list::Origin`.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SessionOrigin {
    /// The machine that started it, as the app names it
    /// ([`crate::Machine::id`]); for one the app reaches only through a
    /// link, an id that names none of the app's machines.
    pub machine: String,
    /// The name that machine's daemon gave itself as the app connected to
    /// it; `None` for one the app hasn't reached.
    pub name: Option<String>,
    /// The name of the MCP server token the agent called with, if that
    /// machine named it: a label, never a credential.
    pub via: Option<String>,
}

impl SessionOrigin {
    fn of(origin: Origin) -> Self {
        let Origin {
            machine, name, via, ..
        } = origin;
        Self {
            machine: machine.as_str().to_owned(),
            name: name.as_deref().map(str::to_owned),
            via: via.as_deref().map(str::to_owned),
        }
    }
}

/// What a row or a workstream says it is doing: a kind for its icon and
/// color, and the desktop's word for it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Mark {
    /// Which, for its icon and color.
    pub kind: MarkKind,
    /// How far a workstream got, before `word` as rho-ui's rollup line
    /// shows it: "2 of 4 merged", "#320"; `None` for a session's own
    /// status, and for a workstream whose pull requests weren't read yet.
    pub progress: Option<String>,
    /// The state of the one pull request `progress` names, unless `word`
    /// already says how it stands.
    pub state: Option<MarkKind>,
    /// How the checks of the pull requests `progress` counts stand, unless
    /// `word` already says that.
    pub check: Option<Check>,
    /// As rho-ui says it: "Needs you", "Queued · 2 ahead", "Failed"; empty
    /// when nothing of its own session says anything.
    pub word: String,
    /// What presses most among the sessions under this row, as rho-ui's
    /// rollup line shows it: "1 needs you", "2 working"; `None` when none.
    pub under: Option<UnderMark>,
}

/// What a row says of the sessions under its own, in an Agents tab.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct UnderMark {
    /// Which, for its icon and color.
    pub kind: MarkKind,
    /// What presses most: "1 needs you", "2 failed", "1 done", "2 working".
    pub word: String,
}

/// What a [`Mark`] says, as rho-ui draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum MarkKind {
    /// It, or a session under it, waits for the person.
    NeedsYou,
    /// Its runtime couldn't restore the conversation.
    CantRestore,
    /// A turn runs.
    Working,
    /// It asks the session that started it.
    Asking,
    /// No turn runs, but background work it waits on does.
    Waiting,
    /// It waits for a slot in a concurrency budget.
    Queued,
    /// Its agent watches a pull request.
    Watching,
    /// Its turn ended since a person last saw it; or a workstream rho or
    /// the person marked Done.
    Done,
    /// A subagent's run finished by itself.
    Finished,
    /// A subagent's run failed.
    Failed,
    /// Someone stopped a subagent's run.
    Stopped,
    /// A worker's pull request merged.
    Merged,
    /// An open pull request's checks fail.
    CiFailing,
    /// An open pull request's checks run.
    CiRunning,
    /// Open pull requests' checks pass.
    CiPassed,
    /// Open pull requests' checks could not be read.
    CiUnknown,
    /// A pull request has merge conflicts.
    Conflicts,
    /// A pull request is ready to merge.
    Ready,
    /// A worker's pull request is a draft.
    Draft,
    /// A worker's pull request closed unmerged.
    Closed,
    /// A pull request is open, with no checks to say.
    Open,
    /// Nothing runs, and nothing else says anything.
    Idle,
}

/// Whether a fold, a shelf or the leads show what they hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ListFold {
    /// The person opened it.
    Open,
    /// Folded: a tap opens it.
    Closed,
    /// Held open by the search or the filter: a tap can't close it.
    Held,
}

/// Activity of the sessions represented by one inbox row. The only
/// requester indexes the same snapshot's rows; otherwise open Agents.
#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct InboxActivity {
    /// Sessions waiting for the person, excluding the parent.
    pub waiting: u32,
    /// The sole waiting session, if any.
    pub only_request: Option<u32>,
    /// Conversations the runtime cannot restore.
    pub lost: u32,
    /// Pull requests with failing checks.
    pub failing: u32,
    /// Working streams of a lead, or working agents of another session.
    pub working: u32,
    /// Merged linked pull requests.
    pub merged: u32,
    /// Distinct pull requests linked across active workstreams.
    pub total: u32,
}

/// One visible line in the inbox or a shelf.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ListItem {
    /// A lead representing its tree.
    Lead {
        /// Index in the listing.
        row: u32,
        /// Activity across its workstreams.
        activity: InboxActivity,
    },
    /// An active session.
    Session {
        /// Index in the listing.
        row: u32,
        /// Its agents, when it has any.
        activity: Option<InboxActivity>,
        /// Discord channel sessions folded under a bot row; empty for other
        /// sessions.
        channels: Vec<u32>,
    },
    /// A snoozed or settled session.
    Shelved {
        /// Index in the listing.
        row: u32,
    },
    /// The next page of a shelf.
    More {
        /// Rows the next page adds.
        count: u32,
        /// Action to fetch the page.
        toggle: ListToggle,
    },
}

/// What a tap on the list opens, folds or pages.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ListToggle {
    /// Open or close the leads section.
    Leads,
    /// A shelf, by its header.
    Shelf {
        /// Which.
        shelf: Part,
    },
    /// A shelf's next page.
    More {
        /// Which.
        shelf: Part,
    },
}

/// rho-ui-core's, which the app sees as it is.
#[uniffi::remote(Enum)]
pub enum Part {
    /// The active list, which shows each session in full.
    Active,
    /// At work without the user, or so when its machine's daemon went away.
    Working,
    /// Snoozed until a time.
    Snoozed,
    /// Settled, by the person's mark or a long quiet.
    Settled,
}

/// rho-ui-core's, which the app sees as it is.
#[uniffi::remote(Enum)]
pub enum StreamKind {
    /// An orchestrator, which starts a worker per pull request; or any
    /// session the lead started that started others.
    Orchestrator,
    /// A worker the lead started itself, for one pull request.
    Worker,
}

/// rho-ui-core's, which the app sees as it is.
#[uniffi::remote(Enum)]
pub enum Check {
    /// One failed.
    Failing,
    /// Some still run.
    Running,
    /// All passed.
    Passed,
    /// The forge couldn't tell, or a value a newer rho sends.
    Unknown,
}

/// `list`'s sections and rows as the app takes them.
pub(super) fn listing<'a>(
    list: &SessionList,
    named: impl Fn(Kind, Option<usize>, &[usize]) -> Named<'a>,
    pull_requests: &HashMap<SessionKey, SessionPullRequests>,
) -> SessionListing {
    let mut index: HashMap<&SessionKey, u32> = HashMap::new();
    let mut rows: Vec<ListRow> = Vec::new();
    for row in list.rows() {
        index_row(list, row, &named, &mut index, &mut rows);
    }
    // Stand-in bot rows (id "bot:") and bot channel rows not yet saved are
    // filtered out of `list.rows()`; ensure every visible item and bot
    // channel child is indexed.
    for &item in list.items() {
        if let Item::Lead(ix) | Item::Session(ix) | Item::Shelved(ix) = item {
            let row = list.row_at(ix);
            index_row(list, row, &named, &mut index, &mut rows);
            if row.bot.is_some() {
                for child in list.children_of(&row.id) {
                    index_row(list, child, &named, &mut index, &mut rows);
                }
            }
        }
    }
    SessionListing {
        sections: sections(list, &index, pull_requests),
        rows,
    }
}

fn index_row<'l, 'a>(
    list: &'l SessionList,
    row: &'l Row,
    named: &impl Fn(Kind, Option<usize>, &[usize]) -> Named<'a>,
    index: &mut HashMap<&'l SessionKey, u32>,
    rows: &mut Vec<ListRow>,
) {
    if !index.contains_key(&row.id) {
        let ix = count(rows.len());
        index.insert(&row.id, ix);
        rows.push(list_row(list, row, named));
    }
}

/// Each header starts a section. Without leads the first session has no header.
fn sections(
    list: &SessionList,
    index: &HashMap<&SessionKey, u32>,
    pull_requests: &HashMap<SessionKey, SessionPullRequests>,
) -> Vec<ListSection> {
    fn start(sections: &mut Vec<ListSection>, id: String, header: Option<SectionHeader>) {
        sections.push(ListSection {
            id,
            header,
            lines: Vec::new(),
        });
    }
    let mut sections: Vec<ListSection> = Vec::new();
    for &item in list.items() {
        let header = match item {
            Item::Section(line) if line.section == Section::Leads => {
                Some(("leads".to_owned(), leads_header(line)))
            }
            Item::Section(_) => Some(("sessions".to_owned(), SectionHeader::Sessions)),
            Item::Header(shelf) => Some((
                format!("shelf-{}", shelf.label().to_lowercase()),
                SectionHeader::Shelf {
                    shelf,
                    label: shelf.label().to_owned(),
                    count: count(list.count(shelf)),
                    fold: list_fold(list.shelf_fold(shelf)),
                    toggle: ListToggle::Shelf { shelf },
                },
            )),
            _ => None,
        };
        if let Some((id, header)) = header {
            start(&mut sections, id, Some(header));
            continue;
        }
        let Some(line) = line(list, item, index, pull_requests) else {
            continue;
        };
        let bot = matches!(item, Item::Session(ix) if list.row_at(ix).bot.is_some());
        if sections.is_empty() {
            let id = if bot { "bots" } else { "sessions" };
            start(&mut sections, id.to_owned(), None);
        } else if !bot && sections.last().is_some_and(|section| section.id == "bots") {
            start(&mut sections, "sessions".to_owned(), None);
        }
        if let Some(last) = sections.last_mut() {
            last.lines.push(line);
        }
    }
    sections
}

fn leads_header(line: SectionLine) -> SectionHeader {
    SectionHeader::Leads {
        count: count(line.count),
        waiting: count(line.waiting),
        done: count(line.done),
        fold: list_fold(line.fold),
        toggle: ListToggle::Leads,
    }
}

fn list_fold(fold: Fold) -> ListFold {
    match fold {
        Fold::Open => ListFold::Open,
        Fold::Closed => ListFold::Closed,
        Fold::Showing => ListFold::Held,
    }
}

pub(super) fn list_row<'a>(
    list: &SessionList,
    row: &Row,
    named: &impl Fn(Kind, Option<usize>, &[usize]) -> Named<'a>,
) -> ListRow {
    let mut projects: Vec<String> = Vec::new();
    let folders = named(row.kind, Some(row.workspace), &row.added);
    let first_project_root = folders
        .first()
        .and_then(|(_, root)| root.to_str())
        .map(str::to_owned);
    for (name, _) in folders {
        // Two checkouts of one project are one project.
        if !projects.iter().any(|known| known == name) {
            projects.push(name.to_owned());
        }
    }
    ListRow {
        machine: row.id.machine.as_str().to_owned(),
        id: row.id.id.as_str().to_owned(),
        title: row.title().to_string(),
        plain_title: row.display_title().to_string(),
        first_project_root,
        project_names: project_names(&projects),
        projects,
        // A bot watches for as long as it lives: that says nothing about it.
        status: (row.status())
            .filter(|status| {
                !(matches!(status, Status::Watching) && (row.bot.is_some() || row.in_channel))
            })
            .map(status_mark),
        pinned: row.pinned.is_some(),
        wakes: shelf::wakes(row.mark),
        away: row.away(),
        heard_only: row.only_heard(),
        finished: row.finished(),
        updated: row.updated,
        moves: moves::moves(row),
        heard: row.heard.as_ref().map(|heard| Heard {
            machine: heard.machine.to_string(),
            detached_since: heard.detached_since,
        }),
        origin: list.origin(row).map(SessionOrigin::of),
        bot: bot_kind(list, row),
    }
}

fn bot_kind(list: &SessionList, row: &Row) -> Option<ListBotKind> {
    if let Some(face) = row.bot {
        return Some(ListBotKind::Chat {
            face: face.into(),
            look: list.chat_bot(row).and_then(crate::BotLook::of),
            id: row.bot_id.as_ref().map(|id| id.as_str().to_owned()),
            unread: list.bot_calls(row).is_some(),
            stand_in: matches!(row.opens_through_bot(), Some(BotSeat { channel: None, .. })),
        });
    }
    if row.is_channels() {
        let seat = row.opens_through_bot();
        return Some(ListBotKind::Channel {
            open_channel_id: seat.and_then(|seat| seat.channel.clone()),
            owner: seat
                .and_then(|seat| seat.owner.as_ref())
                .map(|id| id.as_str().to_owned()),
        });
    }
    None
}

/// A line's item `item`, its rows by `at`, under its ID; `None` for an
/// item that heads or ends a section, and for what the phone never lists:
/// drafts, which it makes none of, holders, which it gives the list none
/// of, and the gap the desktop stretches above the shelves.
fn line(
    list: &SessionList,
    item: Item,
    index: &HashMap<&SessionKey, u32>,
    pull_requests: &HashMap<SessionKey, SessionPullRequests>,
) -> Option<ListLine> {
    let at = |ix| index.get(&list.row_at(ix).id).copied();
    let key = |ix| line_key(list.row_at(ix));
    let (id, item) = match item {
        Item::Draft(_) | Item::Gap | Item::Section(_) | Item::Header(_) => return None,
        Item::Lead(ix) => {
            let summary = list.linked_lead_summary(ix, |id| pull_requests.get(id));
            let activity = InboxActivity {
                waiting: count(summary.waiting),
                only_request: summary
                    .only_request
                    .as_ref()
                    .and_then(|id| index.get(id).copied()),
                lost: count(summary.lost),
                failing: count(summary.failing),
                working: count(summary.working),
                merged: count(summary.merged),
                total: count(summary.total),
            };
            (
                format!("lead-{}", key(ix)),
                ListItem::Lead {
                    row: at(ix)?,
                    activity,
                },
            )
        }
        Item::Session(ix) => {
            let row = list.row_at(ix);
            let activity = list.agent_counts(&row.id).map(|counts| InboxActivity {
                waiting: count(counts.waiting),
                only_request: list
                    .only_request(&row.id)
                    .as_ref()
                    .and_then(|id| index.get(id).copied()),
                working: count(counts.working),
                ..InboxActivity::default()
            });
            let channels = if row.bot.is_some() {
                list.children_of(&row.id)
                    .filter(|child| child.is_channels())
                    .filter_map(|child| index.get(&child.id).copied())
                    .collect()
            } else {
                Vec::new()
            };
            (
                format!("session-{}", key(ix)),
                ListItem::Session {
                    row: at(ix)?,
                    activity,
                    channels,
                },
            )
        }
        Item::Shelved(ix) => (
            format!("shelved-{}", key(ix)),
            ListItem::Shelved { row: at(ix)? },
        ),
        Item::More(shelf) => (
            format!("more-{}", shelf.label().to_lowercase()),
            ListItem::More {
                count: count(list.held_back(shelf).min(SHELF_PAGE)),
                toggle: ListToggle::More { shelf },
            },
        ),
    };
    Some(ListLine { id, item })
}

fn status_mark(status: Status) -> Mark {
    let kind = match status {
        Status::Working(_) => MarkKind::Working,
        Status::NeedsYou(_) => MarkKind::NeedsYou,
        Status::Asking => MarkKind::Asking,
        Status::Background => MarkKind::Waiting,
        Status::Watching => MarkKind::Watching,
        Status::Done => MarkKind::Done,
        Status::Failed | Status::Ended(RunEnd::Failed) => MarkKind::Failed,
        Status::CantRestore => MarkKind::CantRestore,
        Status::Queued(_) => MarkKind::Queued,
        Status::Ended(RunEnd::Done) => MarkKind::Finished,
        Status::Ended(RunEnd::Stopped) => MarkKind::Stopped,
    };
    Mark {
        kind,
        progress: None,
        state: None,
        check: None,
        word: status.word().to_string(),
        under: None,
    }
}

/// `row`'s session as a line's ID names it: `<machine>/<session>`.
pub(super) fn line_key(row: &Row) -> String {
    format!("{}/{}", row.id.machine, row.id.id.as_str())
}

/// The request an ask line points at, as its line shows it.
pub(super) struct Asked {
    /// The line's ID: `ask-<machine>/<session>-<input>`.
    pub(super) id: String,
    /// The request, as the daemon numbered it.
    pub(super) input: u64,
    /// What it asks, as the agent wrote it.
    pub(super) question: String,
}

/// The request ask `line` points at; `None` for one its row no longer
/// has.
pub(super) fn asked(list: &SessionList, line: AskLine) -> Option<Asked> {
    let asker = list.row_at(line.row);
    let request = asker.asks.get(line.ask);
    debug_assert!(request.is_some(), "an ask the row has");
    let request = request?;
    let input = request.id().as_u64();
    Some(Asked {
        id: format!("ask-{}-{input}", line_key(asker)),
        input,
        question: request.title().to_owned(),
    })
}

/// Workstream `stream`'s line ID: `stream-<machine>/<session>`.
pub(super) fn stream_id(list: &SessionList, stream: &Stream) -> String {
    format!("stream-{}", line_key(list.row_at(stream.row)))
}

/// What workstream `stream` comes to, with its workers: rho-ui-core's
/// rollup of their states and pull requests, as the desktop's line reads
/// it.
pub(super) fn stream_mark(
    list: &SessionList,
    stream: &Stream,
    pull_requests: &HashMap<SessionKey, SessionPullRequests>,
) -> Mark {
    rollup_mark(list.linked_rollup(stream, |key| pull_requests.get(key)))
}

/// What `rollup` comes to on a row, as rho-ui's line reads it.
pub(super) fn rollup_mark(rollup: Rollup) -> Mark {
    let mut mark = match rollup.says {
        Some(Says::Status(status)) => status_mark(status),
        Some(Says::Note(note)) => note_mark(note),
        Some(Says::State(state)) => state_mark(state),
        None | Some(Says::Idle) => Mark {
            kind: MarkKind::Idle,
            progress: None,
            state: None,
            check: None,
            word: String::new(),
            under: None,
        },
    };
    mark.progress = rollup.progress.map(Progress::label);
    mark.state = rollup.state.and_then(pr_state_kind);
    mark.check = rollup.check;
    mark.under = rollup.under.and_then(under_mark);
    mark
}

fn pr_state_kind(state: PullRequestState) -> Option<MarkKind> {
    match state {
        PullRequestState::Open => Some(MarkKind::Open),
        PullRequestState::Draft => Some(MarkKind::Draft),
        PullRequestState::Merged => Some(MarkKind::Merged),
        PullRequestState::Closed => Some(MarkKind::Closed),
        _ => None,
    }
}

fn under_mark(counts: Counts) -> Option<UnderMark> {
    let (count, kind, one, many) = [
        (counts.waiting, MarkKind::NeedsYou, "needs you", "need you"),
        (counts.failed, MarkKind::Failed, "failed", "failed"),
        (counts.working, MarkKind::Working, "working", "working"),
    ]
    .into_iter()
    .find(|&(count, ..)| count > 0)?;
    let word = if count == 1 { one } else { many };
    Some(UnderMark {
        kind,
        word: format!("{count} {word}"),
    })
}

/// The summary of session `key`'s pull request in `pull_requests`:
/// its branch's, else the last linked one read, as rho-ui's sidebar marks
/// it.
// rho-ui-core: which pull request marks a session is rho-ui's
// (`pull_requests.rs`, `PullRequests::mark`), restated here.
pub(super) fn pr_summary<'a>(
    pull_requests: &'a HashMap<SessionKey, SessionPullRequests>,
    key: &SessionKey,
) -> Option<&'a PullRequestSummary> {
    let set = pull_requests.get(key)?;
    set.branch_pull_request().or_else(|| {
        set.linked
            .iter()
            .rev()
            .find_map(|linked| linked.summary.as_ref())
    })
}

/// What a rollup reads of session `key`'s pull request in `pull_requests`.
pub(super) fn pr_state(
    pull_requests: &HashMap<SessionKey, SessionPullRequests>,
    key: &SessionKey,
) -> Option<PrState> {
    let pr = pr_summary(pull_requests, key)?;
    Some(PrState::of(pr.id.number, Some(pr)))
}

fn note_mark(note: Note) -> Mark {
    let (kind, word) = match note {
        Note::Checks(Check::Failing) => (MarkKind::CiFailing, "CI failing"),
        Note::Checks(Check::Running) => (MarkKind::CiRunning, "CI running"),
        Note::Checks(Check::Passed) => (MarkKind::CiPassed, "CI passed"),
        Note::Checks(Check::Unknown) => (MarkKind::CiUnknown, "CI unknown"),
        Note::Conflicts => (MarkKind::Conflicts, "Conflicts"),
        Note::Ready => (MarkKind::Ready, "Ready to merge"),
    };
    Mark {
        kind,
        progress: None,
        state: None,
        check: None,
        word: word.to_owned(),
        under: None,
    }
}

fn state_mark(state: PullRequestState) -> Mark {
    let (kind, word) = match state {
        PullRequestState::Draft => (MarkKind::Draft, "Draft"),
        PullRequestState::Merged => (MarkKind::Merged, "Merged"),
        PullRequestState::Closed => (MarkKind::Closed, "Closed"),
        PullRequestState::Open => (MarkKind::Open, "Open"),
        _ => (MarkKind::Idle, "Unknown"),
    };
    Mark {
        kind,
        progress: None,
        state: None,
        check: None,
        word: word.to_owned(),
        under: None,
    }
}

// rho-ui-core: naming a session's projects together is rho-ui's
// (`project_stack::names`), restated here.
/// `projects` in words: one alone, two as `rho-ui + rho`, more as
/// `rho-ui + 2 more`; empty with none.
pub(super) fn project_names(projects: &[String]) -> String {
    match projects {
        [] => String::new(),
        [one] => one.clone(),
        [first, second] => format!("{first} + {second}"),
        [first, rest @ ..] => format!("{first} + {} more", rest.len()),
    }
}

/// A count for the app, which no list comes near overflowing.
pub(super) fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use rho_ui_core::{
        session_list::{Check, Counts, Note, Progress, Rollup, Says, Status},
        PullRequestState,
    };

    use super::{project_names, rollup_mark, Mark, MarkKind, UnderMark};

    /// A session's projects read as rho-ui's sidebar reads them: two by
    /// name, more counted, rather than a list cut off mid-word.
    #[test]
    fn projects_are_named_as_the_sidebar_names_them() {
        let named = |projects: &[&str]| {
            project_names(&projects.iter().map(|&p| p.to_owned()).collect::<Vec<_>>())
        };
        assert_eq!(named(&[]), "");
        assert_eq!(named(&["rho-ui"]), "rho-ui");
        assert_eq!(named(&["rho", "rho-ui"]), "rho + rho-ui");
        assert_eq!(
            named(&["rho-mobile", "rho-ui", "rho"]),
            "rho-mobile + 2 more"
        );
    }

    #[test]
    fn rollup_mark_maps_says_state_check_and_under() {
        let working = rollup_mark(Rollup {
            progress: Some(Progress::Pr(320)),
            state: Some(PullRequestState::Open),
            check: Some(Check::Running),
            says: Some(Says::Status(Status::Working(None))),
            under: None,
        });
        assert_eq!(
            working,
            Mark {
                kind: MarkKind::Working,
                progress: Some("#320".to_owned()),
                state: Some(MarkKind::Open),
                check: Some(Check::Running),
                word: "Working".to_owned(),
                under: None,
            }
        );

        let pr_note = rollup_mark(Rollup {
            progress: Some(Progress::Pr(320)),
            state: None,
            check: None,
            says: Some(Says::Note(Note::Checks(Check::Failing))),
            under: None,
        });
        assert_eq!(
            pr_note,
            Mark {
                kind: MarkKind::CiFailing,
                progress: Some("#320".to_owned()),
                state: None,
                check: None,
                word: "CI failing".to_owned(),
                under: None,
            }
        );

        let orchestrator = rollup_mark(Rollup {
            progress: Some(Progress::Merged { merged: 2, of: 4 }),
            state: None,
            check: Some(Check::Failing),
            says: None,
            under: Some(Counts {
                agents: 3,
                waiting: 2,
                failed: 1,
                in_progress: 1,
                working: 1,
            }),
        });
        assert_eq!(
            orchestrator,
            Mark {
                kind: MarkKind::Idle,
                progress: Some("2 of 4 merged".to_owned()),
                state: None,
                check: Some(Check::Failing),
                word: String::new(),
                under: Some(UnderMark {
                    kind: MarkKind::NeedsYou,
                    word: "2 need you".to_owned(),
                }),
            }
        );
    }

    #[test]
    fn rollup_mark_maps_notes_states_and_failed_status() {
        let conflicts = rollup_mark(Rollup {
            progress: Some(Progress::Pr(321)),
            state: None,
            check: None,
            says: Some(Says::Note(Note::Conflicts)),
            under: None,
        });
        assert_eq!(
            (conflicts.kind, conflicts.word.as_str()),
            (MarkKind::Conflicts, "Conflicts")
        );

        let ready = rollup_mark(Rollup {
            progress: Some(Progress::Pr(322)),
            state: None,
            check: None,
            says: Some(Says::Note(Note::Ready)),
            under: None,
        });
        assert_eq!(
            (ready.kind, ready.word.as_str()),
            (MarkKind::Ready, "Ready to merge")
        );

        let draft = rollup_mark(Rollup {
            progress: Some(Progress::Pr(323)),
            state: None,
            check: None,
            says: Some(Says::State(PullRequestState::Draft)),
            under: None,
        });
        assert_eq!(
            (draft.kind, draft.word.as_str()),
            (MarkKind::Draft, "Draft")
        );

        let failed = rollup_mark(Rollup {
            progress: None,
            state: None,
            check: None,
            says: Some(Says::Status(Status::Failed)),
            under: None,
        });
        assert_eq!(
            (failed.kind, failed.word.as_str()),
            (MarkKind::Failed, "Failed")
        );
    }
}
