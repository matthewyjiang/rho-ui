//! The Pull request panel over a session's whole tree: a lead's
//! workstreams and their workers, on this machine and another.

use rho_ui_core::{DaemonId, DaemonIdentity, PullRequestMergeable, PullRequestReview};

use super::*;

/// The workspace's PR `number`'s row.
fn row(number: u32) -> SharedString {
    format!("pr-github.com/acme/widgets#{number}").into()
}

fn link(
    number: u32,
    title: &str,
    state: PullRequestState,
    rollup: PullRequestRollup,
) -> LinkedPullRequest {
    let mut link = linked_pr("github.com", number, title, PullRequestLinkOrigin::Agent);
    let summary = link.summary.as_mut().expect("read");
    (summary.state, summary.rollup) = (state, rollup);
    link
}

/// An open PR whose checks passed and that needs no review, `mergeable` so.
fn passed(number: u32, title: &str, mergeable: PullRequestMergeable) -> LinkedPullRequest {
    let (state, rollup) = (PullRequestState::Open, PullRequestRollup::Passing);
    let mut link = link(number, title, state, rollup);
    let summary = link.summary.as_mut().expect("read");
    summary.mergeable = Some(mergeable);
    summary.review = Some(PullRequestReview::None);
    link
}

fn unread(number: u32) -> LinkedPullRequest {
    let mut link = linked_pr("github.com", number, "", PullRequestLinkOrigin::Agent);
    link.summary = None;
    link.trouble = Some(PullRequestTrouble::NotInstalled);
    link
}

fn links(daemon: &FakeDaemon, session: &str, linked: Vec<LinkedPullRequest>) {
    daemon.edit_pull_requests(&session.into(), |set| set.linked = linked);
}

/// This machine's daemon, the workstation: "lead" runs "orch", whose
/// workers are "w1", "gone" without a worktree, and "deleted"; and it
/// started a second lead. The lead's folder lasts as long as `home`.
fn a_lead(home: &tempfile::TempDir) -> FakeDaemon {
    let folder = home.path().join("leads").join("lead");
    std::fs::create_dir_all(&folder).expect("the lead's folder");
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_lead("lead", &folder, "Ship the parser", &[]);
    for (starter, id, title, agent) in [
        ("lead", "orch", "Write the lexer", "orchestrator"),
        ("orch", "w1", "Lex numbers", "pr-worker"),
        ("orch", "gone", "Lex strings", "pr-worker"),
        ("orch", "deleted", "Lex by hand", "pr-worker"),
        ("lead", "second", "Rewrite the docs", "lead"),
    ] {
        daemon.start_session(starter, id, title, Started::Idle);
        daemon.set_agent(id, agent);
    }
    keep(&daemon, &["s1"]);
    daemon
}

fn open_panel(ui: &mut Harness, session: &'static str) {
    ui.click(session);
    ui.click("show-commands");
    ui.act(|window, cx| window.input("Pull requests", cx));
    ui.wait_until("the panel in the palette", |window, _, _| {
        let found = window.find_all_by_label("Pull requests");
        let palette = ElementId::from("command-list");
        found.iter().any(|item| item.path().contains(&palette))
    });
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_panel();
}

fn click_row(ui: &mut Harness, number: u32) {
    ui.wait_until("the PR's row", |window, _, _| {
        is_visible(window, row(number))
    });
    ui.act(|window, cx| window.click(row(number), cx));
}

fn is_above(ui: &mut Harness, above: u32, below: u32) -> bool {
    ui.bounds_of(row(above)).top() < ui.bounds_of(row(below)).top()
}

/// [`a_lead`] with PRs, one of them linked by three sessions, which don't
/// all spell it alike. "gone" lost its folder and "deleted" is deleted.
fn a_lead_with_prs(home: &tempfile::TempDir) -> FakeDaemon {
    use PullRequestRollup::{Failing, Passing, Pending};
    use PullRequestState::{Draft, Merged, Open};
    let daemon = a_lead(home);
    let shared = link(12, "Lex floats", Open, Passing);
    let mut spelled_otherwise = shared.clone();
    spelled_otherwise.id.owner = "Acme".to_owned();
    spelled_otherwise.url = shared.url.replace("acme", "Acme");
    links(
        &daemon,
        "lead",
        vec![link(1, "Release", Open, Pending), spelled_otherwise],
    );
    links(
        &daemon,
        "orch",
        vec![
            passed(9, "Lex keywords", PullRequestMergeable::Clean),
            passed(8, "Lex comments", PullRequestMergeable::Conflicting),
        ],
    );
    links(
        &daemon,
        "w1",
        vec![
            link(2, "Lex exponents", Draft, Passing),
            link(3, "Lex signs", Open, Failing),
            link(4, "Lex integers", Merged, Passing),
            shared.clone(),
        ],
    );
    links(
        &daemon,
        "gone",
        vec![link(5, "Lex escapes", Merged, Passing), unread(6)],
    );
    links(
        &daemon,
        "deleted",
        vec![link(7, "Lost", Open, Passing), shared],
    );
    daemon.take_folder("gone");
    daemon.delete_keeping_job("deleted");
    daemon
}

