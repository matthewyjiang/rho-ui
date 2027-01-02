//! Controlled replies exercise the quota setup through real Settings interactions.
use super::*;
use crate::settings_view::monitor::*;
use rho_ui_core::ConfigTable;
use std::collections::VecDeque;

/// Another profile's address.
const BASE: &str = "http://127.0.0.1:8317/v1";
#[derive(Clone, Default)]
struct Inbox(Rc<RefCell<VecDeque<Intent>>>);
/// Opens Providers with `CLIProxyAPI` set up at [`MODEL_BASE`] on `fake`.
fn with_proxy(fake: &FakeDaemon) {
    let entry = serde_json::json!({ "base_url": MODEL_BASE, "api": "chat-completions" });
    fake.edit_config_table(ConfigTable::Providers, "cliproxyapi", Some(entry));
}

fn start(name: &'static str) -> (Harness, Inbox) {
    let fake = FakeDaemon::start(Script::default());
    with_proxy(&fake);
    let mut ui = Harness::open(name, fake.target(), Some(fake), Projects::default());
    let inbox = mount(&mut ui);
    (ui, inbox)
}

fn mount(ui: &mut Harness) -> Inbox {
    let inbox = Inbox::default();
    let queue = inbox.clone();
    ui.cx.update(|cx| {
        cx.set_global(Mount(Rc::new(move |intent| {
            queue.0.borrow_mut().push_back(intent);
        })));
    });
    open_settings(ui);
    open_settings_page(ui, "Models");
    ui.wait_until("CLIProxyAPI connected", |w, _, _| is_usable(w, EDIT));
    inbox
}

const EDIT: &str = "providers-cliproxyapi-edit";
const QUOTAS: &str = "providers-cliproxyapi-quotas";

impl Inbox {
    fn take(&self, ui: &mut Harness) -> Intent {
        ui.wait_until("a setup action", |_, _, _| !self.0.borrow().is_empty());
        self.0.borrow_mut().pop_front().unwrap()
    }
}

const ROOT: &str = "https://gateway.example/team/v8/management";
const DASHBOARD: &str = "https://gateway.example/team/management.html#/quota";
const MODEL_BASE: &str = "https://gateway.example/team/v1";

fn shots(ui: &mut Harness, step: &str) {
    ui.settle();
    ui.shot(&format!("{step}-wide"));
    scale_window(ui, 100, (720., 640.));
    ui.shot(&format!("{step}-narrow"));
    scale_window(ui, 100, (1200., 800.));
}
fn replace(ui: &mut Harness, text: &str) {
    ui.click("cp-input");
    ui.act(|w, cx| {
        w.press("secondary-a", cx);
        w.input(text, cx);
    });
}

fn enter(ui: &mut Harness) {
    ui.act(|w, cx| w.press("enter", cx));
}

impl Inbox {
    fn monitor(&self, ui: &mut Harness, association: Association) {
        ui.click(QUOTAS);
        let Intent::Inspect(tx) = self.take(ui) else {
            panic!("inspect before offering")
        };
        assert!(
            tx.send(Availability::Available((MODEL_BASE.into(), association)))
                .is_ok(),
            "active profile"
        );
        ui.wait_for_label(
            "cp-next",
            if association == Association::Off {
                "Set up quotas"
            } else {
                "Change monitoring"
            },
        );
        shots(ui, "offer");
        ui.click("cp-next");
        ui.wait_until("management URL", |w, _, _| is_visible(w, "cp-input"));
    }

    fn destination(&self, ui: &mut Harness, url: &str, association: Association) {
        replace(ui, url);
        enter(ui);
        let Intent::Destination(value, tx) = self.take(ui) else {
            panic!("destination preview")
        };
        assert_eq!(value, url);
        assert!(
            tx.send(Ok(((MODEL_BASE.into(), association), ROOT.into())))
                .is_ok(),
            "show normalized management URL"
        );
        ui.wait_for_label("cp-next", "Test connection");
    }
}

/// The monitor needs its own test and a second explicit confirmation.
#[test]
fn independent_confirmations() {
    let (mut ui, inbox) = start("quota-key");
    inbox.monitor(&mut ui, Association::Other);
    shots(&mut ui, "management");
    inbox.destination(&mut ui, DASHBOARD, Association::Other);
    let preview = ui
        .label("cp-summary")
        .expect("displayed management association");
    assert!(preview.contains(ROOT) && preview.contains(MODEL_BASE));
    ui.act(|w, cx| w.input("separate-fixture", cx));
    shots(&mut ui, "secret");
    ui.click("cp-next");
    let Intent::Test(key, tx) = inbox.take(&mut ui) else {
        panic!("no enable before test")
    };
    assert!(matches!(key.as_str(), "separate-fixture"));
    assert!(tx
        .send(Ok(Coverage {
            eligible: 2,
            skipped: 1
        }))
        .is_ok());
    ui.wait_for_label("cp-next", "Replace monitoring");
    assert!(ui
        .label("cp-summary")
        .is_some_and(|s| s.contains("2 eligible · 1 skipped")));
    shots(&mut ui, "partial");
    assert!(inbox.0.borrow().is_empty());
    ui.click("cp-next");
    let Intent::Enable(tx) = inbox.take(&mut ui) else {
        panic!("enable only after confirmation")
    };
    assert!(tx.send(Ok(true)).is_ok());
    ui.wait_for_label("cp-next", "Done");
    ui.click("cp-next");
    ui.wait_until("ready again", |w, _, _| is_usable(w, QUOTAS));
}

