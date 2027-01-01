//! The footer opens one temporary view across connected machines.

mod usage;

use gpui_kit::component::{Theme, ThemeMode};
use rho_ui_core::{
    fake_daemon::{LimitsReadParams, LimitsScope, LimitsSection, LimitsSectionId},
    LimitsOrigin, LimitsSample, LimitsWindow,
};

use super::*;

fn section(id: &str, label: &str, left: Option<f64>) -> LimitsSection {
    let mut section = LimitsSection::new(LimitsSectionId::new(id.into()), label.into());
    section.refreshable = true;
    let mut window = LimitsWindow::new("Weekly".into());
    window.remaining_percent = left;
    let now = crate::time::now_unix();
    window.resets_at_unix = Some(now + 2 * 24 * 60 * 60);
    section.sample = Some(LimitsSample::new(LimitsOrigin::Cached, now, vec![window]));
    section
}

fn anonymous() -> LimitsSection {
    let mut proxy = section(
        &format!("cliproxyapi:{}", "a".repeat(64)),
        "CLIProxyAPI (daemon)",
        None,
    );
    let sample = proxy.sample.as_mut().unwrap();
    sample.partial = true;
    sample.windows[0].label = "Account 1 / Window 1".into();
    proxy.refreshable = false;
    proxy
}

fn two_machines() -> (Harness, FakeDaemon, LimitsSection) {
    let local = FakeDaemon::start(Script::default());
    local.save_session("guide", Path::new("/tmp"), "Review the changelog");
    let remote = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(socket) = remote.target() else {
        unreachable!()
    };
    let codex = section("codex", "Codex", Some(64.));
    let mut claude = section("claude", "Claude Code", Some(0.));
    claude.refreshable = false;
    claude.sample.as_mut().unwrap().origin = LimitsOrigin::Observed;
    local.answer_limits(vec![codex.clone(), claude]);
    remote.answer_limits(vec![codex.clone(), anonymous()]);
    remote.hold(Answers::Limits);
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("workstation")];
    let ui = Harness::open_with(
        "limits",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("workstation".into(), socket)],
            ..Machines::default()
        },
    );
    (ui, remote, codex)
}

/// Waits for the readings the page asked for as it opened.
fn wait_for_readings(ui: &mut Harness) {
    ui.wait_until("new readings", |w, _, _| is_usable(w, "limits-refresh"));
}

fn check_toolbar(ui: &mut Harness) {
    ui.shot("all");
    shots(ui, "providers");
    scale_window(ui, 100, (390., 844.));
    shots(ui, "providers-phone");
    scale_window(ui, 100, (1200., 800.));
    let heading = ui.bounds_of("limits-provider-0");
    for id in ["limits-filter", "limits-refresh"] {
        assert!(
            ui.bounds_of(id).bottom() < heading.top(),
            "{id} belongs above all providers"
        );
    }
}

