use rho_ui_core::{
    PullRequestLinkOrigin, PullRequestRollup, PullRequestSummary, PullRequestTrouble, RunEnd,
};
use web_time::Instant;

use super::*;

fn id(number: u32) -> PullRequestId {
    PullRequestId::new("github.com", "acme", "widgets", number)
}

fn summary(number: u32, state: PullRequestState) -> PullRequestSummary {
    PullRequestSummary::new(
        id(number),
        format!("PR {number}"),
        format!("https://github.com/acme/widgets/pull/{number}"),
        state,
        PullRequestRollup::None,
        "abc",
        "2026-11-25T00:00:00Z",
    )
}

/// PR `number` linked to the lead, read as `state`, or not read yet.
fn linked(number: u32, state: Option<PullRequestState>) -> LinkedPullRequest {
    let url = format!("https://github.com/acme/widgets/pull/{number}");
    let origin = PullRequestLinkOrigin::Agent;
    let mut link = LinkedPullRequest::new(id(number), url, origin, 1_767_312_100);
    link.summary = state.map(|state| summary(number, state));
    link
}

/// A session the lead started, titled by its ID, which its sidebar row
/// says `status` of, with PR `pr` if it has one.
fn started<'a>(id: &str, status: Option<Status>, pr: Option<&'a PullRequestSummary>) -> Agent<'a> {
    Agent {
        id: SessionKey::local(id),
        title: id.into(),
        status,
        child: Child::started(None),
        runtime: None,
        pr: pr.map(mark),
    }
}

/// A subagent, titled by its ID, which its sidebar row says `status` of.
fn subagent(id: &str, status: Option<Status>) -> Agent<'static> {
    Agent {
        child: Child::subagent("explorer"),
        ..started(id, status, None)
    }
}

fn mark(pr: &PullRequestSummary) -> Mark<'_> {
    Mark {
        pr,
        watched: false,
        more: 0,
    }
}

fn titles(section: &Section<'_, '_>) -> Vec<String> {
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
    let (open, merged, closed) = (summary(1, Open), summary(2, Merged), summary(3, Closed));
    let agents = [
        subagent("a1", Some(Status::Working(now))),
        started("s1", Some(Status::NeedsYou(now)), Some(&merged)),
        subagent("a2", Some(Status::Ended(RunEnd::Failed))),
        started("s2", None, Some(&open)),
        started("s3", Some(Status::CantRestore), None),
        started("s4", Some(Status::Done), Some(&closed)),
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

/// A lead's PRs show once each: its sessions', in their order, then those
/// linked to it that no session has. One the lead links shows in its Pull
/// request surface, one only a session has opens that session. A linked PR
/// not read yet waits, and one the daemon couldn't read is a row by its ID.
/// A merged or closed PR folds away; one not read stays out.
#[test]
fn a_leads_pull_requests_show_once_each() {
    use PullRequestState::{Merged, Open};
    let (pr1, pr2) = (summary(1, Open), summary(2, Merged));
    let agents = [
        started("s1", None, Some(&pr2)),
        subagent("a1", None),
        started("s2", None, Some(&pr1)),
        // A second session on the same branch as s2.
        started("s3", None, Some(&pr1)),
    ];
    let mut unreadable = linked(9, None);
    unreadable.trouble = Some(PullRequestTrouble::Failed {
        message: "HTTP 502".to_owned(),
    });
    let links = [
        linked(1, Some(Open)),
        linked(6, Some(Open)),
        linked(8, None),
        unreadable,
    ];
    let six = links[1].summary.as_ref().expect("read");
    let s1 = SessionKey::local("s1");
    let got = pull_requests(&agents, &links);
    assert_eq!(
        got,
        [
            PrRow {
                id: &pr2.id,
                opens: Opens::Session(&s1),
                read: Some(mark(&pr2)),
            },
            PrRow {
                id: &pr1.id,
                opens: Opens::Lead,
                read: Some(mark(&pr1)),
            },
            PrRow {
                id: &six.id,
                opens: Opens::Lead,
                read: Some(mark(six)),
            },
            PrRow {
                id: &links[3].id,
                opens: Opens::Lead,
                read: None,
            },
        ]
    );
    let got_titles: Vec<String> = got.iter().map(|row| row.title().to_string()).collect();
    assert_eq!(got_titles, ["PR 2", "PR 1", "PR 6", "acme/widgets#9"]);
    let ended: Vec<bool> = got.iter().map(|row| row.ended()).collect();
    assert_eq!(
        ended,
        [true, false, false, false],
        "only the merged one folds"
    );
}
