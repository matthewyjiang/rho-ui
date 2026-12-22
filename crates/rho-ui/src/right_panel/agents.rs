//! The Agents surface: a session's agents at a glance. It lists every child
//! of the session, from the sidebar's list: the subagents its `agent` tool
//! runs, which only it lists, and the sessions it started. They come in three parts by
//! [`Stage`]: what needs the user, what is in progress, and what is
//! finished. The finished part starts folded under a header that counts it,
//! and stays as the user leaves it while the tab is open. A started
//! session with a pull request says its number and status ("#307 · CI
//! passed"). A lead's surface lists its whole
//! tree instead: what under it waits on the person, the questions first,
//! then each workstream over its workers, then its subagents at work, then
//! the finished workstreams and subagents folded. A lead the session
//! started is a main session with a family of its own: it has one plain
//! row, which no count, filter or board takes in. A
//! row opens its session, as a sidebar row does, and the pull request
//! number in it opens the session with that pull request showing. A lead
//! can also filter individual agents or group them by stage on a board,
//! where a waiting agent's card holds its questions. It redraws as the
//! sidebar's list and the PRs change.

mod parts;
mod view;

#[cfg(test)]
mod tests;

use gpui_kit::SharedString;
use rho_ui_core::{Child, PullRequestId, PullRequestState, Runtime};

use crate::{
    machines::SessionKey,
    pull_requests::PullRequests,
    session_list::{Rollup, Row, Status},
    sidebar,
};

pub(super) use view::AgentsSurface;

/// Which part of the surface an agent's row is in, in the order they show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// It waits for the user, or can't go on without them.
    NeedsYou,
    InProgress,
    /// A subagent's run is over, a session's PR merged or closed, or it is
    /// at rest with no PR open.
    Finished,
}

impl Stage {
    const ALL: [Stage; 3] = [Stage::NeedsYou, Stage::InProgress, Stage::Finished];
}

/// A part of the surface, in the order they show: a [`Stage`]'s agents,
/// a lead's workstreams, or the leads the session started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    NeedsYou,
    Workstreams,
    InProgress,
    Leads,
    Finished,
}

impl Part {
    /// Its header's element ID.
    fn id(self) -> &'static str {
        match self {
            Part::NeedsYou => "agents-needs-you",
            Part::Workstreams => "agents-workstreams",
            Part::InProgress => "agents-in-progress",
            Part::Leads => "agents-leads",
            Part::Finished => "agents-finished",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Part::NeedsYou => "Needs you",
            Part::Workstreams => "Workstreams",
            Part::InProgress => "In progress",
            Part::Leads => "Leads",
            Part::Finished => "Finished",
        }
    }
}

impl From<Stage> for Part {
    fn from(stage: Stage) -> Self {
        match stage {
            Stage::NeedsYou => Part::NeedsYou,
            Stage::InProgress => Part::InProgress,
            Stage::Finished => Part::Finished,
        }
    }
}

/// A child of the session, from the sidebar's list, with its session's PR.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Agent {
    id: SessionKey,
    title: SharedString,
    /// What a sidebar row says of a session.
    status: Option<Status>,
    child: Child,
    runtime: Option<Runtime>,
    /// A subagent's PR is its parent's, so a subagent has none.
    pr: Option<AgentPr>,
}

/// A started session's pull request: its state, and what the session
/// comes to by it ("#307 · CI passed").
#[derive(Clone, Debug, PartialEq, Eq)]
struct AgentPr {
    id: PullRequestId,
    state: PullRequestState,
    rollup: Rollup,
}

impl Agent {
    /// `row`'s agent, if `row` is a child, with its PR from `prs`.
    fn of(row: &Row, prs: &PullRequests) -> Option<Self> {
        let child = row.parent.as_ref()?.child.clone();
        let pr = prs
            .mark(&row.id)
            .filter(|_| !child.is_delegated())
            .map(|mark| AgentPr {
                id: mark.pr.id.clone(),
                state: mark.pr.state,
                rollup: row.rollup(sidebar::pr_state(prs, &row.id)),
            });
        Some(Self {
            id: row.id.clone(),
            title: row.display_title().into(),
            status: row.status(),
            child,
            runtime: row.runtime,
            pr,
        })
    }

    /// Waiting for the user comes first; then a subagent whose run is
    /// over, a session whose PR merged or closed, or an agent at rest is
    /// finished, unless its PR is still open; anything else is in progress,
    /// a session whose last turn failed among them, as its work isn't done.
    fn stage(&self) -> Stage {
        let pr_ended = || self.pr.as_ref().is_some_and(|pr| ended(pr.state));
        match self.status {
            Some(Status::NeedsYou(_) | Status::CantRestore) => Stage::NeedsYou,
            Some(Status::Ended(_)) => Stage::Finished,
            _ if pr_ended() => Stage::Finished,
            None | Some(Status::Done) if self.pr.is_none() => Stage::Finished,
            _ => Stage::InProgress,
        }
    }
}

/// Whether a PR in `state` is done with.
fn ended(state: PullRequestState) -> bool {
    matches!(state, PullRequestState::Merged | PullRequestState::Closed)
}
