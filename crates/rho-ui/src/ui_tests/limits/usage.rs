use super::*;
use chrono::{DateTime, Utc};
use rho_ui_core::{
    fake_daemon::{
        UsageHistoryReadResponse as Snapshot, UsagePeriod as Period, UsageProvider, UsageSeries,
    },
    DaemonId, DaemonIdentity,
};

fn now() -> DateTime<Utc> {
    "2026-12-15T21:35:00Z".parse().expect("UTC")
}

fn empty(period: Period) -> Snapshot {
    Snapshot::empty(
        period
            .edges_ms(now().timestamp_millis())
            .expect("valid edges"),
    )
}

fn week(index: usize) -> Snapshot {
    let bundles = [
        [
            [13, 30, 18, 12, 24, 39, 24],
            [18, 12, 30, 18, 12, 24, 36],
            [8, 11, 6, 0, 24, 20, 11],
        ],
        [
            [7, 16, 10, 6, 12, 19, 10],
            [20, 16, 24, 16, 12, 16, 26],
            [2, 8, 6, 0, 15, 12, 7],
        ],
    ];
    let mut report = empty(Period::Days7);
    report.sessions.distinct = 8;
    for ((provider, price), days) in [
        (UsageProvider::Anthropic, 320_000),
        (UsageProvider::OpenAi, 200_000),
        (UsageProvider::Google, 100_000),
    ]
    .into_iter()
    .zip(bundles[index])
    {
        let mut series = UsageSeries::empty(provider, 7);
        series.sessions.distinct = 4;
        for (point, n) in series.buckets.iter_mut().zip(days) {
            point.requests = n;
            point.cost.estimated_requests = n;
            point.cost.estimated_usd_micros = price * n;
            point.total.tokens = n * 100_000;
            point.input.tokens = n * 12_000;
            point.output.tokens = n * 3_000;
            point.cache_read.tokens = n * 80_000;
            point.cache_write.tokens = n * 5_000;
        }
        report.providers.push(series);
    }
    report
}

fn open(name: &'static str, remote_id: u8) -> (Harness, FakeDaemon) {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
    for (daemon, n) in [(&local, 1), (&remote, remote_id)] {
        let id = DaemonId::new(format!("00000000-0000-4000-8000-{n:012x}")).expect("UUID");
        daemon.set_identity(DaemonIdentity::new(id, "Desktop"));
        daemon.answer_limits(vec![section("codex", "Codex", Some(64.))]);
    }
    local.save_session("guide", Path::new("/tmp"), "Review the changelog");
    let DaemonTarget::Socket(socket) = remote.target() else {
        unreachable!()
    };
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("Studio")];
    let mut ui = Harness::open_with(
        name,
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("Studio".into(), socket)],
            ..Machines::default()
        },
    );
    ui.wait_until("saved session", |w, _, _| {
        is_visible(w, "session-local-guide")
    });
    ui.click("session-local-guide");
    ui.wait_for_session("guide", |s| s.id().as_str() == "guide");
    ui.type_in("Check the changelog before we publish.");
    ui.act(|w, cx| Theme::change(ThemeMode::Light, Some(w), cx));
    ui.click("open-limits");
    ui.wait_until("matching limits", |w, _, _| {
        is_usable(w, "limits-local-0-match")
    });
    let app = ui.app.clone();
    ui.act(|_, cx| app.update(cx, |app, _| app.usage_clock(now())));
    ui.shot("limits");
    (ui, remote)
}

fn tab(ui: &mut Harness, id: &'static str, index: usize) {
    ui.act(|w, cx| w.within(id).click(index, cx));
}
fn choose(ui: &mut Harness, id: &str, index: usize) {
    let option = SharedString::from(format!("{id}-{index}"));
    ui.act(|w, cx| w.click(option, cx));
}
fn capture(ui: &mut Harness, expected: &str, name: &str) {
    ui.wait_for_label("usage-total", expected);
    ui.act(|w, cx| w.hover("usage-total", cx));
    ui.settle();
    ui.shot(name);
}

