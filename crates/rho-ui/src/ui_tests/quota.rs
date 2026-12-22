//! Settings → Providers: quota belongs to the machine, not a login.

use gpui_kit::component::{Theme, ThemeMode};
use rho_ui_core::{
    fake_daemon::{LimitsReadParams, LimitsScope, LimitsSection, LimitsSectionId},
    LimitsOrigin, LimitsSample, LimitsWindow,
};

use super::*;

const REFRESH: &str = "providers-refresh-quota";
const FIRST: &str = "providers-quota-0";

fn monitor(id: char) -> LimitsSection {
    let mut section = LimitsSection::new(
        LimitsSectionId::new(format!("cliproxyapi:{}", id.to_string().repeat(64))),
        "CLIProxyAPI (daemon)".into(),
    );
    section.refreshable = true;
    section
}

fn window(name: &str, percent: Option<f64>) -> LimitsWindow {
    let mut w = LimitsWindow::new(name.into());
    w.remaining_percent = percent;
    w.resets_at_unix = Some(1_797_197_400);
    w
}

fn shots(ui: &mut Harness, stage: &str) {
    for (label, mode, bounds) in [
        ("wide", ThemeMode::Light, (1200., 850.)),
        ("narrow", ThemeMode::Dark, (720., 640.)),
    ] {
        scale_window(ui, 100, bounds);
        ui.act(|w, cx| Theme::change(mode, Some(w), cx));
        ui.settle();
        ui.shot(&format!("{stage}-{label}"));
    }
}

/// A keyless monitor is refreshable independently of a different source
/// with the same display name. Losing access clears even a partial reading.
#[test]
fn only_the_visible_monitor_can_refresh() {
    let mut section = monitor('a');
    let mut other = section.clone();
    other.id = LimitsSectionId::new("codex".into());
    let fake = FakeDaemon::start(Script::default());
    fake.set_api_key(KEY_AUTH, None);
    fake.answer_limits(vec![other, monitor('A'), section.clone()]);
    fake.hold(Answers::AuthLists);
    let mut ui = Harness::open(
        "providers-quota",
        fake.target(),
        Some(fake),
        Projects::default(),
    );
    open_settings(&mut ui);
    assert_eq!(ui.fake().limits_reads(), []);
    open_settings_page(&mut ui, "Providers");
    ui.wait_until("cold quota", |w, _, _| is_usable(w, REFRESH));
    ui.fake().release(Answers::AuthLists);
    ui.wait_until("sign-ins resolve independently", |w, _, _| {
        is_visible(w, "providers-add")
    });
    shots(&mut ui, "cold");
    let snapshot = LimitsReadParams::snapshot(LimitsScope::Stored);
    assert_eq!(ui.fake().limits_reads(), std::slice::from_ref(&snapshot));
    let mut error = LimitsWindow::new("Account 2".into());
    error.note = Some("private@example.org".into());
    let mut sample = LimitsSample::new(
        LimitsOrigin::Live,
        1_797_190_920,
        vec![
            window("Account 1 / Window 1", Some(64.)),
            window("Account 1 / Window 2", None),
            error,
        ],
    );
    sample.partial = true;
    section.sample = Some(sample);
    ui.fake().answer_limits(vec![section.clone()]);
    ui.fake().hold(Answers::Limits);
    ui.click(REFRESH);
    ui.wait_for_daemon("one quota request", |f| f.waiting(Answers::Limits) == 1);
    ui.act(|w, cx| {
        assert!(!is_usable(w, REFRESH));
        w.click(REFRESH, cx);
    });
    ui.fake().release(Answers::Limits);
    // Tall enough for every account.
    scale_window(&mut ui, 100, (1200., 850.));
    ui.wait_until("partial reading", |w, _, _| is_visible(w, FIRST));
    assert_eq!(
        ui.label(FIRST).as_deref(),
        Some("Account 1 · Window 1: 64% left")
    );
    assert_eq!(
        ui.label("providers-quota-1").as_deref(),
        Some("Account 1 · Window 2: Unknown")
    );
    assert_eq!(
        ui.label("providers-quota-2").as_deref(),
        Some("Account 2: Unavailable")
    );
    shots(&mut ui, "partial");
    let refresh = LimitsReadParams::refresh(LimitsScope::Stored, section.id);
    assert_eq!(ui.fake().limits_reads(), [snapshot, refresh]);
    assert_eq!(ui.fake().model_refreshes(), 0);
    ui.fake().answer_limits(Vec::new());
    ui.click(REFRESH);
    ui.wait_until("withdrawn", |w, _, _| {
        !is_visible(w, REFRESH)
            && !is_visible(w, FIRST)
            && is_visible(w, "providers-refresh-models")
    });
}

/// Neither a held refresh on a different machine nor a reading from
/// the previous connection may replace the current machine's quota.
#[test]
fn machine_and_connection_changes_replace_the_quota() {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(socket) = remote.target() else {
        unreachable!()
    };
    local.set_api_key(KEY_AUTH, None);
    remote.set_api_key(KEY_AUTH, None);
    local.answer_limits(vec![monitor('a')]);
    let mut section = monitor('b');
    section.sample = Some(LimitsSample::new(
        LimitsOrigin::Cached,
        1_797_190_920,
        vec![window("private@example.org", Some(0.))],
    ));
    remote.answer_limits(vec![section.clone()]);
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("workstation")];
    let mut ui = Harness::open_with(
        "providers-machine-quota",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("workstation".to_owned(), socket)],
            ..Machines::default()
        },
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Providers");
    ui.wait_until("local", |w, _, _| is_usable(w, REFRESH));
    ui.fake().hold(Answers::Limits);
    ui.click(REFRESH);
    ui.wait_for_daemon("local refresh", |f| f.waiting(Answers::Limits) == 1);
    ui.click("machine-picker-machine");
    click_menu_item(&mut ui, "workstation");
    ui.wait_until("remote cached", |w, _, _| is_visible(w, FIRST));
    assert_eq!(ui.label(FIRST).as_deref(), Some("Quota: 0% left"));
    ui.fake().release(Answers::Limits);
    section.sample = Some(LimitsSample::new(
        LimitsOrigin::Live,
        1_797_190_920,
        vec![
            window("Codex 1 / 5-hour", Some(64.)),
            window("Codex 1 / Weekly", Some(18.)),
            window("Claude 2 / 5-hour", Some(91.)),
        ],
    ));
    remote.answer_limits(vec![section.clone()]);
    ui.click(REFRESH);
    ui.wait_until("remote live", |w, _, _| is_visible(w, "providers-quota-2"));
    assert_eq!(
        ui.label(FIRST).as_deref(),
        Some("Codex 1 · 5-hour: 64% left")
    );
    assert_eq!(
        remote.limits_reads(),
        [
            LimitsReadParams::snapshot(LimitsScope::Stored),
            LimitsReadParams::refresh(LimitsScope::Stored, section.id)
        ]
    );
    shots(&mut ui, "normal");
    remote.answer_limits(vec![monitor('c')]);
    remote.restart();
    ui.wait_until("new monitor", |w, _, _| {
        remote.limits_reads().len() == 3 && is_usable(w, REFRESH) && !is_visible(w, FIRST)
    });
    assert_eq!(
        remote.limits_reads()[2],
        LimitsReadParams::snapshot(LimitsScope::Stored)
    );
}
