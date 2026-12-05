use rho_ui_core::RunEnd;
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
        pr: pr.map(|state| AgentPr { state, rollup }),
    }
}

/// A subagent, titled by its ID, whose session's status is `status`.
fn subagent(id: &str, status: Option<Status>) -> Agent {
    Agent {
        child: Child::subagent("explorer"),
        ..started(id, status, None)
    }
}

fn titles(section: &Section<'_>) -> Vec<String> {
    section
        .agents
        .iter()
        .map(|agent| agent.title.to_string())
        .collect()
}

/// An agent waiting for the user, or that can't go on without them, needs
/// you; a subagent whose run is over, a session whose PR merged or closed,
/// or one at rest with no PR is finished, and works its way back to in
/// progress; the rest are in progress, a session at rest with an open PR
/// among them. Each part keeps the sidebar's order, and an empty part is
/// left out.
#[test]
fn agents_fall_in_parts_by_what_they_need() {
    use PullRequestState::{Closed, Merged, Open};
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
    ];
    let got: Vec<(Stage, Vec<String>)> = sections(&agents)
        .iter()
        .map(|section| (section.stage, titles(section)))
        .collect();
    let want = [
        (Stage::NeedsYou, vec!["s1", "s3"]),
        (Stage::InProgress, vec!["a1", "s2", "a3", "s7"]),
        (Stage::Finished, vec!["a2", "s4", "a4", "s5", "s6"]),
    ]
    .map(|(stage, titles)| (stage, titles.into_iter().map(String::from).collect()));
    assert_eq!(got, want);

    let working = [subagent("a1", Some(Status::Working(now)))];
    let stages: Vec<Stage> = sections(&working).iter().map(|s| s.stage).collect();
    assert_eq!(stages, [Stage::InProgress], "empty parts are left out");
}