/// A lead's panel lists its whole tree's PRs once each, the most pressing
/// first, folds the quiet drafts and each workstream's merged ones, and
/// says what it can't list. What it does to a worker's PR goes to that
/// worker, and Back returns to the list as it was.
#[test]
fn a_leads_panel_lists_and_acts_on_its_whole_tree() {
    let home = tempfile::tempdir().expect("a rho home");
    let daemon = a_lead_with_prs(&home);
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("pr-tree", daemon.target(), Some(daemon), machines);
    open_panel(&mut ui, "session-local-lead");
    // Only the second list to leave it out says that it is deleted.
    let missing = "Not listed: 1 deleted session and the lead “Rewrite the docs”.";
    advance_until(&mut ui, Duration::from_secs(5), missing, |ui| {
        ui.label("pr-missing").as_deref() == Some(missing)
    });
    ui.wait_until("the open PRs", |window, _, _| {
        [1, 3, 8, 9, 12]
            .iter()
            .all(|&number| is_visible(window, row(number)))
    });
    for pair in [3, 8, 9, 12, 1].windows(2) {
        assert!(is_above(&mut ui, pair[0], pair[1]), "{pair:?}");
    }
    ui.act(|window, _| {
        for number in [2, 4, 5, 6, 7] {
            assert!(!is_visible(window, row(number)), "#{number} is folded");
        }
    });
    shots(&mut ui, "list");

    ui.click("pr-drafts");
    ui.click("pr-ended-local-orch");
    ui.wait_until("what was folded", |window, _, _| {
        [2, 4, 5]
            .iter()
            .all(|&number| is_visible(window, row(number)))
    });
    shots(&mut ui, "opened");

    // Its own link and the worker's, which it shows as.
    click_row(&mut ui, 12);
    ui.wait_for_daemon("the worker's PR read", |fake| {
        let shown = fake.pull_requests_shown(&"w1".into());
        shown.iter().flatten().any(|id| id.number == 12)
    });
    ui.wait_for_label("pull-request-owner", "Lex numbers");
    ui.click("pull-request-unlink");
    ui.wait_until("whom to unlink it from", |window, _, _| {
        menu_labels(window) == ["Lex numbers", "This session"]
    });
    shots(&mut ui, "unlink");
    click_menu_item(&mut ui, "This session");
    ui.wait_for_daemon("the lead's link gone", |fake| {
        linked_numbers(fake, &SessionKey::local("lead")) == [1]
    });
    assert_eq!(
        linked_numbers(ui.fake(), &SessionKey::local("w1")),
        [2, 3, 4, 12]
    );
    ui.wait_for_label("pull-request-unlink", "Unlink from “Lex numbers”");

    ui.click("pr-back");
    ui.wait_until("the list as it was", |window, _, _| {
        [1, 2, 3, 4, 5]
            .iter()
            .all(|&number| is_visible(window, row(number)))
    });
    ui.click("pr-unread");
    ui.click("pr-retry-github.com/acme/widgets#6");
    ui.wait_for_daemon("its own session's link read again", |fake| {
        fresh_shows(fake, &SessionKey::local("gone")) == 1
    });

    // Closed again, a search still finds what they fold.
    for fold in ["pr-unread", "pr-drafts", "pr-ended-local-orch"] {
        ui.click(fold);
    }
    ui.click("pr-search");
    ui.act(|window, cx| window.input("integers", cx));
    ui.wait_until("the merged PR alone", |window, _, _| {
        is_visible(window, row(4)) && !is_visible(window, row(3))
    });
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
    });

    // On the board, the merged lane folds.
    ui.click("pr-layout");
    ui.wait_until("the open lane", |window, _, _| {
        is_visible(window, "pr-board") && is_visible(window, row(3)) && !is_visible(window, row(4))
    });
    ui.click("pr-lane-Merged");
    ui.wait_until("the merged ones", |window, _, _| {
        window.try_find(row(4)).is_some() && window.try_find(row(5)).is_some()
    });
    shots(&mut ui, "board");

    super::pr_overview::resize(&mut ui, 2000.);
    shots(&mut ui, "board-narrow");
    ui.click("pr-layout");
    ui.wait_until("the list again", |window, _, _| {
        !is_visible(window, "pr-board") && is_visible(window, row(8))
    });
    shots(&mut ui, "list-narrow");
}

