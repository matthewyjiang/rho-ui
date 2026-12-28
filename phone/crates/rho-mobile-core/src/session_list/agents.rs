//! A session's agents as the app takes them: rho-ui's desktop Agents tab,
//! of rho-ui-core's [`SessionList`], as records ([`AgentsListing`]). A lead
//! lists its whole tree ([`SessionList::lead_tree`]): what under it waits
//! on the person, the questions first, then each workstream over its
//! workers, then its own subagents at work, then the finished workstreams
//! and subagents. Any other session lists its children
//! ([`SessionList::children_of`]) by what they need: the person, nothing
//! yet as they work, or nothing more. The session list never draws a
//! workstream's workers; this is where they show.

// rho-ui-core: the tab is rho-ui's (`right_panel/agents.rs`), restated
// here until rho-ui-core has it: which sessions it offers the tab for
// (`RightPanel::offer_agents`), what its label counts
// (`AgentsSurface::label`), its parts and their words (`Part::label`), how
// it lays them out (`AgentsSurface::rows`), and which part a child falls
// in (`Agent::stage`) once its pull request's state weighs there. What
// rho-ui-core could hold is `AgentsSurface::rows` as row indices.

use std::collections::HashMap;

use rho_ui_core::{
    session_list::{AskLine, Named, Row, SessionList, Status, Stream, StreamKind},
    ChildRole, Kind, PullRequestState, SessionKey, SessionPullRequests,
};

use super::listing::{
    asked, count, line_key, list_row, pr_state, pr_summary, rollup_mark, stream_id, stream_mark,
    ListRow, Mark,
};

/// A session's agents, as rho-ui's desktop lists them in its Agents tab:
/// its parts, in order, and the sessions their lines point at.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AgentsListing {
    /// The sessions it started, and the subagents it runs, as the desktop's
    /// tab label counts them ("Agents · 5"): a lead's workers aside.
    pub count: u32,
    /// What it shows, top to bottom; a part with no lines is left out.
    pub parts: Vec<AgentsPart>,
    /// Every session its lines point at: [`AgentItem`]s index it.
    pub rows: Vec<ListRow>,
}

/// One part of a session's agents, under its header.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AgentsPart {
    /// Which, the same from one listing to the next.
    pub part: AgentPart,
    /// What heads it, as rho-ui words it: "Needs you", "Finished".
    pub title: String,
    /// Its lines, workers aside: what the finished part's header counts
    /// while it is folded.
    pub count: u32,
    /// What it shows, in order.
    pub lines: Vec<AgentLine>,
}

/// Which part of a session's agents, in the order they show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AgentPart {
    /// What waits for the person, or can't go on without them.
    NeedsYou,
    /// A lead's workstreams at work, each over its workers.
    Workstreams,
    /// Agents at work.
    InProgress,
    /// A subagent whose run is over, a session at rest, a lead's
    /// workstreams marked Done: folded, as the desktop starts it.
    Finished,
}

impl AgentPart {
    /// rho-ui's words for it.
    fn title(self) -> &'static str {
        match self {
            AgentPart::NeedsYou => "Needs you",
            AgentPart::Workstreams => "Workstreams",
            AgentPart::InProgress => "In progress",
            AgentPart::Finished => "Finished",
        }
    }
}

/// One line of a part, under an ID that stays as the agents change.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AgentLine {
    /// Unique in the listing: what it is, and the session it is of.
    pub id: String,
    /// What it shows.
    pub item: AgentItem,
}