/// Scope and metric change the chart without refreshing allowance or losing a draft.
#[test]
fn compare_then_filter() {
    let (mut ui, remote) = open("usage", 2);
    ui.fake().answer_usage(Some(week(1)));
    remote.answer_usage(Some(week(0)));
    ui.fake().hold(Answers::Usage);
    tab(&mut ui, "monitor", 1);
    ui.wait_for_daemon("local pending", |f| f.waiting(Answers::Usage) == 1);
    capture(&mut ui, "$89.20", "partial");
    ui.fake().release(Answers::Usage);
    capture(&mut ui, "$145.80", "wide");
    choose(&mut ui, "usage-metric", 1);
    capture(&mut ui, "65.0M", "tokens");
    scale_window(&mut ui, 100, (720., 640.));
    ui.act(|w, cx| Theme::change(ThemeMode::Dark, Some(w), cx));
    ui.settle();
    choose(&mut ui, "usage-metric", 0);
    capture(&mut ui, "$145.80", "rail");
    ui.click("toggle-sidebar");
    capture(&mut ui, "$145.80", "expanded");
    ui.click("usage-machine");
    click_menu_item(&mut ui, "Studio");
    ui.wait_for_label("usage-total", "$89.20");
    ui.click("usage-provider");
    click_menu_item(&mut ui, "OpenAI");
    capture(&mut ui, "$30.00", "filtered");
    tab(&mut ui, "monitor", 0);
    ui.wait_for_label("limits-local-0-0", "Weekly: 64% left");
    remote.hold(Answers::Usage);
    tab(&mut ui, "monitor", 1);
    ui.wait_until("fresh Studio reading", |_, _, _| {
        remote.waiting(Answers::Usage) == 1
    });
    assert_eq!(ui.label("usage-total"), None);
    remote.release(Answers::Usage);
    ui.wait_for_label("usage-total", "$30.00");
    assert_eq!(ui.fake().usage_reads(), [Period::Days7]);
    assert_eq!(remote.usage_reads(), [Period::Days7; 2]);
    ui.click("limits-back");
    ui.wait_until("back", |w, _, _| is_visible(w, "session-title"));
    assert_eq!(ui.session().id().as_str(), "guide");
    assert_eq!(ui.composer_text(), "Check the changelog before we publish.");
    let codex = LimitsSectionId::new("codex".into());
    for daemon in [ui.fake(), &remote] {
        assert_eq!(
            daemon.limits_reads(),
            [
                LimitsReadParams::snapshot(LimitsScope::Stored),
                LimitsReadParams::refresh(LimitsScope::Stored, codex.clone()),
            ]
        );
    }
}

/// Do not read an alias after denial or let a superseded generation revive usage.
#[test]
fn one_read_per_home_and_range() {
    let (mut ui, remote) = open("usage-alias", 1);
    ui.fake().answer_usage(Some(week(0)));
    ui.fake().hold(Answers::Usage);
    tab(&mut ui, "monitor", 1);
    ui.wait_for_daemon("initial snapshot", |f| f.waiting(Answers::Usage) == 1);
    ui.fake().answer_usage(None);
    choose(&mut ui, "usage-range", 2);
    ui.wait_for_daemon("new period", |f| {
        f.usage_reads().last() == Some(&Period::Days30)
    });
    ui.fake().release(Answers::Usage);
    ui.wait_until("denied", |w, _, _| is_visible(w, "usage-denied-local"));
    assert_eq!(ui.label("usage-total"), None);
    ui.click("usage-machine");
    ui.wait_until("scope menu", |w, _, _| {
        w.find_all_by_role(gpui_kit::Role::MenuItem)
            .iter()
            .any(|item| item.label() == Some("local"))
    });
    ui.act(|w, _| {
        assert!(
            !w.find_all_by_role(gpui_kit::Role::MenuItem)
                .iter()
                .any(|item| item.label() == Some("Studio")),
            "an alias is not a second machine scope"
        );
    });
    click_menu_item(&mut ui, "local");
    ui.fake().answer_usage(Some(empty(Period::Days90)));
    choose(&mut ui, "usage-range", 3);
    ui.wait_until("empty range", |w, _, _| is_visible(w, "usage-empty"));
    assert_eq!(remote.usage_reads(), []);
    ui.click("usage-machine");
    click_menu_item(&mut ui, "All machines");
    ui.wait_until("only a duplicate", |w, _, _| {
        is_visible(w, "usage-status") && !is_visible(w, "usage-partial")
    });
    ui.fake().answer_usage(Some(week(0)));
    choose(&mut ui, "usage-range", 1);
    ui.wait_for_label("usage-total", "$89.20");
    let replacement = DaemonId::new("00000000-0000-4000-8000-000000000009").expect("UUID");
    ui.fake()
        .set_identity(DaemonIdentity::new(replacement, "Replacement"));
    ui.fake().answer_usage(Some(week(1)));
    ui.fake().restart();
    ui.wait_for_label("usage-total", "$56.60");
    assert!(remote.usage_reads().is_empty(), "no alias fallback");
    ui.act(|w, _| assert!(is_visible(w, "usage-partial")));
}

