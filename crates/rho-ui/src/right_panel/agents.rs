//! The Agents surface: a session's agents at a glance. It lists every child
//! of the session, from the sidebar's list: the subagents its `agent` tool
//! runs, which only it lists, and the sessions it started. They come in three parts by
//! [`Stage`]: what needs the user, what is in progress, and what is
//! finished. The finished part starts folded under a header that counts it,
//! and stays as the user leaves it while the tab is open. A lead's surface
//! lists its pull requests below them: those its sessions opened and those
//! linked to it, the merged and closed ones folded under a header that
//! counts them. A row opens its session, as a sidebar row does; a
//! PR linked to the lead shows in the lead's Pull request surface. Every row
//! is one line, as tall as the others. It redraws as the sidebar's list and
//! the PRs change.

mod parts;
mod view;

#[cfg(test)]
mod tests;

use gpui_kit::SharedString;
use rho_ui_core::{Child, LinkedPullRequest, PullRequestId, PullRequestState, Runtime};

use crate::{
    machines::SessionKey,
    pull_requests::{Mark, PullRequests},
    session_list::{Row, Status},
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

    /// Its header's element ID.
    fn id(self) -> &'static str {
        match self {
            Stage::NeedsYou => "agents-needs-you",
            Stage::InProgress => "agents-in-progress",
            Stage::Finished => "agents-finished",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Stage::NeedsYou => "Needs you",
            Stage::InProgress => "In progress",
            Stage::Finished => "Finished",
        }
    }
}

/// A child of the session, from the sidebar's list, with its session's PR
/// as the sidebar marks it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Agent<'a> {
    id: SessionKey,
    title: SharedString,
    /// What a sidebar row says of a session.
    status: Option<Status>,
    child: Child,
    runtime: Option<Runtime>,
    /// A subagent's PR is its parent's, so a subagent has none.
    pr: Option<Mark<'a>>,
}

impl<'a> Agent<'a> {
    /// `row`'s agent, if `row` is a child, with its PR from `prs`.
    fn of(row: &Row, prs: &'a PullRequests) -> Option<Self> {
        let child = row.parent.as_ref()?.child.clone();
        let pr = prs.mark(&row.id).filter(|_| !child.is_delegated());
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
        let pr_ended = || self.pr.is_some_and(|mark| ended(mark.pr.state));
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
struct Section<'s, 'a> {
    stage: Stage,
    agents: Vec<&'s Agent<'a>>,
}

/// The parts `agents` fall in, each in the sidebar's order; a part with no
/// rows is left out.
fn sections<'s, 'a>(agents: &'s [Agent<'a>]) -> Vec<Section<'s, 'a>> {
    Stage::ALL
        .into_iter()
        .filter_map(|stage| {
            let agents: Vec<&Agent<'a>> = agents
                .iter()
                .filter(|agent| agent.stage() == stage)
                .collect();
            (!agents.is_empty()).then_some(Section { stage, agents })
        })
        .collect()
}

/// What a PR's row shows it in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opens<'a> {
    /// The lead's Pull request surface: the lead links it.
    Lead,
    /// The session whose PR it is: the lead doesn't link it.
    Session(&'a SessionKey),
}

/// A row of a lead's pull requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PrRow<'a> {
    id: &'a PullRequestId,
    opens: Opens<'a>,
    /// Its mark, or `None` for a PR linked to the lead that the daemon
    /// couldn't read: it has no title or state to show, and its Pull
    /// request surface says why.
    read: Option<Mark<'a>>,
}

impl PrRow<'_> {
    /// Whether its PR merged or closed: it folds away with the others.
    fn ended(self) -> bool {
        self.read.is_some_and(|mark| ended(mark.pr.state))
    }

    /// What its row is titled: its PR's title; one not read, by its ID.
    fn title(self) -> SharedString {
        match self.read {
            Some(mark) => mark.pr.title.clone().into(),
            None => self.id.to_string().into(),
        }
    }
}

/// A lead's pull requests, once each: those of the sessions it started, in
/// `agents`' order, then those `linked` to it that no session has. A linked
/// PR not read yet has no title or state to show, and waits until it is,
/// unless the daemon says it couldn't read it.
fn pull_requests<'a>(agents: &'a [Agent<'a>], linked: &'a [LinkedPullRequest]) -> Vec<PrRow<'a>> {
    let to_lead = |id: &PullRequestId| linked.iter().any(|link| link.id == *id);
    let mut rows: Vec<PrRow<'a>> = Vec::new();
    for agent in agents {
        let Some(mark) = agent.pr else { continue };
        let id = &mark.pr.id;
        if rows.iter().any(|row| row.id == id) {
            continue;
        }
        let opens = if to_lead(id) {
            Opens::Lead
        } else {
            Opens::Session(&agent.id)
        };
        rows.push(PrRow {
            id,
            opens,
            read: Some(mark),
        });
    }
    let claimed = rows.len();
    let unclaimed = linked
        .iter()
        .filter(|link| !rows[..claimed].iter().any(|row| *row.id == link.id));
    let lead_only: Vec<PrRow<'a>> = unclaimed
        .filter_map(|link| {
            let read = match (&link.summary, &link.trouble) {
                (Some(pr), _) => Some(Mark {
                    pr,
                    watched: link.watched,
                    more: 0,
                }),
                (None, Some(_)) => None,
                (None, None) => return None,
            };
            Some(PrRow {
                id: &link.id,
                opens: Opens::Lead,
                read,
            })
        })
        .collect();
    rows.extend(lead_only);
    rows
}