/// A worker's PR on another machine is read and unlinked through that
/// machine's Rho, and once it is gone the panel says so.
#[test]
fn a_workers_pr_on_another_machine_goes_through_its_rho() {
    use PullRequestRollup::Passing;
    use PullRequestState::Open;
    let id = |text: &str| DaemonId::new(text).expect("a UUID");
    let here = id("00000000-0000-4000-8000-000000000001");
    let there = id("00000000-0000-4000-8000-000000000002");
    let home = tempfile::tempdir().expect("a rho home");
    let local = a_lead(&home);
    local.set_identity(DaemonIdentity::new(here.clone(), "workstation"));
    let remote = FakeDaemon::start(Script::default());
    remote.set_identity(DaemonIdentity::new(there, "mac"));
    remote.start_from((&here, "orch"), "far", "Lex on macOS", Started::Idle);
    links(&remote, "far", vec![link(8, "Lex paths", Open, Passing)]);
    let DaemonTarget::Socket(socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("mac")];
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        settings,
        remote_sockets: vec![("mac".to_owned(), socket)],
        ..Machines::default()
    };
    let mut ui = Harness::open_with("pr-tree-machines", local.target(), Some(local), machines);
    open_panel(&mut ui, "session-local-lead");
    ui.wait_until("the mac's PR", |window, _, _| is_visible(window, row(8)));
    click_row(&mut ui, 8);
    ui.wait_for_label("pull-request-owner", "Lex on macOS");
    ui.click("pull-request-unlink");
    let far = SessionKey::local("far");
    ui.poll(
        WAIT,
        "the mac's link gone",
        |_| linked_numbers(&remote, &far).is_empty(),
        Harness::labels_seen,
    );
    ui.wait_until("the list without it", |window, _, _| {
        is_visible(window, "pr-overview") && !is_visible(window, row(8))
    });

    drop(remote);
    ui.wait_for_label(
        "pr-missing",
        "Not listed: 1 session on mac (not connected) and the lead “Rewrite the docs”.",
    );
    assert!(ui.bounds_of("pr-empty").bottom() <= ui.bounds_of("pr-missing").top());
    shots(&mut ui, "empty");
}

/// A worker deleted while its PR is open, here or elsewhere, returns the
/// panel to the list without it, and nothing asks its Rho for it again.
#[test]
fn deleting_a_worker_closes_its_pr() {
    let home = tempfile::tempdir().expect("a rho home");
    let daemon = a_lead_with_prs(&home);
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("pr-tree-delete", daemon.target(), Some(daemon), machines);
    open_panel(&mut ui, "session-local-lead");
    click_row(&mut ui, 3);
    ui.wait_for_label("pull-request-owner", "Lex numbers");
    ui.search_sidebar("Lex numbers");
    ui.act(|window, cx| window.right_click("session-local-w1", cx));
    click_menu_item(&mut ui, "Delete…");
    click_label(&mut ui, "Delete");
    ui.wait_until("the list without its PRs", |window, _, _| {
        is_visible(window, row(1)) && !is_visible(window, row(3))
    });
    let worker = "w1".into();
    let shows = ui.fake().pull_request_shows(&worker).len();
    let lists = |fake: &FakeDaemon| fake.pull_request_lists_of(&"orch".into());
    let before = lists(ui.fake());
    ui.cx.advance_clock(Duration::from_mins(1));
    ui.wait_for_daemon("the minute's list", |fake| lists(fake) > before);
    assert_eq!(ui.fake().pull_request_shows(&worker).len(), shows);

    // One deleted elsewhere, which only its Rho's answer tells.
    ui.click("pr-ended-local-orch");
    click_row(&mut ui, 5);
    ui.wait_for_label("pull-request-owner", "Lex strings");
    ui.fake().delete_keeping_job("gone");
    ui.cx.advance_clock(Duration::from_secs(30));
    ui.wait_until("the list, and no trouble", |window, cx, app| {
        let lead = crate::pull_requests::Shown {
            session: SessionKey::local("lead"),
            which: crate::pull_requests::Which::Branch,
        };
        let prs = app.pull_requests().read(cx);
        is_visible(window, row(1))
            && !is_visible(window, "pr-ended-local-orch")
            && prs.reading(&lead).trouble.is_none()
    });
}

