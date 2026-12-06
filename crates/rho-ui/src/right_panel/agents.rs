//! The Agents surface: a session's agents at a glance. It lists every child
//! of the session, from the sidebar's list: the subagents its `agent` tool
//! runs, which only it lists, and the sessions it started. They come in three parts by
//! [`Stage`]: what needs the user, what is in progress, and what is
//! finished. The finished part starts folded under a header that counts it,
//! and stays as the user leaves it while the tab is open. A started
//! session with a pull request says its number and what it comes to, as a
//! lead's card does ("#307 · CI passed"). A lead's surface lists its whole
//! tree instead: what under it waits on the person, the questions first,
//! then each workstream over its workers, then its subagents at work, then
//! the finished workstreams and subagents folded. A
//! row opens its session, as a sidebar row does. Every row is one line, as
//! tall as the others. It redraws as the sidebar's list and the PRs change.

mod parts;
mod view;

#[cfg(test)]
mod tests;

use gpui_kit::SharedString;
use rho_ui_core::{Child, PullRequestState, Runtime};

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
/// or on a lead's surface its workstreams too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    NeedsYou,
    Workstreams,
    InProgress,
    Finished,
}

impl Part {
    /// Its header's element ID.
    fn id(self) -> &'static str {
        match self {
            Part::NeedsYou => "agents-needs-you",
            Part::Workstreams => "agents-workstreams",
            Part::InProgress => "agents-in-progress",
            Part::Finished => "agents-finished",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Part::NeedsYou => "Needs you",
            Part::Workstreams => "Workstreams",
            Part::InProgress => "In progress",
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AgentPr {
    state: PullRequestState,
    rollup: Rollup,
}

impl Agent {
    /// `row`'s agent, if `row` is a child, with its PR from `prs`.
    fn of(row: &Row, prs: &PullRequests) -> Option<Self> {
        let child = row.parent.as_ref()?.child.clone();
        let pr = sidebar::pr_state(prs, &row.id)
            .filter(|_| !child.is_delegated())
            .map(|pr| AgentPr {
                state: pr.state,
                rollup: row.rollup(Some(pr)),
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
    /// finished, unless its PR is still open; anything else is in progress.
    fn stage(&self) -> Stage {
        let pr_ended = || self.pr.is_some_and(|pr| ended(pr.state));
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

/// The agents of one stage.
#[derive(Debug, PartialEq, Eq)]
struct Section<'a> {
    stage: Stage,
    agents: Vec<&'a Agent>,
}

/// The parts `agents` fall in, each in the sidebar's order; a part with no
/// rows is left out.
fn sections(agents: &[Agent]) -> Vec<Section<'_>> {
    Stage::ALL
        .into_iter()
        .filter_map(|stage| {
            let agents: Vec<&Agent> = agents
                .iter()
                .filter(|agent| agent.stage() == stage)
                .collect();
            (!agents.is_empty()).then_some(Section { stage, agents })
        })
        .collect()
}
