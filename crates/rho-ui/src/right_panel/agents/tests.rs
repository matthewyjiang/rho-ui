use rho_ui_core::{PullRequestId, RunEnd};
use web_time::Instant;

use super::*;
use crate::session_list::Phase;

/// A session the lead started, titled by its ID, which its sidebar row
/// says `status` of, with a PR in `pr`'s state if it has one.
fn started(id: &str, status: Option<Status>, pr: Option<PullRequestState>) -> Agent {
    let rollup = Rollup {
        progress: None,
        phase: Phase::Idle,
    };
    Agent {
        id: SessionKey::local(id),
        title: id.into(),
        status,
        child: Child::started(None),
        runtime: None,
        pr: pr.map(|state| AgentPr {
            id: PullRequestId::new("github.com", "owner", "repo", 1),
            state,
            rollup,
        }),
    }
}

/// A subagent, titled by its ID, whose session's status is `status`.
fn subagent(id: &str, status: Option<Status>) -> Agent {
    Agent {
        child: Child::subagent("explorer"),
        ..started(id, status, None)
    }
}

/// An agent waiting for the user, or that can't go on without them, needs
/// you; a subagent whose run is over, a session whose PR merged or closed,
/// or one at rest with no PR is finished, and works its way back to in
/// progress; the rest are in progress, a session at rest with an open PR
/// and one whose last turn failed among them.
#[test]
fn agents_fall_in_parts_by_what_they_need() {
    use PullRequestState::{Closed, Merged, Open};
    use Stage::{Finished, InProgress, NeedsYou};
    let now = Instant::now();
    let (open, merged, closed) = (Some(Open), Some(Merged), Some(Closed));
    let agents = [
        subagent("a1", Some(Status::Working(now))),
        started("s1", Some(Status::NeedsYou(now)), merged),
        subagent("a2", Some(Status::Ended(RunEnd::Failed))),
        started("s2", None, open),
        started("s3", Some(Status::CantRestore), None),
        started("s4", Some(Status::Done), closed),
        subagent("a3", Some(Status::Queued(None))),
        subagent("a4", Some(Status::Ended(RunEnd::Done))),
        started("s5", Some(Status::Done), None),
        started("s6", None, None),
        started("s7", Some(Status::Working(now)), None),
        started("s8", Some(Status::Failed), None),
    ];
    assert_eq!(
        agents.each_ref().map(Agent::stage),
        [
            InProgress, NeedsYou, Finished, InProgress, NeedsYou, Finished, InProgress, Finished,
            Finished, Finished, InProgress, InProgress
        ]
    );
}
