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
//! can filter individual agents or group them by stage on a board,
//! where a waiting agent's card holds its questions. It redraws as the
//! sidebar's list and the PRs change.

mod parts;
mod view;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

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
    /// merged or closed, or it is at rest with none; and so has all under it.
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
    /// What it does, as its starter has it: never Done.
    status: Option<Status>,
    /// What its row says: `status`, but for Done, and its PR.
    rollup: Rollup,
    child: Child,
    runtime: Option<Runtime>,
    /// A subagent's PR is its parent's, so a subagent has none.
    pr: Option<AgentPr>,
    /// Whether it is marked Done, which finishes it whatever its PR says.
    marked_done: bool,
    /// Whether something under it isn't finished ([`OpenWork`]).
    open_under: bool,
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
    fn of(list: &SessionList, row: &Row, prs: &PullRequests, open: &OpenWork) -> Option<Self> {
        let child = row.parent.as_ref()?.child.clone();
        let own = !child.is_delegated();
        let pr = prs.mark(&row.id).filter(|_| own).map(|mark| AgentPr {
            id: mark.id.clone(),
            state: mark.state,
        });
        Some(Self {
            id: row.id.clone(),
            title: row.display_title().into(),
            status: row.status_for_starter(),
            rollup: list.session_rollup(row, sidebar::pr_state(prs, &row.id).filter(|_| own)),
            child,
            runtime: row.runtime,
            pr,
            marked_done: row.finished(),
            open_under: open.is_under(&row.id),
        })
    }

    /// Its own stage, but in progress while something under it isn't
    /// finished.
    fn stage(&self) -> Stage {
        let pr = self.pr.as_ref().map(|pr| pr.state);
        let own = if self.marked_done {
            Stage::Finished
        } else {
            own_stage(self.status, pr)
        };
        match own {
            Stage::Finished if self.open_under => Stage::InProgress,
            own => own,
        }
    }
}

/// Which sessions have work under them, however deep, that isn't finished:
/// the tab folds none of them away, and its board has them in progress.
#[derive(Debug, Default)]
struct OpenWork(HashSet<SessionKey>);

impl OpenWork {
    fn of(list: &SessionList, prs: &PullRequests) -> Self {
        let rows: HashMap<_, _> = list.rows().map(|row| (&row.id, row)).collect();
        let mut above = HashSet::new();
        for row in list.rows().filter(|row| row.folds_under().is_some()) {
            let pr = prs.mark(&row.id).filter(|_| !row.is_delegated());
            let pr = pr.map(|mark| mark.state);
            if row.finished() || own_stage(row.status_for_starter(), pr) == Stage::Finished {
                continue;
            }
            let mut next = row.folds_under();
            // Those above one that has some already do too.
            while let Some(id) = next.filter(|id| above.insert((*id).clone())) {
                next = rows.get(id).and_then(|row| row.folds_under());
            }
        }
        Self(above)
    }

    fn is_under(&self, id: &SessionKey) -> bool {
        self.0.contains(id)
    }
}

/// What a session's `status` and its `pr` come to, by itself. Whether it
/// needs the user is as the sidebar says, and one that works, waits,
/// watches, asks or is queued is in progress, whatever its PR says. The PR
/// decides only for one that does nothing more by itself: it is finished
/// unless the PR is still open, or its last turn failed with none merged or
/// closed, as its work isn't done.
fn own_stage(status: Option<Status>, pr: Option<PullRequestState>) -> Stage {
    let pr_ended = pr.map(ended);
    match status {
        Some(Status::NeedsYou(_) | Status::CantRestore) => Stage::NeedsYou,
        Some(Status::Ended(_)) => Stage::Finished,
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

/// Whether a PR in `state` is done with.
fn ended(state: PullRequestState) -> bool {
    matches!(state, PullRequestState::Merged | PullRequestState::Closed)
}
