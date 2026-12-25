//! The Pull request panel of a session whose folder is in no repository and
//! holds several.

use rho_ui_core::{BranchPullRequest, RepoPullRequest};

use super::{pr_tree::*, *};

/// The repository `/work/<name>`, with what `lookup` found on its branch.
pub(super) fn repo(name: &str, lookup: BranchLookup) -> RepoPullRequest {
    let branch = BranchPullRequest::new(Some("feature".to_owned()), lookup, None);
    RepoPullRequest::new(HostPath::new(format!("/work/{name}")), branch)
}

/// `link`, as one to its number in `acme/<name>`.
pub(super) fn of(name: &str, mut link: LinkedPullRequest) -> LinkedPullRequest {
    let number = link.id.number;
    name.clone_into(&mut link.id.name);
    link.url = format!("https://github.com/acme/{name}/pull/{number}");
    let summary = link.summary.as_mut().expect("read");
    summary.id = link.id.clone();
    summary.url.clone_from(&link.url);
    link
}

/// The repository `name`, with the pull request of `link` on its branch.
pub(super) fn on_branch(name: &str, link: LinkedPullRequest) -> RepoPullRequest {
    let summary = of(name, link).summary.expect("read");
    let pull_request = Box::new(summary);
    repo(name, BranchLookup::Found { pull_request })
}

/// Six repositories: one failing, one ready, one in conflict, one a draft,
/// one merged, and one without a pull request.
pub(super) fn six() -> Vec<RepoPullRequest> {
    use PullRequestMergeable::{Clean, Conflicting};
    use PullRequestRollup::{Failing, Passing};
    use PullRequestState::{Draft, Merged, Open};
    let cart = "Keep the cart when a session expires";
    vec![
        on_branch("docs", link(5, "Explain refunds", Draft, Passing)),
        on_branch("tools", passed(12, "Print the version", Clean)),
        on_branch("billing", link(31, "Round to the cent", Merged, Passing)),
        repo("icons", BranchLookup::None),
        on_branch("app", link(12, cart, Open, Failing)),
        on_branch("site", passed(8, "A new landing page", Conflicting)),
    ]
}

fn row(name: &str, number: u32) -> SharedString {
    format!("pr-github.com/acme/{name}#{number}").into()
}

fn open_list(ui: &mut Harness) {
    ui.toggle_panel_key();
    ui.click("open-surface-pull-request");
}

fn wait_for_row(ui: &mut Harness, name: &str, number: u32) {
    ui.wait_until("the row", |window, _, _| {
        is_visible(window, row(name, number))
    });
}

/// The numbers `session` was asked to show, with their repositories.
fn shown(fake: &FakeDaemon, session: &SessionId) -> Vec<String> {
    let shown = fake.pull_requests_shown(session);
    shown.iter().flatten().map(ToString::to_string).collect()
}

/// Whose the PR opened from the list is, and what its menu can unlink.
fn owner_and_unlinks(ui: &mut Harness) -> (Option<String>, Vec<String>) {
    let owner = ui.label("pull-request-owner");
    ui.click("pull-request-more");
    ui.wait_until("its menu", |window, _, _| !menu_labels(window).is_empty());
    let mut labels = Vec::new();
    ui.act(|window, cx| {
        labels = menu_labels(window);
        window.press("escape", cx);
    });
    labels.retain(|label| label.starts_with("Unlink"));
    (owner, labels)
}