/// What a line of a session's agents shows. `row` indexes
/// [`AgentsListing::rows`]; a tap on any opens that session.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AgentItem {
    /// Under a lead, a request that waits on the person.
    Ask {
        /// The asking session.
        row: u32,
        /// The request, as the daemon numbered it.
        input: u64,
        /// What it asks, as the agent wrote it.
        question: String,
    },
    /// Under a lead, a workstream: a session the lead started.
    Stream {
        /// The workstream's session.
        row: u32,
        /// An orchestrator over workers, or a worker on its own.
        kind: StreamKind,
        /// What it comes to, with its workers.
        mark: Mark,
    },
    /// A worker of the workstream before it, set in under it.
    Worker {
        /// The worker's session.
        row: u32,
        /// What it comes to on its own.
        mark: Mark,
    },
    /// A child of the session: a subagent, or a session it started. Its
    /// row says what it is doing.
    Agent {
        /// The child's session.
        row: u32,
        /// How it came to be, which says how it ends.
        role: ChildRole,
    },
}

/// rho-ui-core's, which the app sees as it is.
#[uniffi::remote(Enum)]
pub enum ChildRole {
    /// A subagent its parent's `agent` tool runs: its result returns into
    /// the turn that started it, and its session is owned, deleted with the
    /// parent's.
    Delegated,
    /// A session its parent started with session control (`sessions new`):
    /// kept and listed on its own.
    Started,
}

/// Session `id`'s agents in `list`, as rho-ui's desktop lists them; `None`
/// when the desktop offers no Agents tab for it: the list doesn't hold it,
/// or it is no lead and started nothing.
pub(super) fn agents<'a>(
    list: &SessionList,
    named: impl Fn(Kind, Option<usize>, &[usize]) -> Named<'a>,
    pull_requests: &HashMap<SessionKey, SessionPullRequests>,
    id: &SessionKey,
) -> Option<AgentsListing> {
    let session = list.row(id)?;
    let mut agents: Vec<&Row> = list.agents_of(id).collect();
    let children = agents.len();
    if session.kind != Kind::Lead && children == 0 {
        return None;
    }
    let mut rows = Rows::default();
    let mut parts = Parts::default();
    let tree = (session.kind == Kind::Lead)
        .then(|| list.lead_tree(id))
        .flatten();
    if let Some(tree) = &tree {
        // The sessions it started show in its tree.
        agents.retain(|row| row.is_delegated());
        for &line in &tree.asks {
            if let Some(line) = ask_line(list, line, &mut rows) {
                parts.needs_you.push(line);
            }
        }
        for stream in &tree.active {
            parts
                .workstreams
                .extend(stream_lines(list, stream, pull_requests, &mut rows));
        }
        for stream in &tree.done {
            parts
                .finished
                .extend(stream_lines(list, stream, pull_requests, &mut rows));
        }
    }
    for row in agents {
        let Some(line) = agent_line(row, &mut rows) else {
            continue;
        };
        match Stage::of(row, pull_requests) {
            Stage::NeedsYou => parts.needs_you.push(line),
            Stage::InProgress => parts.in_progress.push(line),
            Stage::Finished => parts.finished.push(line),
        }
    }
    Some(AgentsListing {
        count: count(children),
        parts: parts.laid_out(),
        rows: (rows.rows.iter())
            .map(|row| list_row(list, row, &named))
            .collect(),
    })
}

/// The sessions an [`AgentsListing`]'s lines point at, each once, in the
/// order they first show.
#[derive(Default)]
struct Rows<'l> {
    rows: Vec<&'l Row>,
    index: HashMap<&'l SessionKey, u32>,
}

impl<'l> Rows<'l> {
    /// `row`'s index, added if new.
    fn at(&mut self, row: &'l Row) -> u32 {
        if let Some(&ix) = self.index.get(&row.id) {
            return ix;
        }
        let ix = count(self.rows.len());
        self.rows.push(row);
        self.index.insert(&row.id, ix);
        ix
    }
}

/// Each part's lines as they gather.
#[derive(Default)]
struct Parts {
    needs_you: Vec<AgentLine>,
    workstreams: Vec<AgentLine>,
    in_progress: Vec<AgentLine>,
    finished: Vec<AgentLine>,
}

