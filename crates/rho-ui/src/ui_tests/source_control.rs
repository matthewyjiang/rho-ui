//! The forges a machine's daemon chooses: what a pull request offers
//! because of them, and Settings → Source control.

use rho_ui_core::{GhTokenSource, PullRequestActionKind};

use super::*;

/// A PR offers only what its forge can do, and doing it waits for no list
/// of the machine's forges, which takes up to a minute while one hangs.
#[test]
fn a_pr_offers_what_its_forge_can_do_and_needs_no_list_to_do_it() {
    let pictures = serve_pictures();
    let (mut ui, _) = open_pr_surface_with("source-control-actions", None, |fake, session| {
        fake.open_pull_request(session, &pictures);
        fake.edit_pull_request_details(|detail| {
            detail.actions = vec![PullRequestActionKind::Draft];
        });
        fake.hold(Answers::ForgeLists);
    });
    ui.wait_until("Convert to draft", |window, _, _| {
        is_usable(window, "pull-request-draft")
    });
    ui.act(|window, _| {
        assert!(!is_visible(window, "pull-request-merge"));
        assert!(window.try_find("pull-request-comment-box").is_none());
    });
    ui.shot("draft-only");
    ui.click("pull-request-draft");
    ui.wait_for_daemon("the conversion", |fake| last_action(fake).is_some());
    assert_eq!(
        last_action(ui.fake()),
        Some(acted(ForgePullRequestAction::Draft))
    );
    assert_eq!(ui.fake().waiting(Answers::ForgeLists), 1, "still listing");
    ui.fake().release(Answers::ForgeLists);
}

/// A PR's actions are whole in the narrowest panel.
#[test]
fn a_prs_actions_fit_the_narrowest_panel() {
    let pictures = serve_pictures();
    let (mut ui, _) = open_pr_surface_with("source-control-narrow", None, |fake, session| {
        fake.open_pull_request(session, &pictures);
        fake.edit_pull_request_details(|detail| {
            detail.actions = vec![PullRequestActionKind::Merge, PullRequestActionKind::Draft];
        });
    });
    ui.wait_until("both actions", |window, _, _| {
        window.try_find("pull-request-merge").is_some()
            && window.try_find("pull-request-draft").is_some()
    });
    super::pr_overview::resize(&mut ui, 2000.);
    ui.settle();
    let panel = ui.bounds_of("right-panel");
    for action in ["pull-request-merge", "pull-request-draft"] {
        let at = ui.bounds_of(action);
        assert!(at.right() <= panel.right(), "{action} is cut off: {at:?}");
    }
}

/// What a forge leaves out of a PR is not shown, rather than as zeros, a
/// bare "@" or an arrow between no branches.
#[test]
fn a_pr_shows_only_what_its_forge_told() {
    const PARTS: [&str; 3] = [
        "pull-request-author",
        "pull-request-branches",
        "pull-request-size",
    ];
    let pictures = serve_pictures();
    let (mut ui, _) = open_pr_surface_with("source-control-left-out", None, |fake, session| {
        fake.open_pull_request(session, &pictures);
        fake.edit_pull_request_details(|detail| {
            detail.author.clear();
            // One branch alone says nothing.
            detail.head.clear();
            detail.counts_incomplete = true;
        });
    });
    ui.wait_until("the PR", |window, _, _| {
        is_usable(window, "pull-request-refresh") && is_visible(window, "pull-request-merge")
    });
    ui.act(|window, _| {
        for part in PARTS {
            assert!(window.try_find(part).is_none(), "{part}");
        }
    });
    ui.shot("left-out");
    ui.fake().edit_pull_request_details(|detail| {
        detail.author = "ana".to_owned();
        detail.head = "fix/login".to_owned();
        detail.counts_incomplete = false;
    });
    ui.click("pull-request-refresh");
    ui.wait_until("all of it", |window, _, _| {
        PARTS.iter().all(|&part| is_visible(window, part))
    });
    ui.shot("told");
}