/// The panel lists the pull requests of the repositories in the session's
/// folder, most pressing first, and what it does to one reaches that one,
/// though another repository has one of the same number. One the session
/// links too is its link's. Nothing else counts them as the session's.
#[test]
fn a_folders_pull_requests_show_in_its_panel_alone() {
    let gh = StubGh::new();
    let (mut ui, key) = open_pr_session("folder-prs", Some(&gh), |fake, session| {
        fake.hold_repositories(session, six());
        fake.edit_pull_requests(session, |set| set.repos_left_out = 12);
    });
    open_list(&mut ui);
    ui.wait_until("the open ones", |window, _, _| {
        [("app", 12), ("tools", 12), ("site", 8)]
            .iter()
            .all(|&(name, number)| is_visible(window, row(name, number)))
    });
    let tops = [("app", 12), ("site", 8), ("tools", 12)]
        .map(|(name, number)| ui.bounds_of(row(name, number)).top());
    assert!(tops.is_sorted(), "the most pressing first: {tops:?}");
    let missing = ui.label("pr-missing");
    assert_eq!(
        missing.as_deref(),
        Some("Not listed: 12 more repositories.")
    );
    ui.act(|window, _| {
        assert!(!is_visible(window, row("billing", 31)), "it is folded");
        assert!(!is_visible(window, "title-pr"));
        assert!(!is_visible(window, "session-local-new-pr"));
    });
    ui.cx.update(|cx| {
        let prs = ui.app.read(cx).pull_requests().read(cx);
        assert_eq!(prs.mark(&key), None);
    });
    shots(&mut ui, "list");
    pr_overview::resize(&mut ui, 2000.);
    shots(&mut ui, "list-narrow");
    pr_overview::resize(&mut ui, 700.);

    ui.click("pr-github.com/acme/tools#12");
    ui.wait_until("its checks", |window, _, _| {
        shows_pr(window, "Print the version") && is_visible(window, "pull-request-check-0")
    });
    shots(&mut ui, "opened");
    assert_eq!(owner_and_unlinks(&mut ui), (None, Vec::new()));
    click_pr_menu_item(&mut ui, "Convert to draft");
    ui.wait_for_daemon("the act", |fake| last_action(fake).is_some());
    let acted = last_action(ui.fake()).expect("an act");
    assert_eq!(acted.pull_request.to_string(), "acme/tools#12");
    ui.wait_for_daemon("it read again", |fake| fresh_shows(fake, &key) > 0);
    assert!(shown(ui.fake(), &key.id)
        .iter()
        .all(|id| id == "acme/tools#12"));

    // Another, by a link in the transcript.
    open_link(&mut ui, "acme/app/pull/12");
    ui.wait_until("the other #12", |window, _, _| {
        shows_pr(window, "Keep the cart when a session expires")
    });
    assert_eq!(*ui.handed.borrow(), []);

    // Linked as well, it is the session's own, and shows once.
    ui.fake().edit_pull_requests(&key.id, |set| {
        let (state, rollup) = (PullRequestState::Open, PullRequestRollup::Failing);
        set.linked = vec![of("app", link(12, "Keep the cart", state, rollup))];
    });
    ui.wait_until("the title bar's mark", |window, _, _| {
        is_visible(window, "title-pr")
    });
    let unlink = ["Unlink and end the agent's watch", "Unlink"].map(str::to_owned);
    let (owner, unlinks) = owner_and_unlinks(&mut ui);
    assert_eq!((owner, unlinks.as_slice()), (None, &unlink[1..]));
    ui.click("pr-back");
    wait_for_row(&mut ui, "app", 12);
    ui.act(|window, _| {
        assert_eq!(window.find_all(row("app", 12)).len(), 1);
    });
}

/// The PR on screen never becomes another as its repository moves to another
/// branch: like a branch's, it goes back to the list. Once the folder no
/// longer holds the repository, nothing asks for it again.
#[test]
fn a_repository_that_moves_on_doesnt_swap_the_pr_on_screen() {
    let (mut ui, key) = open_pr_session("folder-prs-moves", None, |fake, session| {
        fake.hold_repositories(session, six());
    });
    open_list(&mut ui);
    wait_for_row(&mut ui, "tools", 12);
    ui.click("pr-github.com/acme/tools#12");
    ui.wait_until("the PR", |window, _, _| {
        shows_pr(window, "Print the version")
    });
    let looks = |set: &mut SessionPullRequests, lookup| {
        let tools = |repo: &&mut RepoPullRequest| repo.folder.as_str() == "/work/tools";
        set.repos.iter_mut().find(tools).unwrap().branch.lookup = lookup;
    };
    ui.fake()
        .edit_pull_requests(&key.id, |set| looks(set, BranchLookup::Looking));
    ui.wait_until("it looked up", |window, _, _| {
        !is_visible(window, "pull-request-title") && is_visible(window, "pr-back")
    });
    ui.fake().hold_repositories(&key.id, six());
    ui.wait_until("the same one", |window, _, _| {
        shows_pr(window, "Print the version")
    });

    let mut moved = six();
    moved[1] = on_branch(
        "tools",
        passed(13, "Read a config", PullRequestMergeable::Clean),
    );
    ui.fake().hold_repositories(&key.id, moved);
    wait_for_row(&mut ui, "tools", 13);
    ui.act(|window, _| assert!(is_visible(window, "pr-overview")));

    ui.click("pr-github.com/acme/tools#13");
    ui.wait_until("the other PR", |window, _, _| {
        shows_pr(window, "Read a config")
    });
    ui.fake()
        .edit_pull_requests(&key.id, |set| drop(set.repos.remove(1)));
    ui.wait_until("the list without it", |window, _, _| {
        is_visible(window, "pr-overview") && !is_visible(window, row("tools", 13))
    });
    ui.wait_until("the shows answered", |_, cx, app| {
        !app.pull_requests().read(cx).is_showing()
    });
    let asked = shows(&ui, &key).len();
    let lists = ui.fake().pull_request_lists();
    ui.cx.advance_clock(Duration::from_mins(1));
    ui.wait_for_daemon("the minute's list", |fake| {
        fake.pull_request_lists() > lists
    });
    assert_eq!(shows(&ui, &key).len(), asked);
}