/// Requests without a price or a count take nothing else off the chart, and
/// a provider that cost nothing doesn't set its scale.
#[test]
fn a_partial_series_is_drawn() {
    let (mut ui, _remote) = open("usage-partial", 1);
    let mut report = week(0);
    for series in &mut report.providers {
        for point in &mut series.buckets {
            point.requests += 3;
            point.cost.unpriced_requests = 3;
            for count in [
                &mut point.total,
                &mut point.input,
                &mut point.output,
                &mut point.cache_read,
                &mut point.cache_write,
            ] {
                count.missing_requests = 3;
            }
        }
    }
    let mut free = UsageSeries::empty(UsageProvider::Ollama, 7);
    free.sessions.distinct = 1;
    free.buckets[2].requests = 1;
    free.buckets[2].cost.local_requests = 1;
    report.providers.push(free);
    ui.fake().answer_usage(Some(report));
    ui.act(|w, cx| Theme::change(ThemeMode::Dark, Some(w), cx));
    tab(&mut ui, "monitor", 1);
    capture(&mut ui, "$89.20", "cost");
    let drawn = |ui: &mut Harness, label: &str| {
        ui.act(|w, _| assert_eq!(w.find_all_by_label(label).len(), 1, "{label}"));
    };
    let cost = "Estimated API cost of Anthropic, OpenAI, Google, Ollama";
    drawn(&mut ui, cost);
    choose(&mut ui, "usage-metric", 1);
    capture(&mut ui, "39.0M", "tokens");
    drawn(&mut ui, "Tokens of Anthropic, OpenAI, Google, Ollama");
    choose(&mut ui, "usage-metric", 0);
    ui.click("usage-provider");
    click_menu_item(&mut ui, "Ollama");
    capture(&mut ui, "$0.00", "free");
}

/// Unpriced attempts aren't free, and clock drift or connection loss removes a home.
#[test]
fn gaps_and_drift() {
    let (mut ui, remote) = open("usage-gap", 2);
    tab(&mut ui, "monitor", 1);
    ui.wait_until("old daemons", |w, _, _| {
        is_visible(w, "usage-unsupported-local")
    });
    let earlier = now() - chrono::TimeDelta::hours(1);
    ui.fake().answer_usage(Some(Snapshot::empty(
        Period::Hours24
            .edges_ms(earlier.timestamp_millis())
            .unwrap(),
    )));
    let mut home = empty(Period::Hours24);
    let mut series = UsageSeries::empty(UsageProvider::Other, 24);
    series.sessions.distinct = 1;
    home.sessions = series.sessions;
    let point = &mut series.buckets[3];
    point.requests = 1;
    point.cost.unpriced_requests = 1;
    point.total.tokens = 50;
    point.input.missing_requests = 1;
    point.output.missing_requests = 1;
    point.cache_read.missing_requests = 1;
    point.cache_write.missing_requests = 1;
    home.providers.push(series);
    remote.answer_usage(Some(home));
    choose(&mut ui, "usage-range", 0);
    ui.wait_until("drifted clock", |w, _, _| {
        is_visible(w, "usage-drift-local")
    });
    capture(&mut ui, "Unknown", "cost");
    choose(&mut ui, "usage-metric", 1);
    capture(&mut ui, "50", "hourly");
    remote.stop();
    ui.wait_until("only an incompatible home remains", |w, _, _| {
        is_visible(w, "usage-status")
            && !is_visible(w, "usage-total")
            && !is_visible(w, "usage-empty")
    });
}

/// A reconnect can make the selected route the second alias in machine order.
/// A new period still reads that route, not the newly arrived alias.
#[test]
fn keep_explicit_route_on_reconnect() {
    let (mut ui, remote) = open("usage-reconnect", 2);
    ui.fake().answer_usage(Some(week(1)));
    remote.answer_usage(Some(week(0)));
    tab(&mut ui, "monitor", 1);
    ui.wait_for_label("usage-total", "$145.80");
    ui.click("usage-machine");
    click_menu_item(&mut ui, "Studio");
    ui.wait_for_label("usage-total", "$89.20");
    let alias = DaemonId::new("00000000-0000-4000-8000-000000000002").unwrap();
    ui.fake().set_identity(DaemonIdentity::new(alias, "Alias"));
    let before = ui.fake().limits_reads().len();
    ui.fake().restart();
    ui.wait_for_daemon("new connection", |f| f.limits_reads().len() > before);
    remote.answer_usage(Some(empty(Period::Days30)));
    choose(&mut ui, "usage-range", 2);
    ui.wait_until("Studio answered", |w, _, _| is_visible(w, "usage-empty"));
    assert_eq!(remote.usage_reads(), [Period::Days7, Period::Days30]);
    assert_eq!(ui.fake().usage_reads(), [Period::Days7]);
}