/// Equal readings stay separate. A slow machine doesn't block the other,
/// and refreshing a selection rediscovers only that machine's providers.
#[test]
fn compare_and_refresh_selection() {
    let (mut ui, remote, mut codex) = two_machines();
    ui.wait_until("saved session", |w, _, _| {
        is_visible(w, "session-local-guide")
    });
    ui.click("session-local-guide");
    ui.wait_for_session("session", |s| s.id().as_str() == "guide");
    let draft = "Update the setup guide and show me the diff.";
    ui.type_in(draft);
    ui.act(|w, cx| Theme::change(ThemeMode::Light, Some(w), cx));
    ui.search_sidebar("guide");
    ui.shot("entry");
    assert_eq!(ui.fake().limits_reads(), []);
    ui.click("open-limits");
    ui.wait_for_label("limits-local-0-0", "Weekly: 64% left");
    ui.wait_until("remote snapshot", |_, _, _| {
        remote.waiting(Answers::Limits) == 1
    });
    wait_for_readings(&mut ui);
    ui.shot("loading");
    remote.release(Answers::Limits);
    ui.wait_for_label("limits-workstation-1-0", "Account 1 · Window 1: Unknown");
    ui.wait_for_label("limits-workstation-0-0", "Weekly: 64% left");
    ui.wait_for_label("source-limits-local-0", "local: ");
    ui.wait_for_label("source-limits-workstation-0", "workstation: ");
    check_toolbar(&mut ui);
    scale_window(&mut ui, 100, (720., 640.));
    ui.act(|w, cx| Theme::change(ThemeMode::Dark, Some(w), cx));
    ui.settle();
    ui.shot("rail");
    ui.click("toggle-sidebar");
    ui.settle();
    ui.shot("narrow");
    let snapshot = LimitsReadParams::snapshot(LimitsScope::Stored);
    let refresh = LimitsReadParams::refresh(LimitsScope::Stored, codex.id.clone());
    let opened = [snapshot.clone(), refresh.clone()];
    assert_eq!(ui.fake().limits_reads(), opened);
    assert_eq!(remote.limits_reads(), opened);
    ui.fake().answer_limits(vec![codex.clone()]);
    codex.sample.as_mut().unwrap().windows[0].remaining_percent = Some(0.2);
    remote.answer_limits(vec![codex.clone()]);
    remote.hold(Answers::Limits);
    ui.click("limits-refresh");
    ui.wait_until("remote pending", |_, _, _| {
        remote.waiting(Answers::Limits) == 1
    });
    ui.click("limits-filter");
    click_menu_item(&mut ui, "workstation");
    ui.wait_for_label("limits-workstation-0-0", "Weekly: 64% left");
    ui.act(|w, _| {
        assert!(!is_visible(w, "limits-local-0-0"));
        assert!(!is_usable(w, "limits-refresh"));
    });
    ui.shot("filtered");
    remote.release(Answers::Limits);
    ui.wait_for_label("limits-workstation-0-0", "Weekly: <1% left");
    wait_for_readings(&mut ui);
    codex.sample.as_mut().unwrap().windows[0].remaining_percent = Some(64.);
    codex.failure = Some(rho_ui_core::LimitsFailure::Unavailable);
    remote.answer_limits(vec![codex]);
    ui.click("limits-refresh");
    ui.wait_for_label("limits-workstation-0-0", "Weekly: 64% left");
    wait_for_readings(&mut ui);
    ui.click("limits-filter");
    click_menu_item(&mut ui, "All machines");
    ui.wait_for_label("limits-local-0-0", "Weekly: 64% left");
    ui.wait_for_label("limits-workstation-0-0", "Weekly: 64% left");
    ui.shot("split");
    assert_eq!(ui.label("limits-workstation-1-0"), None);
    assert_eq!(ui.label("limits-local-1-0"), None);
    assert_eq!(ui.fake().limits_reads()[2..], opened);
    assert_eq!(
        remote.limits_reads()[2..],
        [snapshot.clone(), refresh.clone(), snapshot, refresh]
    );
    remote.answer_limits(Vec::new());
    remote.restart();
    ui.wait_until("machine empty after restart", |w, _, _| {
        is_visible(w, "limits-workstation-empty")
    });
    assert_eq!(
        ui.label("limits-local-0-0").as_deref(),
        Some("Weekly: 64% left")
    );
    assert_eq!(ui.label("limits-workstation-0-0"), None);
    ui.click("limits-back");
    ui.wait_until("return", |w, _, _| is_visible(w, "session-title"));
    assert_eq!(ui.session().id().as_str(), "guide");
    assert_eq!(ui.composer_text(), draft);
    ui.wait_until("focus restored to search", |window, cx, app| {
        app.sidebar_search(cx).is_focused(window)
    });
    ui.shot("return");
}

/// A provider whose reading fails as the page opens keeps its last one, and
/// takes no other provider's with it.
#[test]
fn a_failed_reading_leaves_the_others() {
    let mut ui = Harness::start("limits-failed", Script::default());
    let codex = section("codex", "Codex", Some(64.));
    ui.fake().refuse_limit(codex.id.clone());
    ui.fake()
        .answer_limits(vec![codex, section("claude", "Claude Code", Some(24.))]);
    ui.click("open-limits");
    wait_for_readings(&mut ui);
    let failed = ui.label("source-limits-local-0").expect("a failure");
    assert!(failed.contains("Refresh failed"), "{failed}");
    // A duplicate section makes the entire rediscovery unavailable.
    let duplicate = section("codex", "Codex", Some(99.));
    ui.fake().answer_limits(vec![duplicate.clone(), duplicate]);
    ui.click("limits-refresh");
    wait_for_readings(&mut ui);
    let failed = ui.label("source-limits-local-1").expect("failed discovery");
    assert!(failed.contains("Refresh failed"), "{failed}");
    for (row, left) in [("limits-local-0-0", 64), ("limits-local-1-0", 24)] {
        assert_eq!(ui.label(row), Some(format!("Weekly: {left}% left")));
    }
}

