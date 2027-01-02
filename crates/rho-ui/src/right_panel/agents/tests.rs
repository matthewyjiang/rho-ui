use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use gpui_kit::component::Theme;
use rho_ui_core::{
    session_list::{Check, Note, Standing},
    Kind, LastTurn, MachineId, PullRequestId, PullRequestMergeable, PullRequestReview,
    PullRequestRollup, PullRequestSummary, RunEnd, SessionSeen, TurnInstant,
};

use super::*;
use crate::pr_mark::{note_shown, state_shown};
use crate::session_list::{
    Activity, LiveSession, PrState, Rollup, SavedSession, Says, SessionList,
};
use crate::sidebar::Under;

/// A session the lead started, titled by its ID, which its sidebar row
/// says `status` of, with a PR in `pr`'s state if it has one.
fn started(id: &str, status: Option<Status>, pr: Option<PullRequestState>) -> Agent {
    Agent {
        id: SessionKey::local(id),
        title: id.into(),
        status,
        rollup: Rollup {
            progress: None,
            state: None,
            check: None,
            says: status.map(Says::Status),
            under: None,
        },
        child: Child::started(None),
        runtime: None,
        pr: pr.map(|state| AgentPr {
            id: PullRequestId::new("github.com", "owner", "repo", 1),
            state,
        }),
        marked_done: false,
        open_under: false,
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
/// you; one that still does something is in progress, merged PR or not; a
/// subagent whose run is over, a session at rest whose PR merged or closed,
/// or with none, is finished; a session at rest with an open PR and one
/// whose last turn failed are in progress.
#[test]
fn agents_fall_in_parts_by_what_they_need() {
    use PullRequestState::{Closed, Merged, Open};
    use Stage::{Finished, InProgress, NeedsYou};
    let (open, merged, closed) = (Some(Open), Some(Merged), Some(Closed));
    let agents = [
        subagent("a1", Some(Status::Working(None))),
        started("s1", Some(Status::NeedsYou(None)), merged),
        subagent("a2", Some(Status::Ended(RunEnd::Failed))),
        started("s2", None, open),
        started("s3", Some(Status::CantRestore), None),
        started("s4", Some(Status::Done), closed),
        subagent("a3", Some(Status::Queued(None))),
        subagent("a4", Some(Status::Ended(RunEnd::Done))),
        started("s5", Some(Status::Done), None),
        started("s6", None, None),
        started("s7", Some(Status::Working(None)), None),
        started("s8", Some(Status::Failed), None),
    ];
    assert_eq!(
        agents.each_ref().map(Agent::stage),
        [
            InProgress, NeedsYou, Finished, InProgress, NeedsYou, Finished, InProgress, Finished,
            Finished, Finished, InProgress, InProgress
        ]
    );
    for status in [
        Status::Working(None),
        Status::Background,
        Status::Watching,
        Status::Asking,
        Status::Queued(None),
    ] {
        for pr in [merged, closed] {
            let stage = started("s9", Some(status), pr).stage();
            assert_eq!(stage, InProgress, "{status:?}, {pr:?}");
        }
    }
    let marked = Agent {
        marked_done: true,
        ..started("s11", None, open)
    };
    assert_eq!(marked.stage(), Finished, "marked Done, its PR open");
}

/// What a session does for its row to say `status`: its activity, whether
/// its last turn failed, or ended unseen, and whether it watches a PR.
fn doing(status: Status) -> (Activity, Option<LastTurn>, bool) {
    let ended = |failed| {
        Some(LastTurn {
            seen: SessionSeen::new(Some(5), None),
            failed,
            ..LastTurn::default()
        })
    };
    match status {
        Status::Working(since) => (Activity::Working(since), None, false),
        Status::NeedsYou(since) => (Activity::Waiting(since), None, false),
        Status::Asking => (Activity::Asking, None, false),
        Status::Background => (Activity::Background, None, false),
        Status::Watching => (Activity::Idle, None, true),
        Status::Done => (Activity::Idle, ended(false), false),
        Status::Failed => (Activity::Idle, ended(true), false),
        Status::CantRestore => (Activity::Lost, None, false),
        Status::Queued(place) => (Activity::Queued(place), None, false),
        Status::Ended(end) => (Activity::Ended(end), None, false),
    }
}

/// A session with a child, and a lead with an orchestrator over a worker:
/// those `statuses` names do what gives them that status, and the others
/// rest.
fn family(statuses: &[(&str, Status)]) -> SessionList {
    let session = |id: &str, parent: Option<&str>, kind, agent: Option<&str>| SavedSession {
        id: SessionKey::local(id),
        cwd: PathBuf::from("/w"),
        title: Some(id.into()),
        updated: 1,
        place: None,
        created: None,
        mark: None,
        workspace: 0,
        added: Vec::new(),
        parent: parent.map(SessionKey::local),
        parent_address: None,
        started_by: None,
        kind,
        runtime: None,
        agent: agent.map(str::to_owned),
    };
    let here = MachineId::local();
    let mut list = SessionList::default();
    list.set_saved(
        &here,
        vec![
            session("main", None, Kind::Session, None),
            session("child", Some("main"), Kind::Session, None),
            session("lead", None, Kind::Lead, None),
            session("head", Some("lead"), Kind::Session, Some("orchestrator")),
            session("worker", Some("head"), Kind::Session, None),
        ],
    );
    let (mut turns, mut watching) = (HashMap::new(), HashSet::new());
    for &(id, status) in statuses {
        let key = SessionKey::local(id);
        let (activity, turn, watches) = doing(status);
        let live = LiveSession {
            id: key.clone(),
            cwd: PathBuf::from("/w"),
            title: None,
            placeholder: "",
            activity,
            typing: false,
            kind: Some(Kind::Session),
            added_dirs: None,
            runtime: None,
        };
        list.set_live(live, 0, None, 1);
        turns.extend(turn.map(|turn| (key.clone(), turn)));
        watching.extend(watches.then_some(key));
    }
    list.set_last_turns(&here, turns);
    list.rebuild(1, TurnInstant::now(), &watching, |_, _, _: &[usize]| {
        vec![("w", Path::new("/w"))]
    });
    list
}

/// What the row of `subject`, one of [`family`]'s, comes to in the tab.
fn rolled_up(list: &SessionList, subject: &str, pr: Option<PrState>) -> Rollup {
    if subject == "head" {
        let tree = list.lead_tree(&SessionKey::local("lead")).expect("a lead");
        let stream = tree.active.first().or(tree.done.first());
        return list.rollup(stream.expect("a stream"), |_| pr);
    }
    let row = list.row(&SessionKey::local(subject)).expect("listed");
    list.session_rollup(row, pr)
}

fn summary(state: PullRequestState, rollup: PullRequestRollup) -> PullRequestSummary {
    let id = PullRequestId::new("github.com", "acme", "widgets", 7);
    PullRequestSummary::new(id, "", "", state, rollup, "", "")
}

/// A session at rest says what its pull request's row in the panel notes,
/// with its words, icon and color, and without a note the state. Only a
/// draft that nothing blocks says so rather than how its checks stand.
#[test]
fn a_session_at_rest_says_what_the_panel_notes() {
    use PullRequestMergeable as Merge;
    use PullRequestReview as Review;
    use PullRequestRollup as Rollup;
    use PullRequestState::{Closed, Draft, Merged, Open};
    let theme = Theme::default();
    let list = family(&[]);
    for state in [Open, Draft, Merged, Closed] {
        for checks in [
            Rollup::Failing,
            Rollup::Pending,
            Rollup::Passing,
            Rollup::None,
            Rollup::Unknown,
        ] {
            for merge in [None, Some(Merge::Clean), Some(Merge::Conflicting)] {
                for review in [None, Some(Review::None), Some(Review::Required)] {
                    let mut pr = summary(state, checks);
                    (pr.mergeable, pr.review) = (merge, review);
                    let note = Standing::of(Some(&pr), None).note;
                    let blocked =
                        matches!(note, Some(Note::Checks(Check::Failing) | Note::Conflicts));
                    let (word, icon, color) =
                        note.filter(|_| state != Draft || blocked).map_or_else(
                            || state_shown(state, &theme),
                            |note| note_shown(note, &theme),
                        );
                    for subject in ["child", "worker"] {
                        let rollup = rolled_up(&list, subject, Some(PrState::of(7, Some(&pr))));
                        let says = rollup.says.expect("how it stands");
                        assert_eq!(
                            sidebar::says_shown(says, &theme),
                            (word.into(), Some(icon), color),
                            "{subject}: {state:?}, {checks:?}, {merge:?}, {review:?}"
                        );
                    }
                }
            }
        }
    }
}

/// A row says its session's status with the sidebar's word, icon and color,
/// but for Done (see `rho-ui-core`'s tests of the lead's tree), whatever its
/// place in the tree and whatever its pull request says. It also says who
/// under its session needs the user: instead of how its pull request stands,
/// or as an icon beside its own status.
#[test]
fn every_status_shows_as_in_the_sidebar() {
    let theme = Theme::default();
    let mut read = summary(PullRequestState::Open, PullRequestRollup::Failing);
    let failing = PrState::of(7, Some(&read));
    read.state = PullRequestState::Merged;
    let merged = PrState::of(7, Some(&read));
    for status in [
        Status::Working(None),
        Status::NeedsYou(None),
        Status::Asking,
        Status::Background,
        Status::Watching,
        Status::Failed,
        Status::CantRestore,
        Status::Queued(None),
        Status::Ended(RunEnd::Done),
        Status::Ended(RunEnd::Failed),
        Status::Ended(RunEnd::Stopped),
    ] {
        for subject in ["child", "head", "worker"] {
            let list = family(&[(subject, status)]);
            let row = list.row(&SessionKey::local(subject)).expect("listed");
            assert_eq!(row.status(), Some(status), "{subject}'s row in the sidebar");
            let (icon, color) = sidebar::status_icon(status, &theme);
            let want = (SharedString::from(status.word()), Some(icon), color);
            for pr in [None, Some(failing), Some(merged)] {
                let says = rolled_up(&list, subject, pr).says.expect("a status");
                assert_eq!(
                    sidebar::says_shown(says, &theme),
                    want,
                    "{status:?}, {subject}, {pr:?}"
                );
            }
        }
    }

    let (waits, works) = (Status::NeedsYou(None), Status::Working(None));
    for (subject, under) in [("main", "child"), ("head", "worker")] {
        for (own, words) in [(None, Some("1 needs you")), (Some(works), None)] {
            let own_status = own.map(|own| (subject, own));
            let list = family(&Vec::from_iter(
                [(under, waits)].into_iter().chain(own_status),
            ));
            let rollup = rolled_up(&list, subject, Some(failing));
            let case = format!("{subject}, {own:?}");
            assert_eq!(rollup.says, own.map(Says::Status), "{case}");
            assert_eq!(rollup.check, Some(Check::Failing), "{case}");
            let shown =
                Under::in_agents(rollup.under.expect("a count"), own, &theme).expect("one waits");
            assert_eq!(shown.words.as_deref(), words, "{case}");
            let look = sidebar::status_icon(waits, &theme);
            assert_eq!((shown.icon, shown.color), look, "{case}");
        }
    }
}
