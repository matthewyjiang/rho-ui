use super::*;
use chrono::{DateTime, Utc};
use rho_ui_core::{
    usage::{Activity, Count, Range as Period, Report, Series},
    DaemonId, DaemonIdentity, LimitsError,
};

fn now() -> DateTime<Utc> {
    "2026-12-15T21:35:00Z".parse().expect("UTC")
}

fn known(known: u128) -> Count {
    Count { known, missing: 0 }
}

fn week(index: usize) -> Report {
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
    let providers = [
        ("Anthropic", 320_000),
        ("OpenAI", 200_000),
        ("Google", 100_000),
    ]
    .into_iter()
    .zip(bundles[index])
    .map(|((name, price), days)| {
        let points = days
            .into_iter()
            .map(|n| Activity {
                requests: n,
                estimated: n * price,
                tokens: known(n * 100_000),
                split: [12_000, 3000, 80_000, 5000].map(|k| known(k * n)),
                ..Activity::default()
            })
            .collect();
        (
            name,
            Series {
                sessions: known(4),
                points,
            },
        )
    });
    Report::home(Period::Week.ending_at(now()), known(8), providers).expect("complete week")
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
    tab(&mut ui, "monitor", 1);
    (ui, remote)
}

fn tab(ui: &mut Harness, id: &'static str, index: usize) {
    ui.act(|w, cx| w.within(id).click(index, cx));
}
fn request(ui: &mut Harness, id: &str) -> Rc<()> {
    let app = ui.app.clone();
    let mut ticket = None;
    ui.act(|_, cx| ticket = app.read(cx).usage_request(&MachineId::remote(id)));
    ticket.expect("pending request")
}
fn reply(ui: &mut Harness, ticket: &Rc<()>, answer: Result<Report, LimitsError>) {
    let app = ui.app.clone();
    ui.act(|_, cx| app.update(cx, |app, cx| app.usage_reply(ticket, answer, cx)));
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
    let local = request(&mut ui, "local");
    let studio = request(&mut ui, "Studio");
    reply(&mut ui, &studio, Ok(week(0)));
    capture(&mut ui, "$89.20", "partial");
    reply(&mut ui, &local, Ok(week(1)));
    capture(&mut ui, "$145.80", "wide");
    tab(&mut ui, "usage-metric", 1);
    capture(&mut ui, "65.0M", "tokens");
    scale_window(&mut ui, 100, (720., 640.));
    ui.act(|w, cx| Theme::change(ThemeMode::Dark, Some(w), cx));
    ui.settle();
    tab(&mut ui, "usage-metric", 0);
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
    tab(&mut ui, "monitor", 1);
    assert_eq!(ui.label("usage-total"), None);
    let app = ui.app.clone();
    ui.act(|_, cx| {
        assert!(
            app.read(cx).usage_request(&MachineId::local()).is_none(),
            "reopening Studio must not request local usage"
        );
    });
    let studio = request(&mut ui, "Studio");
    reply(&mut ui, &studio, Ok(week(0)));
    ui.wait_for_label("usage-total", "$30.00");
    ui.click("limits-back");
    ui.wait_until("back", |w, _, _| is_visible(w, "session-title"));
    assert_eq!(ui.session().id().as_str(), "guide");
    assert_eq!(ui.composer_text(), "Check the changelog before we publish.");
    for daemon in [ui.fake(), &remote] {
        assert_eq!(
            daemon.limits_reads(),
            [LimitsReadParams::snapshot(LimitsScope::Stored)]
        );
    }
}

/// Do not read an alias after denial or let a superseded generation revive usage.
#[test]
fn one_read_per_home_and_range() {
    let (mut ui, _remote) = open("usage-alias", 1);
    let old = request(&mut ui, "local");
    tab(&mut ui, "usage-range", 2);
    tab(&mut ui, "usage-range", 1);
    let new = request(&mut ui, "local");
    reply(&mut ui, &new, Err(LimitsError::Denied));
    reply(&mut ui, &old, Ok(week(0)));
    let app = ui.app.clone();
    ui.act(|_, cx| {
        assert!(
            app.read(cx)
                .usage_request(&MachineId::remote("Studio"))
                .is_none(),
            "denial must not try an alias"
        );
    });
    assert_eq!(ui.label("usage-total"), None);
    ui.act(|w, _| assert!(is_visible(w, "usage-status")));
    tab(&mut ui, "usage-range", 3);
    let ticket = request(&mut ui, "local");
    reply(
        &mut ui,
        &ticket,
        Ok(Report::empty(Period::NinetyDays.ending_at(now()))),
    );
    ui.wait_until("empty range", |w, _, _| is_visible(w, "usage-empty"));
    ui.act(|w, _| assert!(is_visible(w, "usage-status") && !is_visible(w, "usage-partial")));
    tab(&mut ui, "usage-range", 1);
    let ticket = request(&mut ui, "local");
    reply(&mut ui, &ticket, Ok(week(0)));
    ui.wait_for_label("usage-total", "$89.20");
    let replacement = DaemonId::new("00000000-0000-4000-8000-000000000009").expect("UUID");
    ui.fake()
        .set_identity(DaemonIdentity::new(replacement, "Replacement"));
    ui.fake().restart();
    ui.wait_until("replacement home", |w, _, app| {
        app.usage_request(&MachineId::local()).is_some() && !is_visible(w, "usage-total")
    });
    assert_eq!(ui.label("usage-total"), None);
    let fresh = request(&mut ui, "local");
    reply(&mut ui, &fresh, Ok(week(1)));
    ui.wait_for_label("usage-total", "$56.60");
    ui.act(|_, cx| {
        assert!(
            app.read(cx)
                .usage_request(&MachineId::remote("Studio"))
                .is_none(),
            "replacement must not try an alias"
        );
    });
    ui.act(|w, _| assert!(is_visible(w, "usage-partial")));
}

/// Unpriced attempts aren't free, and clock drift or connection loss removes a home.
#[test]
fn gaps_and_drift() {
    let (mut ui, remote) = open("usage-gap", 2);
    tab(&mut ui, "usage-range", 0);
    let grid = Period::Day.ending_at(now());
    let local = request(&mut ui, "local");
    let studio = request(&mut ui, "Studio");
    reply(
        &mut ui,
        &local,
        Ok(Report::empty(
            Period::Day.ending_at(now() - chrono::TimeDelta::hours(1)),
        )),
    );
    let mut points = vec![Activity::default(); 24];
    points[3] = Activity {
        requests: 1,
        unpriced: 1,
        tokens: known(50),
        split: [Count {
            known: 0,
            missing: 1,
        }; 4],
        ..Activity::default()
    };
    let home = Report::home(
        grid,
        known(1),
        [(
            "Other",
            Series {
                sessions: known(1),
                points,
            },
        )],
    )
    .expect("24 hours");
    reply(&mut ui, &studio, Ok(home));
    capture(&mut ui, "Unknown", "cost");
    tab(&mut ui, "usage-metric", 1);
    capture(&mut ui, "50", "hourly");
    ui.act(|w, _| assert!(is_visible(w, "usage-partial")));
    remote.stop();
    ui.wait_until("only an incompatible home remains", |w, _, _| {
        is_visible(w, "usage-status")
            && !is_visible(w, "usage-total")
            && !is_visible(w, "usage-empty")
    });
    assert_eq!(ui.label("usage-total"), None);
}