impl Parts {
    /// The parts with lines, in order, each counting its lines, workers
    /// aside.
    fn laid_out(self) -> Vec<AgentsPart> {
        [
            (AgentPart::NeedsYou, self.needs_you),
            (AgentPart::Workstreams, self.workstreams),
            (AgentPart::InProgress, self.in_progress),
            (AgentPart::Finished, self.finished),
        ]
        .into_iter()
        .filter(|(_, lines)| !lines.is_empty())
        .map(|(part, lines)| AgentsPart {
            part,
            title: part.title().to_owned(),
            count: count(
                (lines.iter())
                    .filter(|line| !matches!(line.item, AgentItem::Worker { .. }))
                    .count(),
            ),
            lines,
        })
        .collect()
    }
}

/// Which part a child of a session falls in, short of a lead's
/// workstreams.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    NeedsYou,
    InProgress,
    Finished,
}

impl Stage {
    /// The part child `row` falls in, as rho-ui's desktop places it:
    /// waiting for the person first; then a run that is over, or a session
    /// whose pull request merged or closed, is finished; a session at rest
    /// with no open pull request is finished; anything else is in progress.
    fn of(row: &Row, pull_requests: &HashMap<SessionKey, SessionPullRequests>) -> Self {
        let pr = (!row.is_delegated())
            .then(|| pr_summary(pull_requests, &row.id))
            .flatten();
        let pr_ended = pr.is_some_and(|pr| {
            matches!(
                pr.state,
                PullRequestState::Merged | PullRequestState::Closed
            )
        });
        match row.status() {
            Some(Status::NeedsYou(_) | Status::CantRestore) => Stage::NeedsYou,
            Some(Status::Ended(_)) => Stage::Finished,
            _ if pr_ended => Stage::Finished,
            None | Some(Status::Done) if pr.is_none() => Stage::Finished,
            Some(
                Status::Working(_)
                | Status::Asking
                | Status::Background
                | Status::Watching
                | Status::Queued(_)
                | Status::Failed
                | Status::Done,
            )
            | None => Stage::InProgress,
        }
    }
}

/// The line of request `line` under a lead; `None` for one its row no
/// longer has.
fn ask_line<'l>(list: &'l SessionList, line: AskLine, rows: &mut Rows<'l>) -> Option<AgentLine> {
    let asked = asked(list, line)?;
    Some(AgentLine {
        id: asked.id,
        item: AgentItem::Ask {
            row: rows.at(list.row_at(line.row)),
            input: asked.input,
            question: asked.question,
        },
    })
}

/// `stream`'s line, then its workers', each with what it comes to, as the
/// session list's workstreams say it ([`stream_mark`]).
fn stream_lines<'l>(
    list: &'l SessionList,
    stream: &Stream,
    pull_requests: &HashMap<SessionKey, SessionPullRequests>,
    rows: &mut Rows<'l>,
) -> Vec<AgentLine> {
    let head = AgentLine {
        id: stream_id(list, stream),
        item: AgentItem::Stream {
            row: rows.at(list.row_at(stream.row)),
            kind: stream.kind,
            mark: stream_mark(list, stream, pull_requests),
        },
    };
    let workers = stream.workers.iter().map(|&ix| {
        let worker = list.row_at(ix);
        AgentLine {
            id: format!("worker-{}", line_key(worker)),
            item: AgentItem::Worker {
                row: rows.at(worker),
                mark: rollup_mark(list.session_rollup(worker, pr_state(pull_requests, &worker.id))),
            },
        }
    });
    std::iter::once(head).chain(workers).collect()
}

/// Child `row`'s line; `None` for a row that is no child.
fn agent_line<'l>(row: &'l Row, rows: &mut Rows<'l>) -> Option<AgentLine> {
    let role = row.parent.as_ref()?.child.role();
    Some(AgentLine {
        id: format!("agent-{}", line_key(row)),
        item: AgentItem::Agent {
            row: rows.at(row),
            role,
        },
    })
}
