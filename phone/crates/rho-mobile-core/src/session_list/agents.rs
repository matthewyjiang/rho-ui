//! A session's agents as the app takes them: rho-ui-core's
//! [`SessionList::agents_parts`], which the desktop's Agents tab draws too,
//! as records ([`AgentsListing`]). The session list never draws a
//! workstream's workers; this is where they show.

use std::collections::HashMap;

use rho_ui_core::{
    session_list::{self as core, AgentsLine, Named, Row, SessionList, Stream, StreamKind},
    ChildRole, Kind, SessionKey, SessionPullRequests,
};

use super::listing::{
    count, line_key, list_row, pr_state, pr_summary, rollup_mark, stream_id, stream_mark, ListRow,
    Mark,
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
    /// The leads it started; under a bot, each over its own work.
    Leads,
    /// A bot's channels.
    Channels,
    /// A subagent whose run is over, a session at rest, a lead's
    /// workstreams marked Done: folded, as the desktop starts it.
    Finished,
}

impl From<core::AgentsPart> for AgentPart {
    fn from(part: core::AgentsPart) -> Self {
        match part {
            core::AgentsPart::NeedsYou => Self::NeedsYou,
            core::AgentsPart::Workstreams => Self::Workstreams,
            core::AgentsPart::InProgress => Self::InProgress,
            core::AgentsPart::Leads => Self::Leads,
            core::AgentsPart::Channels => Self::Channels,
            core::AgentsPart::Finished => Self::Finished,
        }
    }
}

/// One line of a part, under an ID that stays as the agents change.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AgentLine {
    /// Unique in the listing: what it is, and the session it is of.
    pub id: String,
    /// Whether it is set in, under the lead before it.
    pub nested: bool,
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
    /// A lead the session started.
    Lead {
        /// The lead's session.
        row: u32,
        /// What it comes to.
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

/// Session `id`'s agents in `list`; `None` for one with no Agents: the list
/// doesn't hold it, or it is no lead or bot and started nothing.
pub(super) fn agents<'a>(
    list: &SessionList,
    named: impl Fn(Kind, Option<usize>, &[usize]) -> Named<'a>,
    pull_requests: &HashMap<SessionKey, SessionPullRequests>,
    id: &SessionKey,
) -> Option<AgentsListing> {
    let session = list.row(id)?;
    let children = list.agents_of(id).count();
    if session.kind != Kind::Lead && session.bot.is_none() && children == 0 {
        return None;
    }
    let stages = list.stages(|id| pr_summary(pull_requests, id).map(|pr| pr.state));
    let mut drawn = Lines {
        list,
        pull_requests,
        rows: Rows::default(),
    };
    let parts = list.agents_parts(id, &stages);
    let parts = parts
        .into_iter()
        .map(|(part, lines)| AgentsPart {
            part: part.into(),
            title: part.label().to_owned(),
            count: count(lines.len()),
            lines: (lines.iter()).flat_map(|line| drawn.of(line)).collect(),
        })
        .collect();
    Some(AgentsListing {
        count: count(children),
        parts,
        rows: (drawn.rows.rows.iter())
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

/// Makes the app's lines of rho-ui-core's.
struct Lines<'l> {
    list: &'l SessionList,
    pull_requests: &'l HashMap<SessionKey, SessionPullRequests>,
    rows: Rows<'l>,
}

impl<'l> Lines<'l> {
    /// `line`, then those set in under it.
    fn of(&mut self, line: &AgentsLine<'l>) -> Vec<AgentLine> {
        match line {
            AgentsLine::Ask(row, ask) => self.ask(row, *ask).into_iter().collect(),
            AgentsLine::Stream(stream) => self.stream(stream),
            AgentsLine::Agent(row) => self.agent(row).into_iter().collect(),
            AgentsLine::Lead(row, under) => {
                let mut lines = vec![AgentLine {
                    id: format!("lead-{}", line_key(row)),
                    nested: false,
                    item: AgentItem::Lead {
                        row: self.rows.at(row),
                        mark: self.mark(row),
                    },
                }];
                for line in under {
                    let set_in = self.of(line).into_iter();
                    lines.extend(set_in.map(|line| AgentLine {
                        nested: true,
                        ..line
                    }));
                }
                lines
            }
        }
    }

    /// What `row`'s session comes to on its own.
    fn mark(&self, row: &Row) -> Mark {
        let pr = pr_state(self.pull_requests, &row.id);
        rollup_mark(self.list.session_rollup(row, pr))
    }

    /// The line of request `ask` of `row`.
    fn ask(&mut self, row: &'l Row, ask: usize) -> Option<AgentLine> {
        let request = row.asks.get(ask)?;
        let input = request.id().as_u64();
        Some(AgentLine {
            id: format!("ask-{}-{input}", line_key(row)),
            nested: false,
            item: AgentItem::Ask {
                row: self.rows.at(row),
                input,
                question: request.title().to_owned(),
            },
        })
    }

    /// `stream`'s line, then its workers', each with what it comes to, as
    /// the session list's workstreams say it ([`stream_mark`]).
    fn stream(&mut self, stream: &Stream) -> Vec<AgentLine> {
        let list = self.list;
        let head = AgentLine {
            id: stream_id(list, stream),
            nested: false,
            item: AgentItem::Stream {
                row: self.rows.at(list.row_at(stream.row)),
                kind: stream.kind,
                mark: stream_mark(list, stream, self.pull_requests),
            },
        };
        let workers = stream.workers.iter().map(|&ix| {
            let worker = list.row_at(ix);
            AgentLine {
                id: format!("worker-{}", line_key(worker)),
                nested: false,
                item: AgentItem::Worker {
                    row: self.rows.at(worker),
                    mark: self.mark(worker),
                },
            }
        });
        std::iter::once(head).chain(workers).collect()
    }

    /// Child `row`'s line; `None` for a row that is no child.
    fn agent(&mut self, row: &'l Row) -> Option<AgentLine> {
        let role = row.parent.as_ref()?.child.role();
        Some(AgentLine {
            id: format!("agent-{}", line_key(row)),
            nested: false,
            item: AgentItem::Agent {
                row: self.rows.at(row),
                role,
            },
        })
    }
}