/// A declined or failed test does not enable, repeat inference or reuse a key.
#[test]
fn recover_monitoring() {
    let (mut ui, inbox) = start("quota-edit");
    for percent in [100, 150] {
        scale_window(&mut ui, percent, (1200., 800.));
        assert_eq!(
            ui.bounds_of(QUOTAS).size.height,
            ui.bounds_of(EDIT).size.height,
            "the row's buttons at {percent}%",
        );
        shots(&mut ui, &format!("connected-{percent}"));
    }
    scale_window(&mut ui, 100, (1200., 800.));
    inbox.monitor(&mut ui, Association::ThisProfile);
    for (problem, hint) in [
        (Diagnosis::Lost, "reply"),
        (Diagnosis::Trust, "Certificate"),
        (Diagnosis::Network, "reach"),
        (Diagnosis::Refused, "Access denied"),
        (Diagnosis::Plugin, "plugin"),
        (Diagnosis::Redirect, "Redirects"),
        (Diagnosis::Throttled, "later"),
        (Diagnosis::Timeout(30), "30 seconds"),
        (
            Diagnosis::Budget {
                name: "Inventory".into(),
                limit: 10,
                observed: 11,
            },
            "11 bytes",
        ),
        (Diagnosis::Inventory, "verify coverage"),
    ] {
        inbox.destination(&mut ui, ROOT, Association::ThisProfile);
        ui.act(|w, _| assert!(!is_usable(w, "cp-next")));
        ui.act(|w, cx| w.input("management-fixture", cx));
        ui.click("cp-next");
        let Intent::Test(key, tx) = inbox.take(&mut ui) else {
            panic!("test only")
        };
        assert!(matches!(key.as_str(), "management-fixture"));
        if matches!(problem, Diagnosis::Lost) {
            drop(tx);
        } else {
            assert!(tx.send(Err(problem)).is_ok());
        }
        ui.wait_for_label("cp-next", "Retry");
        assert!(ui
            .label("cp-summary")
            .is_some_and(|label| label.contains(hint)));
        if matches!(hint, "Certificate" | "reach" | "Access denied" | "plugin") {
            shots(
                &mut ui,
                hint.split_whitespace().next().expect("guidance keyword"),
            );
        }
        ui.click("cp-next");
        ui.wait_for_label("cp-next", "Continue");
        assert!(matches!(inbox.take(&mut ui), Intent::Discard));
    }
    replace(&mut ui, "http://gateway.example/");
    enter(&mut ui);
    let Intent::Destination(_, tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx.send(Err(Diagnosis::Address)).is_ok());
    ui.wait_for_label("cp-next", "Retry");
    ui.click("cp-cancel");
    assert!(matches!(inbox.take(&mut ui), Intent::Discard));
    ui.wait_until("ready again", |w, _, _| is_usable(w, QUOTAS));
    assert!(inbox.0.borrow().is_empty());
}

/// Going elsewhere before confirmation forgets the input; a late test on a
/// replaced connection must not revive Enable, even on the same machine.
#[test]
fn stale_and_remote() {
    let remote = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(socket) = remote.target() else {
        unreachable!()
    };
    let local = FakeDaemon::start(Script::default());
    with_proxy(&remote);
    with_proxy(&local);
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("workstation")];
    let mut ui = Harness::open_with(
        "quota-remote",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("workstation".into(), socket)],
            ..Machines::default()
        },
    );
    let inbox = mount(&mut ui);
    inbox.monitor(&mut ui, Association::Off);
    inbox.destination(&mut ui, ROOT, Association::Off);
    ui.act(|w, cx| w.input("synthetic", cx));
    enter(&mut ui);
    let Intent::Test(_, test) = inbox.take(&mut ui) else {
        panic!()
    };
    ui.click("machine-picker-machine");
    click_menu_item(&mut ui, "workstation");
    assert!(matches!(inbox.take(&mut ui), Intent::Discard));
    // Quotas are set up where the proxy runs.
    ui.wait_until("workstation", |w, _, _| {
        is_usable(w, EDIT) && !is_visible(w, QUOTAS)
    });
    assert!(test
        .send(Ok(Coverage {
            eligible: 1,
            skipped: 0
        }))
        .is_err());
    assert!(inbox.0.borrow().is_empty());
}