/// While the machine's forges are being listed, a PR's images load without
/// a sign-in, and one the forge answers with a page to sign in on still
/// shows as loading. If the list has no working sign-in, it then counts as
/// missing, with no second fetch. On a Refresh after signing in, it is
/// fetched again signed before it counts as missing.
#[test]
fn a_prs_images_dont_wait_for_the_forges() {
    let pictures = picture::test::serve();
    let why = "GitHub refused its token.".to_owned();
    let refused = GhAccount::new("github.com", "", true, GhAuth::Refused { why });
    let refused = gh_forge("github.com", ForgeSource::BuiltIn).with_accounts(vec![refused]);
    let (mut ui, key) = open_pr_surface_with("source-control-images", None, |fake, session| {
        fake.open_pull_request_with_images(session, &pictures.address);
        fake.edit_pull_request_details(|detail| {
            detail.body = detail.body.replace("/gone.png", "/login.png");
        });
        fake.set_forges(vec![refused]);
        fake.hold(Answers::ForgeLists);
    });
    let id = PullRequestId::new("github.com", "acme", "widgets", 12);
    let body = ui.cx.update(|cx| {
        let prs = ui.app.read(cx).pull_requests().read(cx);
        let detail = prs.detail(&key.machine, &id).expect("its detail");
        detail.body.clone()
    });
    let row = |starts: &str| -> SharedString {
        let start = body.find(starts).expect("the description holds it");
        format!("image-{start}-0").into()
    };
    let (icon, missing) = (row("<img"), row("![A missing"));
    let fetched = || {
        let requests = pictures.requests();
        requests.iter().filter(|path| *path == "/login.png").count()
    };
    let shows = |ui: &mut Harness, within: &SharedString, id: &'static str| {
        ui.frame();
        ui.cx
            .update_window(ui.window, |_, window, _| {
                window.within(within.clone()).try_find(id).is_some()
            })
            .expect("window is open")
    };
    let failed = |ui: &mut Harness| shows(ui, &missing, "picture-failed");
    ui.poll(
        WAIT,
        "an image, and the missing one asked for",
        |ui| shows(ui, &icon, "picture") && fetched() == 1,
        Harness::labels_seen,
    );
    ui.settle();
    assert_eq!(ui.fake().waiting(Answers::ForgeLists), 1, "still listing");
    assert!(!failed(&mut ui), "it may load once signed in");
    ui.fake().release(Answers::ForgeLists);
    ui.poll(
        WAIT,
        "the missing one's failure",
        failed,
        Harness::labels_seen,
    );
    assert_eq!(fetched(), 1, "with no sign-in, nothing to ask again with");

    StubGh::new().install(ui.fake());
    ui.fake().hold(Answers::ForgeLists);
    ui.click("pull-request-refresh");
    ui.wait_until("the missing one asked for again", |_, _, _| fetched() == 2);
    ui.settle();
    assert!(!failed(&mut ui), "it may load once signed in");
    ui.fake().release(Answers::ForgeLists);
    ui.poll(WAIT, "its failure, signed in", failed, Harness::labels_seen);
    assert_eq!(fetched(), 3);
}

/// A rho from before it chose forges is never asked for one: its PRs show
/// with nothing to do to them but update rho, and Settings says so too.
#[test]
fn an_older_rho_reads_prs_and_does_nothing_to_them() {
    let pictures = serve_pictures();
    let script = Script {
        host: HostMethods::NoForges,
        ..Script::default()
    };
    let gh = StubGh::new();
    let (mut ui, _) = open_pr_session_on(
        "source-control-older-rho",
        script,
        Some(&gh),
        |fake, session| fake.open_pull_request(session, &pictures),
    );
    show_branch_pr(&mut ui);
    ui.wait_until("what to update", |window, _, _| {
        is_visible(window, "pull-request-actions-outdated")
    });
    ui.act(|window, _| {
        assert!(!is_visible(window, "pull-request-merge"));
        assert!(window.try_find("pull-request-comment-box").is_none());
    });
    shots(&mut ui, "pr");
    pr_overview::resize(&mut ui, 2000.);
    shots(&mut ui, "pr-narrow");

    open_settings(&mut ui);
    open_settings_page(&mut ui, "Source control");
    ui.act(|window, _| {
        assert!(!is_visible(window, "source-control-github.com"));
        assert!(!is_visible(window, "source-control-refresh"));
    });
    shots(&mut ui, "settings");
    scale_window(&mut ui, 100, (360., 740.));
    shots(&mut ui, "settings-narrow");
    assert_eq!(ui.fake().forge_lists(), 0);
}