/// What was read hours ago, or before its window reset, doesn't pass for
/// what is left now, even in rows that are folded or stand for an account.
#[test]
fn an_outdated_reading_says_so() {
    use rho_ui_core::{LimitsProxyKind, LimitsProxyProvider, LimitsProxyWindow};
    let (mut ui, remote, mut codex) = two_machines();
    let sample = codex.sample.as_mut().expect("a sample");
    sample.at_unix -= 3 * 60 * 60;
    sample.windows[0].resets_at_unix = Some(sample.at_unix + 60 * 60);
    let mut monitor = anonymous();
    let mut skipped = LimitsWindow::new("Monitor".into());
    skipped.note = Some("2 skipped: no supported quota route".into());
    monitor.sample.as_mut().unwrap().windows.push(skipped);
    let window = &mut monitor.sample.as_mut().expect("a sample").windows[0];
    window.label = "Codex 1 / 5-hour".into();
    window.remaining_percent = Some(3.);
    window.resets_at_unix = Some(crate::time::now_unix() - 60);
    let mut proxy = LimitsProxyWindow::new(LimitsProxyProvider::Codex, std::num::NonZeroUsize::MIN);
    proxy.kind = Some(LimitsProxyKind::FiveHour);
    window.proxy = Some(proxy);
    ui.fake().answer_limits(vec![codex.clone(), monitor]);
    remote.answer_limits(vec![codex]);
    remote.release(Answers::Limits);
    ui.click("open-limits");
    ui.wait_for_label("source-limits-local-0", "local: Read 3 hours ago");
    ui.wait_for_label(
        "source-limits-workstation-0",
        "workstation: Read 3 hours ago",
    );
    for note in ["limits-local-0-0-note", "limits-local-1-summary-0-note"] {
        assert_eq!(ui.label(note).as_deref(), Some("Has reset since"), "{note}");
    }
    ui.settle();
    ui.act(|w, cx| w.hover("source-limits-local-1", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("why the reading is partial", |w, _, _| {
        is_visible(w, "tooltip")
    });
    ui.shot("outdated");
}

/// Completing a launch replaces the draft behind Limits, not the page the
/// user switched to while the checkout was opening.
#[test]
fn background_launch_while_comparing() {
    let dir = tempfile::tempdir().unwrap();
    let (main, _) = crate::repo::fake_worktree(dir.path());
    let daemon = FakeDaemon::start(Script::default());
    let mut ui = Harness::open(
        "limits-launch",
        daemon.target(),
        Some(daemon),
        Projects::of([main.clone()]),
    );
    ui.choose_new("Session");
    ui.click(format!("project-local:{}", main.display()).leak());
    ui.wait_until("draft", in_checkout(&main, Checkout::Local));
    ui.click("project-checkout");
    click_label(&mut ui, "New worktree");
    ui.wait_until("new checkout", in_checkout(&main, Checkout::NewWorktree));
    ui.fake().hold(Answers::Attaches);
    ui.send("report");
    ui.wait_for_daemon("launch", |f| f.waiting(Answers::Attaches) > 0);
    ui.click("open-limits");
    ui.wait_until("comparing", |w, _, _| is_usable(w, "limits-back"));
    ui.fake().release(Answers::Attaches);
    ui.wait_for_session("started", |s| {
        matches!(s.entries().last(), Some(Entry::Agent(_)))
    });
    let started = ui.session().id().clone();
    ui.click("limits-back");
    ui.wait_until("started session", |w, _, _| is_visible(w, "session-title"));
    assert_eq!(ui.session().id(), &started);
}

/// A turn can discover an external sign-out while its conversation is
/// behind Limits. A pending reading from before that change must go too.
#[test]
fn sign_out_on_the_same_connection() {
    let mut ui = Harness::start("limits-sign-out", Script::default());
    let local = MachineId::local();
    ui.wait_until("signed in", |_, cx, app| {
        app.auths()
            .read(cx)
            .profile(&local, KEY_AUTH)
            .is_some_and(|p| p.status == rho_ui_core::AuthStatus::SignedIn)
    });
    ui.fake()
        .answer_limits(vec![section("codex", "Codex", Some(80.))]);
    ui.click("open-limits");
    ui.wait_for_label("limits-local-0-0", "Weekly: 80% left");
    wait_for_readings(&mut ui);
    ui.fake().hold(Answers::Limits);
    ui.click("limits-refresh");
    ui.wait_for_daemon("pending refresh", |f| f.waiting(Answers::Limits) == 1);
    ui.fake().set_api_key(KEY_AUTH, None);
    ui.fake().answer_limits(Vec::new());
    let app = ui.app.clone();
    ui.act(|_, cx| {
        let auths = app.read(cx).auths().clone();
        auths.update(cx, |auths, cx| auths.refresh(&local, cx));
    });
    ui.wait_until("signed out", |_, cx, app| {
        app.auths()
            .read(cx)
            .profile(&local, KEY_AUTH)
            .is_some_and(|p| p.status != rho_ui_core::AuthStatus::SignedIn)
    });
    ui.act(|w, _| assert!(!is_visible(w, "limits-local-0-0")));
    ui.fake().release(Answers::Limits);
    ui.wait_until("no previous readings", |w, _, _| {
        is_visible(w, "limits-empty")
    });
}

/// A refresh sent in one visit cannot restore revoked readings on the next.
#[test]
fn late_refresh_after_leaving() {
    let mut ui = Harness::start("limits-return", Script::default());
    let row = section("codex", "Codex", Some(80.));
    ui.fake().answer_limits(vec![row]);
    ui.click("open-limits");
    ui.wait_for_label("limits-local-0-0", "Weekly: 80% left");
    wait_for_readings(&mut ui);
    ui.fake().hold(Answers::Limits);
    ui.click("limits-refresh");
    ui.wait_for_daemon("refresh sent", |f| f.waiting(Answers::Limits) == 1);
    ui.act(|w, _| assert!(!is_usable(w, "limits-refresh")));
    ui.click("limits-back");
    ui.fake().answer_limits(Vec::new());
    ui.click("open-limits");
    ui.act(|w, _| assert!(!is_visible(w, "limits-local-0-0")));
    ui.fake().release(Answers::Limits);
    ui.wait_until("no visible sources", |w, _, _| {
        is_visible(w, "limits-empty")
    });
    ui.fake()
        .answer_limits(vec![section("antigravity", "Antigravity", Some(75.))]);
    ui.click("limits-refresh");
    ui.wait_for_label("limits-local-0-0", "Weekly: 75% left");
    wait_for_readings(&mut ui);
    assert_eq!(
        ui.fake()
            .limits_reads()
            .last()
            .unwrap()
            .refresh
            .as_ref()
            .unwrap()
            .as_str(),
        "antigravity"
    );
}

/// Completing the existing agent login must refresh the affected provider,
/// without waiting for another visit.
#[test]
fn signing_in_refreshes_the_signed_out_provider() {
    use rho_ui_core::{fake_daemon::runtime_logins::AGENT_CODE, LimitsFailure, RuntimeSignInState};
    let daemon = FakeDaemon::start(Script::default());
    daemon.sign_in_agents(RuntimeSignInState::SignedOut, RuntimeSignInState::SignedOut);
    let mut ui = Harness::start_on("limits-login", daemon, &[]);
    let mut row = section("claude-code", "Claude Code", None);
    row.failure = Some(LimitsFailure::SignedOut);
    row.sample = None;
    ui.fake().answer_limits(vec![row]);
    ui.click("open-limits");
    ui.wait_for_label("source-limits-local-0", "local: Signed out");
    wait_for_readings(&mut ui);
    ui.click("limits-local-0-sign-in");
    super::agent_sign_in::wait_for_page(&mut ui);
    let before = ui.fake().limits_reads().len();
    let signed_in = section("claude-code", "Claude Code", Some(82.));
    ui.fake().answer_refresh(vec![signed_in.clone()]);
    super::agent_sign_in::paste_code(&mut ui, AGENT_CODE);
    ui.wait_for_label("limits-local-0-0", "Weekly: 82% left");
    assert_eq!(
        ui.fake().limits_reads()[before..],
        [
            LimitsReadParams::snapshot(LimitsScope::Stored),
            LimitsReadParams::refresh(LimitsScope::Stored, signed_in.id)
        ]
    );
}

mod subscriptions {
    use super::*;
    use rho_ui_core::{
        LimitsProxyKind as Kind, LimitsProxyProvider as Provider, LimitsProxyWindow,
    };
    use std::num::{NonZeroU8, NonZeroUsize};

    fn monitor(claude: [u8; 2], codex: [u8; 2]) -> LimitsSection {
        use Kind::{FiveHour, Weekly, WeeklyFable};
        use Provider::{Claude, Codex, Mistral};
        let weekly = Some(Weekly);
        let fable = Some(WeeklyFable);
        let windows = [
            (
                Claude,
                1,
                weekly,
                claude[0],
                "Claude 1 / Weekly",
                100.,
                8685,
            ),
            (Claude, 1, fable, 0, "Claude 1 / Weekly Fable", 100., 8745),
            (Claude, 2, weekly, claude[1], "Claude 2 / Weekly", 90., 6045),
            (Claude, 2, fable, 0, "Claude 2 / Weekly Fable", 82., 6105),
            (Codex, 3, weekly, codex[0], "Codex 3 / Weekly", 0., 1455),
            (Codex, 4, weekly, codex[1], "Codex 4 / Weekly", 29., 7485),
            (Codex, 4, Some(FiveHour), 0, "Codex 4 / 5-hour", 74., 225),
            (Mistral, 5, None, 0, "Mistral 5 / Monthly", 99., 19605),
            (Mistral, 5, None, 0, "Mistral 5 / Monthly (2)", 100., 20085),
        ]
        .into_iter()
        .map(|(provider, number, kind, factor, label, left, minutes)| {
            let mut window = LimitsWindow::new(label.to_owned());
            window.remaining_percent = Some(left);
            window.resets_at_unix = Some(crate::time::now_unix() + 60 * minutes);
            let mut proxy =
                LimitsProxyWindow::new(provider, NonZeroUsize::new(number).expect("account"));
            proxy.kind = kind;
            proxy.estimated_weight = NonZeroU8::new(factor);
            window.proxy = Some(proxy);
            window
        })
        .collect();
        let mut reading = anonymous();
        reading.refreshable = true;
        reading.sample = Some(LimitsSample::new(
            LimitsOrigin::Cached,
            crate::time::now_unix(),
            windows,
        ));
        reading
    }

    fn different_plans() -> (Harness, FakeDaemon, LimitsSectionId) {
        let local = FakeDaemon::start(Script::default());
        let remote = FakeDaemon::start(Script::default());
        let row = monitor([5, 10], [10, 1]);
        local.answer_limits(vec![row.clone()]);
        remote.answer_limits(vec![monitor([0, 0], [1, 5])]);
        let DaemonTarget::Socket(socket) = remote.target() else {
            unreachable!()
        };
        let mut machines = Machines::default();
        machines
            .settings
            .machines
            .push(RemoteMachine::new("Studio"));
        machines.remote_sockets.push(("Studio".into(), socket));
        let mut ui = Harness::open_with("plans", local.target(), Some(local), machines);
        ui.act(|w, cx| Theme::change(ThemeMode::Light, Some(w), cx));
        ui.click("open-limits");
        (ui, remote, row.id)
    }

    /// Matching percentages alone cannot collapse two monitors whose plans
    /// differ, or let a replacement inherit an open disclosure.
    #[test]
    fn weights_belong_to_the_reading() {
        let (mut ui, remote, monitor_id) = different_plans();
        ui.wait_until("separate monitors", |w, _, _| {
            is_visible(w, "limits-local-0-summary-4") && is_visible(w, "limits-Studio-0-summary-4")
        });
        ui.shot("both");
        ui.click("limits-filter");
        click_menu_item(&mut ui, "local");
        ui.wait_until("only local windows", |w, _, _| {
            is_visible(w, "limits-local-0-summary-6") && !is_visible(w, "limits-Studio-0-summary-4")
        });
        wait_for_readings(&mut ui);
        // All is well with it, so only its numbers show, and that one of
        // them isn't of every account.
        assert_eq!(ui.label("source-limits-local-0"), None);
        let claude = ui.label("limits-local-0-summary-0");
        assert_eq!(claude.as_deref(), Some("Weekly: about 93% left"));
        let lacks = |ui: &mut Harness, row: &'static str| {
            let note = ui.label(row).expect("when it resets");
            note.starts_with("1 of 2 accounts · ")
        };
        assert!(!lacks(&mut ui, "limits-local-0-summary-4-note"));
        assert!(lacks(&mut ui, "limits-local-0-summary-6-note"));
        ui.shot("wide");
        ui.click("limits-local-0-Codex");
        ui.wait_until("original", |w, _, _| {
            is_visible(w, "limits-local-0-original-4")
        });
        ui.act(|w, cx| w.hover("limits-local-0-summary-0", cx));
        ui.shot("expanded");
        ui.click("limits-local-0-Claude");
        ui.act(|w, cx| w.hover("limits-local-0-summary-0", cx));
        ui.shot("all");
        ui.click("limits-local-0-Claude");
        scale_window(&mut ui, 100, (720., 640.));
        ui.act(|w, cx| Theme::change(ThemeMode::Dark, Some(w), cx));
        ui.settle();
        ui.toggle_pane("toggle-sidebar");
        ui.shot("narrow-open");
        ui.click("limits-local-0-Codex");
        ui.act(|w, cx| w.hover("limits-local-0-summary-0", cx));
        ui.shot("narrow");
        let snapshot = LimitsReadParams::snapshot(LimitsScope::Stored);
        let refresh = LimitsReadParams::refresh(LimitsScope::Stored, monitor_id);
        for f in [ui.fake(), &remote] {
            assert_eq!(f.limits_reads(), [snapshot.clone(), refresh.clone()]);
        }
        let mut next = monitor([0, 0], [1, 0]);
        let sample = next.sample.as_mut().expect("sample");
        sample.windows[0].remaining_percent = None;
        sample.windows[0].note = Some("unknown".into());
        sample.partial = true;
        sample.at_unix -= 3 * 60 * 60;
        next.failure = Some(rho_ui_core::LimitsFailure::Unavailable);
        ui.fake().answer_limits(vec![next]);
        ui.click("limits-local-0-Codex");
        ui.wait_until("open before refresh", |w, _, _| {
            w.find("limits-local-0-Codex").expanded() == Some(true)
                && is_visible(w, "limits-local-0-original-4")
        });
        ui.click("limits-refresh");
        // Both rediscovery and the subsequent live read replace the account list.
        ui.wait_until("replacement from the monitor", |w, _, _| {
            is_usable(w, "limits-refresh")
                && w.find("limits-local-0-Codex").expanded() == Some(false)
        });
        ui.click("limits-local-0-Codex");
        ui.wait_until(
            "both original readings despite missing weight",
            |w, _, _| {
                is_visible(w, "limits-local-0-original-4")
                    && is_visible(w, "limits-local-0-original-5")
            },
        );
        ui.act(|w, cx| w.hover("limits-local-0-summary-0", cx));
        ui.shot("missing");
        assert_eq!(
            ui.label("source-limits-local-0").as_deref(),
            Some("local: Refresh failed · Partial · Read 3 hours ago")
        );
        ui.click("limits-local-0-Codex");
        ui.click("limits-local-0-Claude");
        ui.wait_until("unknown account stays visible", |w, _, _| {
            is_visible(w, "limits-local-0-original-0")
        });
        ui.shot("partial");
        assert_eq!(
            ui.fake().limits_reads(),
            [
                snapshot.clone(),
                refresh.clone(),
                snapshot.clone(),
                refresh.clone()
            ]
        );
        assert_eq!(remote.limits_reads(), [snapshot, refresh]);
    }
}