/// With no pull request on any branch the panel says so, and why if they
/// couldn't be read.
#[test]
fn a_folder_without_pull_requests_says_so() {
    let none = || ["app", "tools", "docs"].map(|name| repo(name, BranchLookup::None));
    let (mut ui, key) = open_pr_session("folder-prs-none", None, |fake, session| {
        fake.hold_repositories(session, none().to_vec());
    });
    open_list(&mut ui);
    let nothing = "No pull requests on the branches of this folder's repositories.";
    ui.wait_for_label("pr-empty", nothing);
    shots(&mut ui, "empty");
    ui.fake().edit_pull_requests(&key.id, |set| {
        for repo in &mut set.repos {
            repo.branch.lookup = BranchLookup::Looking;
            repo.branch.trouble = Some(PullRequestTrouble::SignedOut {
                host: "github.com".to_owned(),
            });
        }
    });
    ui.wait_until("why not", |window, _, _| {
        is_visible(window, "pr-unavailable")
    });
    shots(&mut ui, "signed-out");
    ui.cx.update(|cx| {
        let prs = ui.app.read(cx).pull_requests().read(cx);
        let why = prs.listing(&key).trouble.expect("why");
        assert!(why.contains("isn't signed in to github.com"), "{why}");
    });
}

/// In a lead's panel, a worker's link wins over the lead's folder, and one
/// only the folder has opens as the lead's. The folder adds nothing to how
/// far the lead got.
#[test]
fn a_workers_link_wins_over_its_leads_folder() {
    let home = tempfile::tempdir().expect("a rho home");
    let daemon = a_lead(&home);
    let (state, rollup) = (PullRequestState::Open, PullRequestRollup::Failing);
    let cart = "Keep the cart when a session expires";
    let linked = of("app", link(12, cart, state, rollup));
    links(&daemon, "w1", vec![linked]);
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("folder-prs-lead", daemon.target(), Some(daemon), machines);
    open_panel(&mut ui, "session-local-lead");
    wait_for_row(&mut ui, "app", 12);
    let facts = |ui: &mut Harness| {
        ui.act(|window, cx| window.hover("session-view", cx));
        session_card::facts(ui, "session-local-lead")
    };
    let before = facts(&mut ui);
    assert!(
        before.contains(&"0 of 1 merged, 1 failing".to_owned()),
        "{before:?}"
    );
    ui.fake().hold_repositories(&"lead".into(), six());
    wait_for_row(&mut ui, "tools", 12);
    assert_eq!(facts(&mut ui), before);
    ui.act(|window, cx| {
        assert!(!is_visible(window, "title-pr"));
        window.hover("session-view", cx);
    });
    ui.settle();
    shots(&mut ui, "list");

    let folder = SessionKey::local("lead");
    for (name, owner) in [("app", Some("Lex numbers")), ("tools", None)] {
        ui.act(|window, cx| window.click(row(name, 12), cx));
        ui.wait_until("the PR", |window, _, _| {
            is_visible(window, "pull-request-title")
        });
        assert_eq!(ui.label("pull-request-owner").as_deref(), owner, "{name}");
        ui.click("pr-back");
    }
    ui.wait_for_daemon("the folder's read as the lead's", |fake| {
        shown(fake, &folder.id) == ["acme/tools#12"]
    });
}
