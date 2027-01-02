//! The Pull request panel over a session's whole tree: a lead's
//! workstreams and their workers, on this machine and another.

use gpui_kit::{Modifiers, MouseButton, Pixels, Point};
use rho_ui_core::{DaemonId, DaemonIdentity};

use super::{select_past_view::clicks_at, *};
use crate::desktop::Handed;

/// The workspace's PR `number`'s row.
fn row(number: u32) -> SharedString {
    format!("pr-github.com/acme/widgets#{number}").into()
}

pub(super) fn link(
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
pub(super) fn passed(
    number: u32,
    title: &str,
    mergeable: PullRequestMergeable,
) -> LinkedPullRequest {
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
    link.trouble = Some(PullRequestTrouble::NotInstalled {
        host: "github.com".to_owned(),
    });
    link
}

pub(super) fn links(daemon: &FakeDaemon, session: &str, linked: Vec<LinkedPullRequest>) {
    daemon.edit_pull_requests(&session.into(), |set| set.linked = linked);
}

/// This machine's daemon, the workstation: "lead" runs "orch", whose
/// workers are "w1", "gone" without a worktree, and "deleted"; and it
/// started a second lead. The lead's folder lasts as long as `home`.
pub(super) fn a_lead(home: &tempfile::TempDir) -> FakeDaemon {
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

pub(super) fn open_panel(ui: &mut Harness, session: &'static str) {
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
    for pair in [3, 12, 1].windows(2) {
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
    ui.click("pull-request-more");
    ui.wait_until("whom to unlink it from", |window, _, _| {
        let labels = menu_labels(window);
        labels.contains(&"Unlink from “Lex numbers”".to_owned())
            && labels.contains(&"Unlink from this session".to_owned())
    });
    shots(&mut ui, "unlink");
    click_menu_item(&mut ui, "Unlink from this session");
    ui.wait_for_daemon("the lead's link gone", |fake| {
        linked_numbers(fake, &SessionKey::local("lead")) == [1]
    });
    assert_eq!(
        linked_numbers(ui.fake(), &SessionKey::local("w1")),
        [2, 3, 4, 12]
    );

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
    // It shows once the list is longer than the panel, and stays while what
    // is found is not.
    ui.act(|window, _| assert!(!is_visible(window, "pr-search")));
    scale_window(&mut ui, 100, (1200., 420.));
    click_pr_search(&mut ui);
    ui.act(|window, cx| window.input("integers", cx));
    ui.wait_until("the merged PR alone", |window, _, _| {
        is_visible(window, row(4)) && !is_visible(window, row(3))
    });
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
    });
    scale_window(&mut ui, 100, (1200., 800.));
    ui.act(|window, _| assert!(is_visible(window, "pr-search")));

    // On the board, the merged lane folds.
    ui.click("pr-more");
    click_menu_item(&mut ui, "Show as board");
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
    ui.click("pr-more");
    click_menu_item(&mut ui, "Show as list");
    ui.wait_until("the list again", |window, _, _| {
        !is_visible(window, "pr-board") && is_visible(window, row(8))
    });
    shots(&mut ui, "list-narrow");
}

/// `local`, on this machine, and the mac's daemon, where [`a_lead`]'s
/// "orch" started "far".
fn with_a_mac(home: &tempfile::TempDir, local: FakeDaemon) -> (FakeDaemon, FakeDaemon, Machines) {
    let id = |text: &str| DaemonId::new(text).expect("a UUID");
    let here = id("00000000-0000-4000-8000-000000000001");
    let there = id("00000000-0000-4000-8000-000000000002");
    local.set_identity(DaemonIdentity::new(here.clone(), "workstation"));
    let remote = FakeDaemon::start(Script::default());
    remote.set_identity(DaemonIdentity::new(there, "mac"));
    remote.start_from((&here, "orch"), "far", "Lex on macOS", Started::Idle);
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
    (local, remote, machines)
}

/// A worker's PR on another machine is read and unlinked through that
/// machine's Rho, and once it is gone the panel says so.
#[test]
fn a_workers_pr_on_another_machine_goes_through_its_rho() {
    use PullRequestRollup::Passing;
    use PullRequestState::Open;
    let home = tempfile::tempdir().expect("a rho home");
    let (local, remote, machines) = with_a_mac(&home, a_lead(&home));
    links(&remote, "far", vec![link(8, "Lex paths", Open, Passing)]);
    let mut ui = Harness::open_with("pr-tree-machines", local.target(), Some(local), machines);
    open_panel(&mut ui, "session-local-lead");
    ui.wait_until("the mac's PR", |window, _, _| is_visible(window, row(8)));
    click_row(&mut ui, 8);
    ui.wait_for_label("pull-request-owner", "Lex on macOS");
    click_pr_menu_item(&mut ui, "Unlink from “Lex on macOS”");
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

/// Where the PR link of the reply on screen is, as `LINKS` in rho-ui-core's
/// `fake_daemon/service.rs` words it, with the pointer moved there.
fn point_at_reply_link(ui: &mut Harness) -> Point<Pixels> {
    let at = ui
        .cx
        .update_window(ui.window, |_, window, _| {
            window.find_by_label("Merged PR #12").bounds().center()
        })
        .expect("window is open");
    ui.act(|window, cx| window.pointer_move(at, None, cx));
    at
}

/// Clicks a message's link to `path` on github.com; returns its address.
pub(super) fn open_link(ui: &mut Harness, path: &str) -> String {
    let url = format!("https://github.com/{path}");
    open_url(ui, &url);
    url
}

fn open_url(ui: &mut Harness, url: &str) {
    let app = ui.app.clone();
    ui.act(|_, cx| {
        let view = app.read(cx).active_session().expect("a session's view");
        view.update(cx, |view, cx| view.open_url(url.to_owned(), cx));
    });
}

/// A link in a lead's reply to a worker's PR opens it in the lead's panel,
/// from a click and from its menu, and in the browser with a modifier held.
/// Back then goes to the lead's list. A link in the text of another child's
/// PR opens it there too.
#[test]
fn a_replys_link_to_a_workers_pr_opens_in_the_panel() {
    let home = tempfile::tempdir().expect("a rho home");
    let daemon = a_lead(&home);
    let url = "https://github.com/o/rho/pull/12";
    let id = PullRequestId::new("github.com", "o", "rho", 12);
    let mut theirs = linked_pr("github.com", 12, "Fold", PullRequestLinkOrigin::Agent);
    theirs.id = id.clone();
    url.clone_into(&mut theirs.url);
    theirs.summary.as_mut().expect("read").id = id;
    links(&daemon, "w1", vec![theirs]);
    // An image that can't load is a link to its address.
    let body = format!("![Theirs]({url})");
    daemon.open_pull_request_with_body(&"orch".into(), &serve_pictures(), &body);
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("pr-tree-reply", daemon.target(), Some(daemon), machines);
    ui.click("session-local-lead");
    ui.send("links: what did the worker open?");
    ui.wait_for_session("the reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    ui.wait_until(
        "the worker's PR, and the reply's link",
        |window, cx, app| {
            let prs = app.pull_requests().read(cx);
            let known = prs.of(&SessionKey::local("w1"));
            known.is_some_and(|set| !set.linked.is_empty())
                && window.try_find_by_label("Merged PR #12").is_some()
        },
    );

    let at = point_at_reply_link(&mut ui);
    clicks_at(&mut ui, at, Modifiers::none(), 1);
    assert_eq!(*ui.handed.borrow(), [], "nothing went to the browser");
    ui.wait_for_label("pull-request-owner", "Lex numbers");
    ui.shot("panel");
    ui.click("pr-back");
    ui.wait_until("the lead's list", |window, _, _| {
        is_visible(window, "pr-overview")
    });

    let at = point_at_reply_link(&mut ui);
    ui.act(|window, cx| {
        window.pointer_down(at, MouseButton::Right, cx);
        window.pointer_up(at, MouseButton::Right, cx);
    });
    click_menu_item(&mut ui, "Open in Pull request panel");
    ui.wait_for_label("pull-request-owner", "Lex numbers");

    open_link(&mut ui, "acme/widgets/pull/12");
    ui.wait_for_label("pull-request-owner", "Write the lexer");
    ui.click("picture-link");
    ui.wait_for_label("pull-request-owner", "Lex numbers");
    assert_eq!(*ui.handed.borrow(), []);

    let at = point_at_reply_link(&mut ui);
    clicks_at(&mut ui, at, Modifiers::control(), 1);
    assert_eq!(*ui.handed.borrow(), [Handed::Page(url.to_owned())]);
    assert_eq!(ui.session().id().as_str(), "lead");
}

/// A link to a part of a PR goes to that part, opened if it was folded, from
/// either tab.
fn links_lead_to_parts(ui: &mut Harness) {
    let widgets = serve_pictures();
    ui.fake().open_pull_request(&"orch".into(), &widgets);
    ui.wait_for_panel();
    for (what, part, shows) in [
        ("a comment", "#c1", "pull-request-post-c1"),
        ("its checks", "/checks", "pull-request-check-0"),
        ("a resolved thread's comment", "#t2", "pull-request-post-t2"),
        ("an open thread's comment", "#t1", "pull-request-post-t1"),
        ("a check", "/checks?check_run_id=7", "pull-request-check-0"),
        ("its changes", "/files", "pull-request-changes"),
        ("an open thread's comment", "#t1", "pull-request-post-t1"),
        (
            "its changes' new page",
            "/changes?w=1",
            "pull-request-changes",
        ),
        (
            "one of its artifacts",
            "/artifacts/1",
            "pull-request-check-0",
        ),
    ] {
        open_link(ui, &format!("acme/widgets/pull/12{part}"));
        ui.wait_until(what, |window, _, _| is_visible(window, shows));
    }
    // One said since the PR was read, which its link has read again.
    ui.fake().edit_pull_request_details(|detail| {
        if let Some(mut post) = detail.posts.first().cloned() {
            post.url = post.url.replace("#c1", "#c2");
            detail.posts.push(post);
        }
    });
    open_link(ui, "acme/widgets/pull/12#c2");
    ui.wait_until("a comment not read yet", |window, _, _| {
        is_visible(window, "pull-request-post-c2")
    });
}

/// Which PRs a link opens in the panel, and whose they show as there: any of
/// the lead's tree, however deep, settled, without its folder or on another
/// machine, under the session the list names. A page of one that the panel
/// has no place for goes to the browser.
#[test]
fn a_link_opens_any_pr_of_the_tree_in_the_panel() {
    use PullRequestRollup::Passing;
    use PullRequestState::Open;
    let home = tempfile::tempdir().expect("a rho home");
    let daemon = a_lead_with_prs(&home);
    daemon.start_session("orch", "settled", "Lex commas", Started::Idle);
    daemon.set_mark("settled", &NewSessionMark::Done);
    links(&daemon, "settled", vec![link(21, "Commas", Open, Passing)]);
    let (daemon, remote, machines) = with_a_mac(&home, daemon);
    links(&remote, "far", vec![link(20, "Lex paths", Open, Passing)]);
    let mut ui = Harness::open_with("pr-tree-links", daemon.target(), Some(daemon), machines);
    ui.click("session-local-lead");
    ui.wait_until("the tree's PRs", |_, cx, app| {
        let prs = app.pull_requests().read(cx);
        let mac = SessionKey::new(MachineId::remote("mac"), "far".into());
        ["lead", "orch", "w1", "gone", "settled"]
            .map(SessionKey::local)
            .into_iter()
            .chain([mac])
            .all(|key| prs.of(&key).is_some_and(|set| !set.linked.is_empty()))
    });

    let panel = [
        ("the lead's own", "widgets/pull/1", "Release", None),
        (
            "a child's",
            "widgets/pull/9",
            "Lex keywords",
            Some("Write the lexer"),
        ),
        (
            "a child's child's",
            "widgets/pull/3",
            "Lex signs",
            Some("Lex numbers"),
        ),
        (
            "a settled one's",
            "widgets/pull/21",
            "Commas",
            Some("Lex commas"),
        ),
        (
            "one without a row's",
            "widgets/pull/5",
            "Lex escapes",
            Some("Lex strings"),
        ),
        (
            "another machine's",
            "widgets/pull/20",
            "Lex paths",
            Some("Lex on macOS"),
        ),
        (
            "the lead's too",
            "widgets/pull/12",
            "Lex floats",
            Some("Lex numbers"),
        ),
        (
            "a comment on it",
            "widgets/pull/3#issuecomment-1",
            "Lex signs",
            Some("Lex numbers"),
        ),
    ];
    for (what, path, title, owner) in panel {
        open_link(&mut ui, &format!("acme/{path}"));
        assert_eq!(*ui.handed.borrow(), [], "{what}: not in the browser");
        ui.wait_until(what, |window, _, _| {
            let named = window.try_find("pull-request-owner");
            shows_pr(window, title) && named.as_ref().and_then(|named| named.label()) == owner
        });
    }
    links_lead_to_parts(&mut ui);
    assert_eq!(*ui.handed.borrow(), []);
    for (what, path) in [
        ("another page of a worker's", "widgets/pull/3/commits"),
        ("a line of its changes", "widgets/pull/3/files#diff-ab12R7"),
    ] {
        let url = open_link(&mut ui, &format!("acme/{path}"));
        assert_eq!(ui.handed.take(), [Handed::Page(url)], "{what}");
    }
    assert_eq!(ui.session().id().as_str(), "lead");
}

/// Opens a comment on `acme/widgets#12`, which no session has: it shows in
/// the panel, and the session on screen goes on without it.
pub(super) fn opens_unlinked(ui: &mut Harness) {
    let session = ui.session().id().clone();
    let before = ui.fake().pull_requests(&session);
    ui.fake().publish_pull_request(&serve_pictures());
    open_link(ui, "acme/widgets/pull/12#c1");
    ui.wait_for_panel();
    ui.wait_until("the comment", |window, _, _| {
        shows_pr(window, "Add widgets") && is_visible(window, "pull-request-post-c1")
    });
    assert_eq!(*ui.handed.borrow(), [], "not in the browser");
    assert_eq!(ui.fake().pull_requests(&session), before);
}

/// A link opens a PR that no session has in the panel, which leaves it out
/// of the session's list, until the session links it. One that can't be read
/// says so and opens in the browser instead, as one on a host that no forge
/// serves does at once.
#[test]
fn a_link_opens_a_pr_nobody_has() {
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    daemon.set_forges(vec![gh_forge("ghe.example", ForgeSource::Config)]);
    let target = daemon.target();
    let mut ui = Harness::open("pr-unlinked", target, Some(daemon), Projects::default());
    ui.click("session-local-s1");
    ui.wait_for_session("the session", |session| !session.is_replaying());
    opens_unlinked(&mut ui);
    ui.shot("panel");
    ui.click("pr-back");
    ui.wait_until("the list without it", |window, _, _| {
        is_visible(window, "pr-overview") && !is_visible(window, row(12))
    });

    let url = open_link(&mut ui, "acme/widgets/pull/99");
    ui.wait_until("why it can't be read", |window, _, _| {
        is_visible(window, "pull-request-trouble")
    });
    ui.shot("unread");
    assert_eq!(*ui.handed.borrow(), []);
    ui.click("pull-request-open-page");
    assert_eq!(ui.handed.take(), [Handed::Page(url)]);

    let elsewhere = "https://git.example/acme/widgets/pull/12";
    open_url(&mut ui, elsewhere);
    assert_eq!(ui.handed.take(), [Handed::Page(elsewhere.to_owned())]);
    open_url(&mut ui, "https://ghe.example/acme/widgets/pull/7");
    ui.wait_for_daemon("one on a listed host", |daemon| {
        let read = daemon.pull_requests_read();
        read.last().is_some_and(|id| id.host == "ghe.example")
    });

    // A card's link follows the same rule.
    let (id, url) = (
        PullRequestId::new("github.com", "acme", "widgets", 98),
        "https://github.com/acme/widgets/pull/98".to_owned(),
    );
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let view = app.read(cx).active_session().expect("a session's view");
        let link = crate::link::Link::PullRequest { id, url };
        view.update(cx, |view, cx| view.open_link(link, window, cx));
    });
    ui.wait_for_daemon("the card's", |daemon| {
        let read = daemon.pull_requests_read();
        read.last().is_some_and(|id| id.number == 98)
    });
    assert_eq!(*ui.handed.borrow(), []);

    let page = "https://github.com/acme/widgets/pull/12/artifacts/1";
    ui.fake().set_artifacts(
        PullRequestId::new("github.com", "acme", "widgets", 12),
        vec![rho_ui_core::PullRequestArtifact::new("screenshots", page)],
    );
    open_link(&mut ui, "acme/widgets/pull/12/artifacts/1");
    let artifact = SharedString::from(format!("pull-request-artifact-{page}"));
    ui.wait_until("it again, with its artifacts", |window, _, _| {
        shows_pr(window, "Add widgets") && window.try_find(artifact.clone()).is_some()
    });
    let session = ui.session().id().clone();
    let theirs = link(
        12,
        "Add widgets",
        PullRequestState::Open,
        PullRequestRollup::Passing,
    );
    links(ui.fake(), session.as_str(), vec![theirs]);
    ui.wait_until("it as the session's", |_, cx, app| {
        let prs = app.pull_requests().read(cx);
        prs.of(&SessionKey::local(session.as_str()))
            .is_some_and(|set| !set.linked.is_empty())
    });
    ui.click("pr-back");
    ui.wait_until("it in the list", |window, _, _| is_visible(window, row(12)));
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

/// Only the rows in view are drawn, each as tall as its title makes it, yet
/// Tab goes through all of them, and each comes into view as it does. Back
/// returns to the one it opened.
#[test]
fn tab_goes_through_a_list_longer_than_the_panel() {
    const ALL: u32 = 40;
    let home = tempfile::tempdir().expect("a rho home");
    let daemon = a_lead(&home);
    let open = |number| {
        // One line, or more than two.
        let title = match number % 3 {
            0 => format!("Part {number} of the parser, told at such length ").repeat(3),
            _ => format!("Part {number}"),
        };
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
    click_pr_search(&mut ui);
    let page = ui.bounds_of("pr-results");
    for number in 1..=ALL {
        ui.act(|window, cx| window.press("tab", cx));
        ui.settle();
        let at = ui.bounds_of(row(number));
        assert!(
            at.top() >= page.top() && at.bottom() <= page.bottom(),
            "#{number} is in view, at {at:?}"
        );
        if number > 1 {
            let gap = at.top() - ui.bounds_of(row(number - 1)).bottom();
            assert!(
                gap.abs() < px(1.),
                "#{number} is {gap:?} under #{}",
                number - 1
            );
        }
    }
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_daemon("the last one read", |fake| {
        let shown = fake.pull_requests_shown(&"w1".into());
        shown.iter().flatten().any(|id| id.number == ALL)
    });
    ui.act(|window, _| assert!(is_visible(window, "pull-request-title")));
    ui.click("pr-back");
    ui.wait_until("the list, at its end", |window, _, _| {
        is_visible(window, row(ALL))
    });
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the same one again", |window, _, _| {
        is_visible(window, "pull-request-title")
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
    ui.wait_for_label("session-local-lead-status", "Working");
    // The row was clicked, which puts its card away until the pointer leaves.
    ui.act(|window, cx| window.hover("session-view", cx));
    let card = session_card::facts(&mut ui, "session-local-lead");
    assert!(card.contains(&"2 of 3 merged".to_owned()), "{card:?}");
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
