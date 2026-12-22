//! Controlled replies exercise the wizard through real Settings interactions.
use super::*;
use crate::settings_view::wizard::*;
use std::collections::VecDeque;

const BASE: &str = "http://127.0.0.1:8317/v1";
fn address() -> Address {
    Address {
        base: BASE.into(),
        api: Api::Responses,
    }
}

#[derive(Clone, Default)]
struct Inbox(Rc<RefCell<VecDeque<Intent>>>);
impl Inbox {
    fn take(&self, ui: &mut Harness) -> Intent {
        ui.wait_until("a setup action", |_, _, _| !self.0.borrow().is_empty());
        self.0.borrow_mut().pop_front().unwrap()
    }
}

fn start(name: &'static str, profile: Profile) -> (Harness, Inbox) {
    let fake = FakeDaemon::start(Script::default());
    fake.set_api_key(KEY_AUTH, None);
    let mut ui = Harness::open(name, fake.target(), Some(fake), Projects::default());
    let inbox = mount(&mut ui, profile);
    (ui, inbox)
}
fn mount(ui: &mut Harness, profile: Profile) -> Inbox {
    let inbox = Inbox::default();
    let queue = inbox.clone();
    ui.cx.update(|cx| {
        cx.set_global(Mount(Rc::new(move |_| {
            let queue = queue.clone();
            Some((
                profile.clone(),
                Rc::new(move |intent| queue.0.borrow_mut().push_back(intent)),
            ))
        })));
    });
    open_settings(ui);
    open_settings_page(ui, "Providers");
    ui.wait_until("provider picker", |w, _, _| is_visible(w, "providers-add"));
    inbox
}

fn add(ui: &mut Harness) {
    ui.click("providers-add");
    ui.act(|w, cx| w.input("cliproxyapi", cx));
    ui.settle();
    ui.act(|w, cx| w.press("enter", cx));
    ui.wait_until("address", |w, _, _| is_visible(w, "cp-input"));
}