/// A linked PR on a host nothing serves says how to have it served: the
/// command that signs `gh` in to that host, not to github.com.
#[test]
fn a_pr_no_forge_serves_says_how_to_have_it_served() {
    let host = "ghe.example.com";
    let (mut ui, key) = open_pr_surface("source-control-no-forge", None);
    ui.fake().edit_pull_requests(&key.id, |set| {
        let mut link = linked_pr(host, 7, "Tools", PullRequestLinkOrigin::User);
        link.summary = None;
        link.trouble = Some(PullRequestTrouble::NoForge {
            host: host.to_owned(),
        });
        set.linked.push(link);
    });
    ui.click("pr-back");
    let row = SharedString::from(format!("pr-{host}/acme/widgets#7"));
    ui.wait_until("the link", |window, _, _| is_visible(window, row.clone()));
    ui.act(|window, cx| window.click(row.clone(), cx));
    ui.wait_until("its trouble", |window, _, _| {
        is_visible(window, "pull-request-trouble")
    });
    let shown = Shown {
        session: key,
        which: Which::Linked(PullRequestId::new(host, "acme", "widgets", 7)),
    };
    ui.cx.update(|cx| {
        let prs = ui.app.read(cx).pull_requests().read(cx);
        let trouble = prs.reading(&shown).trouble.expect("why");
        assert!(trouble.contains("gh auth login --hostname ghe.example.com"));
    });
    shots(&mut ui, "pr");
    pr_overview::resize(&mut ui, 2000.);
    shots(&mut ui, "pr-narrow");
}

/// Settings → Source control lists every forge of the machine, a broken one
/// hiding no other. A token GitHub refused offers the command that signs in
/// again, but not when a variable holds it, which a sign-in can't replace.
/// Refresh keeps them on screen until the daemon answers.
#[test]
fn source_control_lists_every_forge() {
    let refused = |host: &str| {
        let why = "GitHub refused its token.".to_owned();
        GhAccount::new(host, "", true, GhAuth::Refused { why })
    };
    let octocat = GhAccount::new("github.com", "octocat", true, GhAuth::SignedIn).with_details(
        Some("ssh".to_owned()),
        Some(GhTokenSource::Keyring),
        Some("repo, workflow".to_owned()),
    );
    let variable = GhTokenSource::Variable {
        name: "GH_TOKEN".to_owned(),
    };
    let adapter = ForgeKind::Adapter {
        program: HostPath::new("/home/me/bin/rho-forge-gitlab"),
    };
    let broken = ForgeState::Broken {
        why: "It did not answer within 60 s.".to_owned(),
    };
    let github = gh_forge("github.com", ForgeSource::BuiltIn);
    let forges = vec![
        github.clone().with_accounts(vec![octocat]),
        gh_forge("a.example.com", ForgeSource::SignedIn)
            .with_accounts(vec![refused("a.example.com")]),
        gh_forge("b.example.com", ForgeSource::Config).with_accounts(vec![refused(
            "b.example.com",
        )
        .with_details(None, Some(variable), None)]),
        ListedForge::new("gitlab.com", "GitLab", adapter, ForgeSource::Config, broken),
    ];
    let daemon = FakeDaemon::start(Script::default());
    daemon.set_forges(forges);
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open(
        "source-control",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Source control");
    // Tall enough to draw every forge.
    scale_window(&mut ui, 100, (1024., 1500.));
    let account = "source-control-github.com-account-0";
    ui.wait_until("the forges", |window, _, _| {
        window.try_find("source-control-gitlab.com").is_some()
    });
    assert_eq!(ui.label(account).as_deref(), Some("@octocat"));
    ui.act(|window, _| {
        assert!(window
            .try_find("source-control-a.example.com-sign-in-0")
            .is_some());
        assert!(window
            .try_find("source-control-b.example.com-sign-in-0")
            .is_none());
    });
    shots(&mut ui, "forges");
    // A phone's width, where Settings shows the page alone.
    scale_window(&mut ui, 100, (360., 1500.));
    ui.act(|window, _| {
        for id in [account, "source-control-refresh", "settings-back"] {
            assert!(
                narrow_window::is_in_settings(window, id),
                "{id} leaves the dialog"
            );
        }
    });
    shots(&mut ui, "forges-narrow");
    scale_window(&mut ui, 100, (1024., 1500.));

    ui.fake().set_forges(vec![github]);
    ui.fake().hold(Answers::ForgeLists);
    ui.click("source-control-refresh");
    ui.wait_for_daemon("the forges asked for again", |fake| {
        fake.waiting(Answers::ForgeLists) == 1
    });
    ui.act(|window, _| assert!(window.try_find(account).is_some(), "kept meanwhile"));
    ui.fake().release(Answers::ForgeLists);
    ui.wait_until("the account gone, with how to sign in", |window, _, _| {
        window
            .try_find("source-control-github.com-sign-in")
            .is_some()
            && window.try_find("source-control-gitlab.com").is_none()
    });
    shots(&mut ui, "signed-out");
}
