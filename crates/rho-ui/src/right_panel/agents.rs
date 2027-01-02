//! The Agents surface: a session's agents at a glance. It lists every child
//! of the session, from the sidebar's list: the subagents its `agent` tool
//! runs, which only it lists, and the sessions it started. They come in three parts by
//! [`Stage`]: what needs the user, what is in progress, and what is
//! finished. The finished part starts folded under a header that counts it,
//! and stays as the user leaves it while the tab is open. A row says what
//! the sidebar says of its session, but never Done, as its starter reads
//! its result. Then come the sessions under it ("1 needs you", "2 in
//! progress"), and with neither how its pull request stands ("#307 · CI
//! passed"), or "Idle". A lead's surface lists its whole
//! tree instead: what under it waits on the person, the questions first,
//! then each workstream over its workers, then its subagents at work, then
//! the finished workstreams and subagents folded. A lead it
//! started is a main session with a family of its own: it has one
//! row, which no count, filter or board takes in. A bot's channels have a
//! part of their own, which one leaves only while it needs the user. A
//! bot also lists the trees of leads it started. A
//! row opens its session, as a sidebar row does, and the pull request
//! number in it opens the session with that pull request showing. Leads and bots
//! can filter individual agents or see them on a board, with a column for
//! each stage. There each workstream is one card in every column it has
//! agents in, and a waiting agent's questions are under its name. It redraws
//! as the sidebar's list and the PRs change.

mod parts;
mod view;

#[cfg(test)]
mod tests;

use gpui_kit::SharedString;
use rho_ui_core::{Child, PullRequestId, PullRequestState, Runtime};

use crate::{
    machines::SessionKey,
    pull_requests::PullRequests,
    session_list::{AgentsPart, Rollup, Row, SessionList, Stage, Stages, Status},
    sidebar,
};

pub(super) use view::AgentsSurface;

/// The element ID of `part`'s header.
fn part_id(part: AgentsPart) -> &'static str {
    match part {
        AgentsPart::NeedsYou => "agents-needs-you",
        AgentsPart::Workstreams => "agents-workstreams",
        AgentsPart::InProgress => "agents-in-progress",
        AgentsPart::Leads => "agents-leads",
        AgentsPart::Channels => "agents-channels",
        AgentsPart::Finished => "agents-finished",
    }
}

/// How far each session has come, as `prs` marks them.
fn stages<'a>(list: &'a SessionList, prs: &PullRequests) -> Stages<'a> {
    list.stages(|id| prs.mark(id).map(|mark| mark.state))
}

/// A child of the session, from the sidebar's list, with its session's PR.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Agent {
    id: SessionKey,
    title: SharedString,
    /// What it does, as its starter has it: never Done.
    status: Option<Status>,
    /// What it waits on the person for.
    asks: Vec<SharedString>,
    /// What its row says: `status`, but for Done, and its PR.
    rollup: Rollup,
    child: Child,
    runtime: Option<Runtime>,
    /// A subagent's PR is its parent's, so a subagent has none.
    pr: Option<AgentPr>,
    stage: Stage,
}

/// A started session's pull request, and its state.
#[derive(Clone, Debug, PartialEq, Eq)]
struct AgentPr {
    id: PullRequestId,
    state: PullRequestState,
}

impl Agent {
    /// `row`'s agent, if `row`, one of `list`'s, is a child, with its PR
    /// from `prs`.
    fn of(list: &SessionList, row: &Row, prs: &PullRequests, stages: &Stages<'_>) -> Option<Self> {
        let child = row.parent.as_ref()?.child.clone();
        let own = !child.is_delegated();
        let pr = prs.mark(&row.id).filter(|_| own).map(|mark| AgentPr {
            id: mark.id.clone(),
            state: mark.state,
        });
        // The job list can still hold a request its open view saw answered.
        let waits = matches!(row.status(), Some(Status::NeedsYou(_)));
        let asks = row.asks.iter().filter(|_| waits);
        Some(Self {
            asks: asks.map(|ask| sidebar::question(list, row, ask)).collect(),
            id: row.id.clone(),
            title: row.display_title().into(),
            status: row.status_for_starter(),
            rollup: list.session_rollup(row, sidebar::pr_state(prs, &row.id).filter(|_| own)),
            child,
            runtime: row.runtime,
            pr,
            stage: stages.of(&row.id),
        })
    }
}