/// Add can opt in without a key. Discovery retry must not save again.
#[test]
fn keyless_setup() {
    let (mut ui, inbox) = start("proxy-add", Profile::New(address()));
    add(&mut ui);
    shots(&mut ui, "address");
    ui.click("cp-next");
    let Intent::Preview(candidate, tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert_eq!(candidate.base, BASE);
    assert_eq!(candidate.api, Api::Responses);
    assert!(tx.send(Ok((candidate, KeyPrompt::Optional))).is_ok());
    ui.wait_until("save", |w, _, _| is_visible(w, "cp-input"));
    shots(&mut ui, "confirm");
    ui.click("cp-next");
    let Intent::Save(key, tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(key.is_none());
    assert!(tx
        .send(Ok(Discovery {
            profile: Profile::Installed(address(), None),
            models: None,
            unchecked: false
        }))
        .is_ok());
    ui.wait_for_label("cp-next", "Retry discovery");
    shots(&mut ui, "retry");
    ui.click("cp-next");
    let Intent::Discover(tx) = inbox.take(&mut ui) else {
        panic!()
    };
    drop(tx);
    ui.wait_for_label("cp-next", "Retry discovery");
    ui.click("cp-next");
    let Intent::Discover(tx) = inbox.take(&mut ui) else {
        panic!("retry discovery only")
    };
    tx.send(Ok(Some(2))).unwrap();
    let Intent::Inspect(tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx
        .send(Availability::Available((BASE.into(), Association::Off)))
        .is_ok());
    ui.wait_for_label("cp-next", "Set up quotas");
    ui.click("cp-cancel");
    ui.wait_until("editable", |w, _, _| is_usable(w, "cp-edit"));
    assert!(inbox.0.borrow().is_empty());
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

fn model() -> Address {
    Address {
        base: MODEL_BASE.into(),
        api: Api::Chat,
    }
}

impl Inbox {
    fn preview(&self, ui: &mut Harness, prompt: KeyPrompt) {
        let Intent::Preview(candidate, tx) = self.take(ui) else {
            panic!("expected address preview")
        };
        assert_eq!(candidate.base.trim_end_matches('/'), MODEL_BASE);
        assert_eq!(candidate.api, Api::Chat);
        assert!(
            tx.send(Ok((model(), prompt))).is_ok(),
            "preview still current"
        );
        ui.wait_for_label("cp-next", "Save and discover models");
    }

    fn monitor(&self, ui: &mut Harness, association: Association) {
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

/// Credentials belong to the confirmed address. Back discards the inference
/// draft; the monitor needs its own test and a second explicit confirmation.
#[test]
fn independent_confirmations() {
    let (mut ui, inbox) = start("proxy-key", Profile::New(address()));
    add(&mut ui);
    replace(&mut ui, "https://gateway.example/team/v1/");
    ui.click("cp-api-Chat Completions");
    shots(&mut ui, "chat");
    ui.click("cp-next");
    inbox.preview(&mut ui, KeyPrompt::Optional);
    ui.act(|w, cx| w.input("discard-me", cx));
    ui.click("cp-change");
    ui.wait_for_label("cp-next", "Continue");
    enter(&mut ui);
    inbox.preview(&mut ui, KeyPrompt::Keep);
    ui.act(|w, cx| w.input("model-fixture", cx));
    shots(&mut ui, "masked");
    ui.act(|w, cx| {
        w.press("enter", cx);
        w.press("enter", cx);
    });
    let Intent::Save(key, tx) = inbox.take(&mut ui) else {
        panic!("save only")
    };
    assert!(matches!(key.as_deref(), Some("model-fixture")));
    assert!(inbox.0.borrow().is_empty());
    assert!(tx
        .send(Ok(Discovery {
            profile: Profile::Installed(model(), Some("fixture".into())),
            models: Some(3),
            unchecked: false
        }))
        .is_ok());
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
    ui.wait_until("editable", |w, _, _| is_usable(w, "cp-sign-out"));
    ui.click("cp-sign-out");
    let Intent::SignOut(auth, tx) = inbox.take(&mut ui) else {
        panic!("forget just the key")
    };
    assert_eq!(auth, "fixture");
    scale_window(&mut ui, 100, (1200., 1200.));
    ui.act(|w, _| {
        assert!(
            !is_usable(w, "providers-store-os"),
            "store switch allowed before logout acknowledgement"
        );
    });
    assert!(tx.send(Ok(Profile::Installed(model(), None))).is_ok());
    ui.wait_until("still editable", |w, _, _| {
        is_usable(w, "cp-edit") && !is_visible(w, "cp-sign-out")
    });
}

fn accept_edit(ui: &mut Harness, inbox: &Inbox) {
    ui.click("cp-edit");
    ui.wait_for_label("cp-next", "Continue");
    enter(ui);
    inbox.preview(ui, KeyPrompt::Environment);
    ui.click("cp-next");
    let Intent::Save(key, tx) = inbox.take(ui) else {
        panic!("save")
    };
    assert!(key.is_none(), "no replacement for environment key");
    assert!(
        tx.send(Ok(Discovery {
            profile: Profile::Installed(model(), None),
            models: Some(3),
            unchecked: true
        }))
        .is_ok(),
        "save still current"
    );
}

/// A declined or failed test does not enable, repeat inference or reuse a key.
#[test]
fn recover_monitoring() {
    let (mut ui, inbox) = start("proxy-edit", Profile::Installed(model(), None));
    shots(&mut ui, "keyless");
    accept_edit(&mut ui, &inbox);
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
    ui.wait_until("saved", |w, _, _| is_usable(w, "cp-edit"));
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
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("workstation")];
    let mut ui = Harness::open_with(
        "proxy-remote",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("workstation".into(), socket)],
            ..Machines::default()
        },
    );
    let inbox = mount(&mut ui, Profile::Installed(model(), None));
    accept_edit(&mut ui, &inbox);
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
    ui.wait_until("workstation", |w, _, _| is_usable(w, "cp-edit"));
    assert!(test
        .send(Ok(Coverage {
            eligible: 1,
            skipped: 0
        }))
        .is_err());
    accept_edit(&mut ui, &inbox);
    ui.wait_for_label("cp-next", "Done");
    shots(&mut ui, "saved");
    assert!(inbox.0.borrow().is_empty());
    ui.click("cp-next");
    ui.wait_until("editable", |w, _, _| is_usable(w, "cp-edit"));
    ui.click("cp-edit");
    ui.wait_for_label("cp-next", "Continue");
    enter(&mut ui);
    let Intent::Preview(_, old) = inbox.take(&mut ui) else {
        panic!()
    };
    remote.restart();
    ui.wait_until("reconnected", |w, _, _| {
        is_usable(w, "cp-edit") && remote.limits_reads().len() == 2
    });
    assert!(old.send(Ok((model(), KeyPrompt::Keep))).is_err());
    assert!(inbox.0.borrow().is_empty());
}

/// A key isn't sent to an unavailable store or carried through Cancel.
#[test]
fn store_and_cancel() {
    let (mut ui, inbox) = start("proxy-store", Profile::Installed(model(), None));
    ui.click("cp-edit");
    for hint in [
        KeyPrompt::ChooseStore(Blank::NoKey),
        KeyPrompt::ChooseStore(Blank::Keep),
        KeyPrompt::Unavailable,
    ] {
        ui.wait_for_label("cp-next", "Continue");
        enter(&mut ui);
        let Intent::Preview(a, tx) = inbox.take(&mut ui) else {
            panic!()
        };
        let unavailable = matches!(hint, KeyPrompt::Unavailable);
        let keep = matches!(hint, KeyPrompt::ChooseStore(Blank::Keep));
        assert!(tx.send(Ok((a, hint))).is_ok());
        if unavailable {
            ui.wait_for_label("cp-next", "Check address");
            ui.click("cp-next");
        } else {
            ui.wait_for_label("cp-next", "Save and discover models");
            let message = ui.label("cp-key-status").expect("blank meaning");
            assert!(message.contains(if keep { "Keep the saved" } else { "No API key" }));
            ui.click("cp-change");
        }
    }
    ui.wait_for_label("cp-next", "Continue");
    enter(&mut ui);
    inbox.preview(&mut ui, KeyPrompt::Keep);
    ui.act(|w, cx| w.input("discard-me", cx));
    scale_window(&mut ui, 100, (1200., 1200.));
    ui.click("providers-store-os");
    ui.wait_for_daemon("store changed", FakeDaemon::os_store_chosen);
    let Intent::Reload(tx) = inbox.take(&mut ui) else {
        panic!("new store needs a fresh method")
    };
    assert!(tx
        .send(Some(Profile::Installed(model(), Some("current".into()))))
        .is_ok());
    ui.wait_for_label("cp-next", "Continue");
    ui.click("cp-cancel");
    ui.wait_until("key available", |w, _, _| is_usable(w, "cp-sign-out"));
    ui.click("providers-store-file");
    let Intent::Reload(tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx.send(None).is_ok());
    ui.settle();
    ui.click("providers-store-os");
    let Intent::Reload(tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx
        .send(Some(Profile::Installed(model(), Some("current".into()))))
        .is_ok());
    ui.settle();
    ui.act(|w, _| {
        assert!(
            is_usable(w, "cp-sign-out"),
            "matching store read did not recover sign-out"
        );
    });
    ui.click("providers-store-file");
    let Intent::Reload(tx) = inbox.take(&mut ui) else {
        panic!("check the file store")
    };
    assert!(tx.send(Some(Profile::Installed(model(), None))).is_ok());
    ui.wait_until("no stored key", |w, _, _| {
        !is_visible(w, "cp-sign-out") && is_usable(w, "cp-edit")
    });
    ui.click("cp-edit");
    ui.wait_for_label("cp-next", "Continue");
    enter(&mut ui);
    inbox.preview(&mut ui, KeyPrompt::Keep);
    enter(&mut ui);
    let Intent::Save(key, tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(key.is_none());
    assert!(tx
        .send(Err("Provider changed. Review the profile again."))
        .is_ok());
    let Intent::Reload(tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx.send(Some(Profile::Installed(model(), None))).is_ok());
    ui.wait_for_label("cp-next", "Done");
    assert!(inbox.0.borrow().is_empty());
}

/// A read of the credential store that lands after a newer choice is dropped:
/// the choice stays, and each choice checks the saved key once.
#[test]
fn a_late_store_read_keeps_the_newer_choice() {
    let (mut ui, inbox) = start("proxy-late-store", Profile::Installed(model(), None));
    scale_window(&mut ui, 100, (1200., 1200.));
    ui.wait_until("the store read", |w, cx, app| {
        is_usable(w, "providers-store-os")
            && app.auths().read(cx).store(&MachineId::local()).is_some()
    });
    ui.fake().hold(Answers::Statuses);
    // So a read held from here on names another store than the file, the one
    // chosen last below, and landing late would show.
    ui.fake().use_default_store();
    let choose = |ui: &mut Harness, store: &'static str, reads: usize| {
        ui.click(store);
        let Intent::Reload(tx) = inbox.take(ui) else {
            panic!("a new store checks the key")
        };
        // The answer reads the store again, which waits, as may the read
        // that opening Settings made.
        ui.wait_for_daemon("the read after the choice", |fake| {
            fake.waiting(Answers::Statuses) >= reads
        });
        tx
    };
    let _old = choose(&mut ui, "providers-store-os", 1);
    let current = choose(&mut ui, "providers-store-file", 2);

    ui.fake().release(Answers::Statuses);
    ui.wait_for_daemon("both reads answered", |fake| {
        fake.waiting(Answers::Statuses) == 0
    });
    ui.click("providers-store-os");
    let Intent::Reload(last) = inbox.take(&mut ui) else {
        panic!("a new store checks the key")
    };
    assert!(
        current
            .send(Some(Profile::Installed(model(), None)))
            .is_err(),
        "the newest choice replaces the check before it"
    );
    assert!(last
        .send(Some(Profile::Installed(model(), Some("current".into()))))
        .is_ok());
    ui.wait_until("the key of the store chosen last", |w, _, _| {
        is_usable(w, "cp-sign-out")
    });
    assert!(inbox.0.borrow().is_empty(), "one check for each choice");
}

/// Rechecking an uncertain enable can confirm an association, not which key won.
#[test]
fn uncertain_enable() {
    let (mut ui, inbox) = start("proxy-uncertain", Profile::Installed(model(), None));
    accept_edit(&mut ui, &inbox);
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

/// Declining discovery retry keeps setup available without a second save.
#[test]
fn resume_monitor_only() {
    let (mut ui, inbox) = start("proxy-resume", Profile::Installed(model(), None));
    ui.click("cp-edit");
    ui.wait_for_label("cp-next", "Continue");
    enter(&mut ui);
    inbox.preview(&mut ui, KeyPrompt::Keep);
    enter(&mut ui);
    let Intent::Save(_, tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx
        .send(Ok(Discovery {
            profile: Profile::Installed(model(), Some("current".into())),
            models: None,
            unchecked: false
        }))
        .is_ok());
    ui.wait_for_label("cp-next", "Retry discovery");
    ui.click("cp-cancel");
    ui.wait_until("resume or edit", |w, _, _| is_usable(w, "cp-monitor"));
    ui.click("cp-edit");
    ui.wait_for_label("cp-next", "Continue");
    replace(&mut ui, "invalid");
    enter(&mut ui);
    let Intent::Preview(_, tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx.send(Err("Invalid address")).is_ok());
    let Intent::Reload(tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx
        .send(Some(Profile::Installed(model(), Some("current".into()))))
        .is_ok());
    ui.wait_for_label("cp-next", "Done");
    ui.click("cp-next");
    for (result, hint) in [
        (Availability::Unavailable, "connection"),
        (Availability::UpdateRequired, "Update Rho"),
    ] {
        ui.wait_until("quota setup", |w, _, _| is_usable(w, "cp-monitor"));
        shots(&mut ui, "monitor");
        ui.click("cp-monitor");
        let Intent::Inspect(tx) = inbox.take(&mut ui) else {
            panic!()
        };
        assert!(tx.send(result).is_ok());
        ui.wait_for_label("cp-next", "Done");
        assert!(ui
            .label("cp-summary")
            .is_some_and(|text| text.contains(hint)));
        ui.click("cp-next");
    }
    ui.wait_until("edit only", |w, _, _| {
        is_usable(w, "cp-edit") && !is_visible(w, "cp-monitor")
    });
    accept_edit(&mut ui, &inbox);
    let Intent::Inspect(tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx.send(Availability::Inapplicable).is_ok());
    ui.wait_for_label("cp-next", "Done");
    assert!(ui
        .label("cp-summary")
        .is_some_and(|text| text.contains("local inference profile")));
}

/// Settings search must never leave a key input without its destination.
#[test]
fn search_confirmation() {
    let (mut ui, inbox) = start("proxy-search", Profile::Installed(model(), None));
    accept_edit(&mut ui, &inbox);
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
    let (mut ui, inbox) = start("proxy-change", Profile::Installed(model(), None));
    accept_edit(&mut ui, &inbox);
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
    ui.act(|w, _| {
        assert!(!is_usable(w, "cp-edit") && !is_visible(w, "cp-monitor"));
    });
}

/// A confirmed write can finish after the Settings visit. Its shared
/// sign-in result must still arrive without opening Providers again.
#[test]
fn leaving_during_save() {
    let fake = FakeDaemon::start(Script {
        failed_provider_lists: 1,
        ..Script::default()
    });
    fake.set_api_key(KEY_AUTH, None);
    let mut ui = Harness::open(
        "proxy-close",
        fake.target(),
        Some(fake),
        Projects::default(),
    );
    let inbox = mount(&mut ui, Profile::New(address()));
    let id = MachineId::local();
    ui.wait_until("initial provider read failed", |_, cx, app| {
        matches!(
            app.auths().read(cx).providers(&id),
            Some(crate::auths::Providers::Failed(_))
        )
    });
    add(&mut ui);
    ui.click("cp-next");
    let Intent::Preview(a, tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx.send(Ok((a, KeyPrompt::Optional))).is_ok());
    ui.wait_for_label("cp-next", "Save and discover models");
    ui.click("cp-next");
    let Intent::Save(_, tx) = inbox.take(&mut ui) else {
        panic!()
    };
    open_settings_page(&mut ui, "Appearance");
    ui.wait_until("left providers", |w, _, _| !is_visible(w, "providers-add"));
    ui.fake().set_api_key(KEY_AUTH, Some("fixture"));
    assert!(
        tx.send(Ok(Discovery {
            profile: Profile::Installed(address(), None),
            models: Some(1),
            unchecked: false
        }))
        .is_ok(),
        "navigation abandoned a submitted save"
    );
    ui.wait_until("both shared lists refreshed", |_, cx, app| {
        let auths = app.auths().read(cx);
        matches!(
            auths.providers(&id),
            Some(crate::auths::Providers::Ready(_))
        ) && auths
            .profile(&id, KEY_AUTH)
            .is_some_and(|p| p.status == rho_ui_core::AuthStatus::SignedIn)
    });
    assert!(inbox.0.borrow().is_empty());
}

/// A profile changed elsewhere isn't a temporary failure to fetch models.
#[test]
fn discovery_conflict() {
    let (mut ui, inbox) = start("proxy-conflict", Profile::Installed(model(), None));
    ui.click("cp-edit");
    ui.wait_for_label("cp-next", "Continue");
    ui.click("cp-next");
    inbox.preview(&mut ui, KeyPrompt::Optional);
    ui.click("cp-next");
    let Intent::Save(_, tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx
        .send(Ok(Discovery {
            profile: Profile::Installed(model(), None),
            models: None,
            unchecked: false
        }))
        .is_ok());
    ui.wait_for_label("cp-next", "Retry discovery");
    ui.click("cp-next");
    let Intent::Discover(tx) = inbox.take(&mut ui) else {
        panic!()
    };
    tx.send(Err("Provider changed")).unwrap();
    let Intent::Reload(tx) = inbox.take(&mut ui) else {
        panic!()
    };
    assert!(tx.send(Some(Profile::New(address()))).is_ok());
    ui.wait_for_label("cp-next", "Done");
    assert!(ui
        .label("cp-summary")
        .is_some_and(|s| s.contains("Provider changed")));
    ui.click("cp-next");
    add(&mut ui);
    assert!(inbox.0.borrow().is_empty());
}

/// A separate provider setup read must not filter away an already loaded
/// credential-store row while navigating to it from a global search.
#[test]
fn search_while_opening_providers() {
    let fake = FakeDaemon::start(Script::default());
    let mut ui = Harness::open("proxy-find", fake.target(), Some(fake), Projects::default());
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