/// Rechecking an uncertain enable can confirm an association, not which key won.
#[test]
fn uncertain_enable() {
    let (mut ui, inbox) = start("quota-uncertain");
    inbox.monitor(&mut ui, Association::Off);
    inbox.destination(&mut ui, ROOT, Association::Off);
    ui.act(|w, cx| w.input("temporary", cx));
    enter(&mut ui);
    let Intent::Test(_, tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx
        .send(Ok(Coverage {
            eligible: 1,
            skipped: 0
        }))
        .is_ok());
    ui.wait_for_label("cp-next", "Enable monitoring");
    ui.click("cp-next");
    let Intent::Enable(tx) = inbox.take(&mut ui) else {
        panic!()
    };
    let before = ui.fake().limits_reads().len();
    drop(tx);
    ui.wait_for_daemon("passive reread", |f| f.limits_reads().len() > before);
    assert_eq!(
        ui.fake().limits_reads().last(),
        Some(&rho_ui_core::fake_daemon::LimitsReadParams::snapshot(
            rho_ui_core::fake_daemon::LimitsScope::Stored
        ))
    );
    ui.settle();
    assert!(
        matches!(inbox.0.borrow().front(), Some(Intent::Inspect(_))),
        "lost enable needs reinspection"
    );
    let Intent::Inspect(tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx
        .send(Availability::Available((
            MODEL_BASE.into(),
            Association::Off
        )))
        .is_ok());
    ui.wait_for_label("cp-next", "Retry");
    ui.click("cp-next");
    ui.wait_for_label("cp-next", "Continue");
    inbox.destination(&mut ui, ROOT, Association::Off);
    ui.act(|w, cx| w.input("new-test", cx));
    enter(&mut ui);
    let Intent::Test(_, tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx
        .send(Ok(Coverage {
            eligible: 1,
            skipped: 0
        }))
        .is_ok());
    ui.wait_for_label("cp-next", "Enable monitoring");
    ui.click("cp-next");
    let Intent::Enable(tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx.send(Err("No confirmation received.")).is_ok());
    let Intent::Inspect(tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx
        .send(Availability::Available((
            BASE.into(),
            Association::ThisProfile
        )))
        .is_ok());
    ui.wait_for_label("cp-next", "Done");
    assert!(ui
        .label("cp-summary")
        .is_some_and(|s| s.contains("Provider changed") && s.contains("Enable not confirmed")));
    assert!(inbox.0.borrow().is_empty());
}

/// Settings search must never leave a key input without its destination.
#[test]
fn search_confirmation() {
    let (mut ui, inbox) = start("quota-search");
    inbox.monitor(&mut ui, Association::Off);
    inbox.destination(&mut ui, ROOT, Association::Off);
    ui.act(|w, cx| w.press("secondary-f", cx));
    ui.act(|w, cx| w.input("management key", cx));
    ui.settle();
    ui.shot("filtered");
    ui.act(|w, _| {
        assert!(
            is_visible(w, "cp-input") && is_visible(w, "cp-summary") && is_visible(w, "cp-cancel")
        );
    });
}

/// A management URL preview cannot authorize administration after a profile switch.
#[test]
fn change_during_preview() {
    let (mut ui, inbox) = start("quota-change");
    inbox.monitor(&mut ui, Association::Off);
    replace(&mut ui, ROOT);
    enter(&mut ui);
    let Intent::Destination(_, tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx
        .send(Ok(((BASE.into(), Association::Off), ROOT.into())))
        .is_ok());
    ui.wait_for_label("cp-next", "Done");
    ui.click("cp-next");
    assert!(matches!(inbox.take(&mut ui), Intent::Discard));
}

/// Quotas that can't be set up say why.
#[test]
fn unavailable_monitoring_says_why() {
    let (mut ui, inbox) = start("quota-unavailable");
    for (result, hint) in [
        (Availability::Unavailable, "connection"),
        (Availability::UpdateRequired, "Update Rho"),
        (Availability::Inapplicable, "local inference profile"),
    ] {
        ui.click(QUOTAS);
        let Intent::Inspect(tx) = inbox.take(&mut ui) else {
            panic!()
        };
        assert!(tx.send(result).is_ok());
        ui.wait_for_label("cp-next", "Done");
        assert!(ui
            .label("cp-summary")
            .is_some_and(|text| text.contains(hint)));
        ui.click("cp-next");
        ui.wait_until("ready again", |w, _, _| is_usable(w, QUOTAS));
    }
}

/// A separate provider setup read must not filter away an already loaded
/// credential-store row while navigating to it from a global search.
#[test]
fn search_while_opening_providers() {
    let fake = FakeDaemon::start(Script::default());
    let mut ui = Harness::open("quota-find", fake.target(), Some(fake), Projects::default());
    open_settings(&mut ui);
    ui.wait_until("credential store loaded", |_, cx, app| {
        app.auths().read(cx).store(&MachineId::local()).is_some()
    });
    ui.act(|w, cx| w.press("secondary-f", cx));
    ui.act(|w, cx| w.input("file", cx));
    ui.settle();
    open_settings_page(&mut ui, "Providers");
    ui.wait_until("store stays selected", |w, _, _| {
        is_visible(w, "providers-store-os")
    });
}