/// Only the rows in view are drawn, yet Tab goes through all of them, and
/// each comes into view as it does.
#[test]
fn tab_goes_through_a_list_longer_than_the_panel() {
    const ALL: u32 = 40;
    let home = tempfile::tempdir().expect("a rho home");
    let daemon = a_lead(&home);
    let open = |number| {
        let title = format!("Part {number}");
        linked_pr("github.com", number, &title, PullRequestLinkOrigin::Agent)
    };
    links(&daemon, "w1", (1..=ALL).map(open).collect());
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("pr-tree-keys", daemon.target(), Some(daemon), machines);
    open_panel(&mut ui, "session-local-lead");
    ui.wait_until("the first row", |window, _, _| is_visible(window, row(1)));
    ui.act(|window, _| {
        assert!(window.try_find(row(ALL / 2)).is_none(), "it is out of view");
    });
    ui.click("pr-search");
    // Past the filter and the layout, to the first row.
    for _ in 0..2 {
        ui.act(|window, cx| window.press("tab", cx));
    }
    let page = ui.bounds_of("pr-results");
    for number in 1..=ALL {
        ui.act(|window, cx| window.press("tab", cx));
        ui.settle();
        let at = ui.bounds_of(row(number));
        assert!(
            at.top() >= page.top() && at.bottom() <= page.bottom(),
            "#{number} is in view, at {at:?}"
        );
    }
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_daemon("the last one read", |fake| {
        let shown = fake.pull_requests_shown(&"w1".into());
        shown.iter().flatten().any(|id| id.number == ALL)
    });
}

/// A child at rest whose PRs all ended is listed every few minutes, not
/// every minute, once it had time to show what its last work opened, also
/// after the user looked at another session; one at work is in the next
/// list. One a list leaves out keeps what is known of it.
#[test]
fn a_resting_child_is_listed_less_often() {
    use PullRequestRollup::Passing;
    use PullRequestState::{Merged, Open};
    let home = tempfile::tempdir().expect("a rho home");
    let daemon = a_lead(&home);
    let merged = link(4, "Lex integers", Merged, Passing);
    links(&daemon, "w1", vec![merged.clone()]);
    links(
        &daemon,
        "gone",
        vec![link(5, "Lex escapes", Merged, Passing)],
    );
    // Only its job lists it: only its lead's panel asks for it.
    daemon.take_folder("gone");
    links(&daemon, "orch", vec![link(3, "Lex signs", Open, Passing)]);
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("pr-tree-rest", daemon.target(), Some(daemon), machines);
    open_panel(&mut ui, "session-local-lead");
    let knows = |cx: &App, app: &RhoApp, session: &str, number: u32| {
        let prs = app.pull_requests().read(cx);
        prs.of(&SessionKey::local(session))
            .is_some_and(|set| set.linked.iter().any(|link| link.id.number == number))
    };
    ui.wait_until("both links", |_, cx, app| {
        knows(cx, app, "w1", 4) && knows(cx, app, "orch", 3)
    });
    let lists = |fake: &FakeDaemon, session: &str| fake.pull_request_lists_of(&session.into());
    // One list a minute, each answered before the next minute.
    let minute = |ui: &mut Harness| {
        let before = lists(ui.fake(), "orch");
        ui.cx.advance_clock(Duration::from_mins(1));
        ui.wait_for_daemon("the minute's list", |fake| lists(fake, "orch") > before);
        ui.wait_until("its answer", |_, cx, app| {
            !app.pull_requests().read(cx).is_listing(&MachineId::local())
        });
    };
    let first = lists(ui.fake(), "w1");
    for _ in 0..5 {
        minute(&mut ui);
    }
    assert!(
        lists(ui.fake(), "w1") >= first + 5,
        "its last work may show yet"
    );
    // Past that it is in one list of five.
    for _ in 0..3 {
        minute(&mut ui);
    }
    let rests = lists(ui.fake(), "w1");
    for _ in 0..10 {
        minute(&mut ui);
    }
    assert_eq!(lists(ui.fake(), "w1"), rests + 2);
    let rests = lists(ui.fake(), "gone");
    // The search leaves out the lead's row, which asks for its workers too.
    ui.search_sidebar("first");
    ui.click("session-local-s1");
    let gone = SessionKey::local("gone");
    ui.wait_until("it isn't listed", |window, cx, app| {
        !is_visible(window, "pr-missing") && !app.pull_requests().read(cx).lists(&gone)
    });
    ui.search_sidebar("Ship");
    ui.click("session-local-lead");
    ui.wait_until("the lead's panel", |window, _, _| {
        is_visible(window, "pr-missing")
    });
    for _ in 0..5 {
        minute(&mut ui);
    }
    assert_eq!(lists(ui.fake(), "gone"), rests + 1);

    ui.fake()
        .pose("w1", rho_ui_core::fake_daemon::Pose::Working);
    ui.wait_for_label("session-local-lead-activity", "1 working · 2 of 3 merged");
    links(
        ui.fake(),
        "w1",
        vec![merged, link(9, "Lex hex", Open, Passing)],
    );
    minute(&mut ui);
    ui.wait_until("its new link", |_, cx, app| knows(cx, app, "w1", 9));

    ui.fake().delete_keeping_job("w1");
    for _ in 0..3 {
        minute(&mut ui);
    }
    ui.wait_until("it still known", |_, cx, app| knows(cx, app, "w1", 9));
}
