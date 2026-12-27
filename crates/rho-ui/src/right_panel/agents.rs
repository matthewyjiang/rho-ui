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
    session_list::{Rollup, Row, SessionList, Status},
    sidebar,
};

pub(super) use view::AgentsSurface;

/// Which part of the surface an agent's row is in, in the order they show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// It waits for the user, or can't go on without them.
    NeedsYou,
    InProgress,
    /// A subagent's run is over, or a session does nothing more and its PR
    /// merged or closed, or it is at rest with none.
    Finished,
}

impl Stage {
    const ALL: [Stage; 3] = [Stage::NeedsYou, Stage::InProgress, Stage::Finished];
}

/// A part of the surface, in the order they show: a [`Stage`]'s agents,
/// a lead's workstreams, the leads it started, or a bot's channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    NeedsYou,
    Workstreams,
    InProgress,
    Leads,
    Channels,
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
            Part::Channels => "agents-channels",
            Part::Finished => "agents-finished",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Part::NeedsYou => "Needs you",
            Part::Workstreams => "Workstreams",
            Part::InProgress => "In progress",
            Part::Leads => "Leads",
            Part::Channels => "Channels",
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
    /// What its row in the sidebar says it does.
    status: Option<Status>,
    /// Whether it watches a PR, which its status leaves out while Done.
    watching: bool,
    /// What its row says: `status`, but for Done, and its PR.
    rollup: Rollup,
    child: Child,
    runtime: Option<Runtime>,
    /// A subagent's PR is its parent's, so a subagent has none.
    pr: Option<AgentPr>,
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
    fn of(list: &SessionList, row: &Row, prs: &PullRequests) -> Option<Self> {
        let child = row.parent.as_ref()?.child.clone();
        let own = !child.is_delegated();
        let pr = prs.mark(&row.id).filter(|_| own).map(|mark| AgentPr {
            id: mark.pr.id.clone(),
            state: mark.pr.state,
        });
        Some(Self {
            id: row.id.clone(),
            title: row.display_title().into(),
            status: row.status(),
            watching: row.watching,
            rollup: list.session_rollup(row, sidebar::pr_state(prs, &row.id).filter(|_| own)),
            child,
            runtime: row.runtime,
            pr,
        })
    }

    /// Whether it needs the user is as the sidebar says, and one that
    /// works, waits, watches, asks or is queued is in progress, whatever its
    /// PR says. The PR decides only for one that does nothing more by
    /// itself: it is finished unless the PR is still open, or its last turn
    /// failed with none merged or closed, as its work isn't done.
    fn stage(&self) -> Stage {
        let pr_ended = self.pr.as_ref().map(|pr| ended(pr.state));
        match self.status {
            Some(Status::NeedsYou(_) | Status::CantRestore) => Stage::NeedsYou,
            Some(Status::Ended(_)) => Stage::Finished,
            // Done for the user to read, and its PR goes on.
            Some(Status::Done) if self.watching => Stage::InProgress,
            Some(Status::Failed) if pr_ended == Some(true) => Stage::Finished,
            Some(Status::Done) | None if pr_ended != Some(false) => Stage::Finished,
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

/// Whether a PR in `state` is done with.
fn ended(state: PullRequestState) -> bool {
    matches!(state, PullRequestState::Merged | PullRequestState::Closed)
}
