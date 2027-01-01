//! First-run onboarding against a fake rho that no one has set up
//! ([`ConversationModel::Unchosen`]): a login or a key, then the model,
//! which rho-ui writes to the agent setting `model`.

use futures::channel::oneshot;
use rho_ui_core::fake_daemon::{
    Antigravity, ClaudeCode, ConversationModel, DevinOptions, OLLAMA_ADDRESS,
};
use rho_ui_core::{ConfigTable, DaemonError};

use super::*;
use crate::onboarding::machine::{Install, Journey, Step};
use crate::rho_install::{Installs, Offer};

/// A rho no one has set up: no model, nothing signed in, and no agent
/// found on its machine.
pub(super) fn unset() -> Script {
    Script {
        claude_code: ClaudeCode::Missing,
        antigravity: Antigravity::Missing,
        devin: DevinOptions::Missing,
        signed_out: true,
        conversation_model: ConversationModel::Unchosen,
        ..Script::default()
    }
}

/// `model` of the fake's provider, as the setting holds it.
fn fake_model(model: &str) -> SettingValue {
    SettingValue::Model(ModelSelection::Rho {
        provider: "fake".to_owned(),
        model: model.to_owned(),
    })
}

/// Whether `machine` is being onboarded.
pub(super) fn onboarding(cx: &App, app: &RhoApp, machine: &MachineId) -> bool {
    app.onboarding().read(cx).journey(machine).is_some()
}

/// Waits for `id`, then shoots `step`.
pub(super) fn shoot_at(ui: &mut Harness, id: &'static str, step: &str) {
    ui.wait_until(id, |window, _, _| is_visible(window, id));
    ui.shot(step);
}

/// Clicks Continue once it takes a click.
pub(super) fn next(ui: &mut Harness) {
    ui.click("onboarding-continue");
}

/// Waits for the provider's models, the first picked.
pub(super) fn wait_for_models(ui: &mut Harness) {
    ui.wait_until("the provider's models", |window, _, _| {
        window
            .try_find("onboarding-model-0-radio")
            .is_some_and(|radio| radio.checked() == Some(true))
    });
}

/// This machine, the only one, sets up over the whole window, from the
/// providers rho offers, popular first and the rest behind More, read
/// again when rho couldn't give them. A login
/// starts only from Continue in browser and waits for it; one the daemon
/// refuses, as busy with another client's, can be tried again; Back stops
/// it, so another can start. The model picked is written to rho, and Done
/// returns to the app.
#[test]
fn this_machine_sets_up_with_a_login() {
    let script = Script {
        failed_provider_lists: 1,
        ..unset()
    };
    let mut ui = Harness::start("onboarding", script);
    ui.wait_until("the welcome", |window, _, _| {
        is_visible(window, "onboarding-continue")
    });
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "open-settings"),
            "the sidebar waits for the setup"
        );
    });
    ui.shot("welcome");

    next(&mut ui);
    // A list rho couldn't give says why, and is read again on request.
    shoot_at(&mut ui, "onboarding-problem", "providers-failed");
    ui.click("onboarding-retry");
    shoot_at(&mut ui, "onboarding-provider-0", "providers");
    // rho's popular providers first, the rest behind More.
    ui.act(|window, _| {
        assert!(!is_visible(window, "onboarding-provider-1"));
    });
    ui.click("onboarding-more");
    shoot_at(&mut ui, "onboarding-provider-2", "providers-more");
    ui.act(|window, cx| window.click("onboarding-provider-0", cx));
    ui.shot("provider-picked");

    next(&mut ui);
    shoot_at(&mut ui, "onboarding-continue", "login");
    // A login under way in another client refuses this one, to try again.
    ui.fake().login_elsewhere();
    next(&mut ui);
    shoot_at(&mut ui, "onboarding-problem", "login-busy");
    ui.fake().end_login_elsewhere();
    next(&mut ui);
    shoot_at(&mut ui, "onboarding-prompt", "login-prompted");

    ui.click("onboarding-back");
    ui.wait_until("the login stopped", |window, cx, app| {
        is_visible(window, "onboarding-provider-0")
            && app.auths().read(cx).login(&MachineId::local()).is_none()
    });
    next(&mut ui);
    next(&mut ui);
    ui.wait_until("the login's page", |window, _, _| {
        is_visible(window, "onboarding-prompt")
    });
    ui.fake().approve_login();
    wait_for_models(&mut ui);
    ui.shot("model");

    ui.act(|window, cx| window.click("onboarding-model-1", cx));
    next(&mut ui);
    ui.wait_for_daemon("the model saved", |fake| {
        fake.agent_setting("model") == Some(fake_model("large"))
    });
    shoot_at(&mut ui, "onboarding-model", "ready");

    next(&mut ui);
    ui.wait_until("the app", |window, cx, app| {
        !onboarding(cx, app, &MachineId::local()) && is_visible(window, "empty-new-session")
    });
    ui.shot("done");
}

#[test]
fn a_replacement_connection_restores_the_method_but_not_its_key() {
    let mut ui = Harness::start("setup-replaced", unset());
    next(&mut ui);
    ui.click("onboarding-provider-0");
    next(&mut ui);
    click_label(&mut ui, "API key");
    ui.click("onboarding-key");
    ui.act(|window, cx| window.input("discard-me", cx));

    let fresh = FakeDaemon::start(unset());
    let target = fresh.target();
    let app = ui.app.clone();
    let local = MachineId::local();
    let auths = ui.cx.update(|cx| app.read(cx).auths().clone());
    let old = ui.cx.update(|cx| {
        app.read(cx)
            .onboarding()
            .read(cx)
            .key(&local)
            .expect("key")
            .clone()
    });
    ui.cx.update(|cx| {
        cx.spawn(async move |cx| {
            let (daemon, _events) = Daemon::connect(target).await.expect("it connects");
            auths.update(cx, |auths, cx| {
                auths.connected(&MachineId::local(), daemon, cx);
            });
        })
        .detach();
    });
    ui.wait_until("the new connection's sign-in form", |window, cx, app| {
        let auths = app.auths().read(cx);
        app.onboarding()
            .read(cx)
            .key(&local)
            .is_some_and(|key| key != &old)
            && auths.store(&local).is_some()
            && is_visible(window, "onboarding-key")
    });
    ui.cx.update(|cx| {
        let setup = app.read(cx).onboarding().read(cx);
        assert!(setup.key(&local).expect("key").read(cx).value().is_empty());
    });
    ui.shot("new-form");
    // A delayed Enter from the retired input must not submit the new form.
    ui.act(|window, cx| {
        window.input("not-submitted", cx);
        old.update(cx, |_, cx| {
            cx.emit(gpui_kit::component::input::InputEvent::PressEnter {
                shift: false,
                secondary: false,
            });
        });
    });
    ui.cx.update(|cx| {
        let setup = app.read(cx).onboarding().read(cx);
        assert_eq!(
            setup.key(&local).expect("key").read(cx).value().as_ref(),
            "not-submitted"
        );
        let auths = app.read(cx).auths().clone();
        auths.update(cx, |auths, cx| auths.forget(&local, cx));
    });
    ui.wait_until("a real loss leaves sign-in", |window, _, _| {
        !is_visible(window, "onboarding-key")
    });
    assert!(!fresh.signed_in(KEY_AUTH));
}

#[test]
fn a_profile_read_survives_a_recheck_but_not_a_store_change() {
    use rho_ui_core::fake_daemon::Answers;
    let daemon = FakeDaemon::start(unset());
    daemon.miss_os_store();
    let mut ui = Harness::open(
        "setup-read",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    next(&mut ui);
    ui.click("onboarding-provider-0");
    next(&mut ui);
    let local = MachineId::local();
    let app = ui.app.clone();
    for (action, accepted) in [
        ("onboarding-store-retry", true),
        ("onboarding-store-file", false),
    ] {
        ui.fake().hold(Answers::AuthLists);
        let result = Rc::new(Cell::new(None));
        let done = Rc::clone(&result);
        ui.cx.update(|cx| {
            let auths = app.read(cx).auths().clone();
            let read = auths.update(cx, |auths, cx| auths.read_again(&local, cx));
            cx.spawn(async move |_| done.set(Some(read.await))).detach();
        });
        ui.wait_for_daemon("profiles waiting", |fake| {
            fake.waiting(Answers::AuthLists) > 0
        });
        ui.click(action);
        if accepted {
            ui.wait_until("the recheck finished", |window, _, _| {
                is_visible(window, "onboarding-problem")
            });
            // The overlapping read will now return a different store status.
            ui.fake().use_default_store();
        }
        ui.fake().release(Answers::AuthLists);
        ui.wait_until("profiles returned", |_, _, _| result.get().is_some());
        assert_eq!(result.get(), Some(accepted), "{action}");
        if accepted {
            ui.cx.update(|cx| {
                assert!(app
                    .read(cx)
                    .auths()
                    .read(cx)
                    .store(&local)
                    .is_some_and(|s| s.unreachable.is_some()));
            });
        }
    }
}

/// Neither Enter nor rechecking a missing keyring consents to an unencrypted
/// file. Choosing the file still leaves signing in to the user.
#[test]
fn a_missing_keyring_waits_for_an_explicit_choice() {
    use rho_ui_core::CredentialStoreKind;

    let daemon = FakeDaemon::start(unset());
    daemon.miss_os_store();
    let mut ui = Harness::open(
        "onboarding-store",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    next(&mut ui);
    ui.click("onboarding-provider-0");
    next(&mut ui);
    shoot_at(&mut ui, "onboarding-store-file", "unavailable");
    ui.act(|window, cx| {
        window.press("enter", cx);
        window.press("enter", cx);
    });
    ui.click("onboarding-store-retry");
    let machine = MachineId::local();
    ui.wait_until("the unsuccessful recheck", |window, cx, app| {
        let auths = app.auths().read(cx);
        is_visible(window, "onboarding-store-file")
            && is_visible(window, "onboarding-problem")
            && !auths.store_busy(&machine)
            && auths
                .store(&machine)
                .is_some_and(|s| s.store == CredentialStoreKind::Os)
            && auths.login(&machine).is_none()
    });
    ui.click("onboarding-back");
    next(&mut ui);
    ui.click("onboarding-store-file");
    ui.wait_until("the sign-in form, not a login", |window, cx, app| {
        let auths = app.auths().read(cx);
        is_visible(window, "onboarding-continue")
            && auths.login(&machine).is_none()
            && auths
                .store(&machine)
                .is_some_and(|s| s.store == CredentialStoreKind::File)
    });
}

/// Picks the first provider and saves `key` as its API key.
pub(super) fn sign_in_with_key(ui: &mut Harness, key: &str) {
    ui.click("onboarding-provider-0");
    next(ui);
    // The provider's first way in is its account; its key is the other.
    click_label(ui, "API key");
    enter_key(ui, key);
}

/// Enters `key` in the key box, and goes on.
pub(super) fn enter_key(ui: &mut Harness, key: &str) {
    ui.click("onboarding-key");
    ui.act(|window, cx| window.input(key, cx));
    next(ui);
}

/// A model list that fails is read again on Retry, and the setup goes
/// on: rho tells a client it refused of no change by itself.
#[test]
fn a_failed_model_list_is_read_again() {
    let daemon = FakeDaemon::start(unset());
    daemon.fail_model_lists(usize::MAX);
    let mut ui = Harness::open(
        "onboarding-models",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    next(&mut ui);
    sign_in_with_key(&mut ui, "sk-fake");
    ui.wait_until("the list failed", |window, _, _| {
        is_visible(window, "onboarding-problem")
    });
    shots(&mut ui, "failed");
    ui.fake().fail_model_lists(0);
    ui.click("onboarding-retry");
    wait_for_models(&mut ui);
    next(&mut ui);
    ui.wait_for_daemon("the model saved", |fake| {
        fake.agent_setting("model") == Some(fake_model("small"))
    });
    next(&mut ui);
    ui.wait_until("the app", |window, cx, app| {
        !onboarding(cx, app, &MachineId::local()) && is_visible(window, "empty-new-session")
    });
}

/// This machine sets up on a local Ollama server: its address, rho's own
/// filled in, then its models. A server that doesn't answer says why under
/// the field; one behind a key takes it under the address, and lists its
/// models once both are saved.
#[test]
fn this_machine_sets_up_on_an_ollama_server() {
    let mut ui = Harness::start("onboarding-host", unset());
    ui.wait_until("the welcome", |window, _, _| {
        is_visible(window, "onboarding-continue")
    });
    next(&mut ui);
    ui.wait_until("the providers", |window, _, _| {
        is_visible(window, "onboarding-provider-0")
    });
    ui.click("onboarding-more");
    ui.wait_until("Ollama", |window, _, _| {
        is_visible(window, "onboarding-provider-2")
    });
    ui.act(|window, cx| window.click("onboarding-provider-2", cx));
    next(&mut ui);
    shoot_at(&mut ui, "onboarding-address", "address");
    let address = |cx: &App, app: &RhoApp| {
        let address = app.onboarding().read(cx).address(&MachineId::local());
        address.map(|address| address.read(cx).value().to_string())
    };
    ui.wait_until("rho's address for it", |_, cx, app| {
        address(cx, app).as_deref() == Some(OLLAMA_ADDRESS)
    });

    click_label(&mut ui, "API key");
    shoot_at(&mut ui, "onboarding-key", "address-key");
    click_label(&mut ui, "No sign-in");
    ui.wait_until("the key gone", |window, _, _| {
        !is_visible(window, "onboarding-key")
    });
    // Arrows go from one way to the next: the key's box doesn't take them.
    ui.act(|window, cx| window.press("right", cx));
    ui.wait_until("the key's box", |window, _, _| {
        is_visible(window, "onboarding-key")
    });
    ui.act(|window, cx| window.press("right", cx));
    ui.wait_until("the key gone again", |window, _, _| {
        !is_visible(window, "onboarding-key")
    });

    ui.fake().stop_ollama();
    next(&mut ui);
    shoot_at(&mut ui, "onboarding-problem", "address-unreachable");
    ui.fake().start_ollama();
    click_label(&mut ui, "API key");
    ui.click("onboarding-key");
    ui.act(|window, cx| window.input("sk-ollama", cx));
    next(&mut ui);
    wait_for_models(&mut ui);
    ui.shot("address-model");
    assert!(ui.fake().signed_in(KEY_AUTH), "the server's key saved");
    assert_eq!(
        ui.fake()
            .config_table_entry(ConfigTable::Providers, "ollama"),
        Some(serde_json::json!({ "base_url": OLLAMA_ADDRESS }))
    );

    next(&mut ui);
    let pulled = SettingValue::Model(ModelSelection::Rho {
        provider: "ollama".to_owned(),
        model: "gpt-oss:20b".to_owned(),
    });
    ui.wait_for_daemon("the model saved", |fake| {
        fake.agent_setting("model") == Some(pulled.clone())
    });
}

/// In a window too short for every provider, the list scrolls under the
/// title while More, Continue and the dots stay in reach: the last
/// provider can be scrolled to, picked, and gone on from.
#[test]
fn a_short_window_scrolls_the_providers() {
    use crate::onboarding::{Choice, Listing};
    use gpui_kit::{point, ScrollDelta};
    let fake = FakeDaemon::start(unset());
    let machines = Machines {
        window: Some(size(px(1200.), px(480.))),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("onboarding-short", fake.target(), Some(fake), machines);
    ui.wait_until("the welcome", |window, _, _| {
        is_visible(window, "onboarding-continue")
    });
    next(&mut ui);
    ui.click("onboarding-more");
    let app = ui.app.clone();
    let (last, provider) = ui.cx.update(|cx| {
        let Listing::Ready(choices) = app
            .read(cx)
            .onboarding()
            .read(cx)
            .providers(&MachineId::local(), cx)
        else {
            panic!("the providers are listed");
        };
        let last = format!("onboarding-provider-{}", choices.len() - 1);
        let Choice { provider, .. } = choices.into_iter().last().expect("rho lists providers");
        (last, provider)
    });
    ui.wait_until("every provider", |window, _, _| {
        window.try_find(last.clone()).is_some()
    });
    ui.shot("providers");
    ui.act(|window, _| {
        assert!(
            !is_visible(window, last.clone()),
            "the list overflows the window"
        );
        for id in ["onboarding-more", "onboarding-continue", "onboarding-dots"] {
            assert!(is_visible(window, id), "{id} stays in reach");
        }
    });

    let down = ScrollDelta::Pixels(point(px(0.), px(-5000.)));
    ui.act(|window, cx| window.scroll("onboarding-provider-0", down, cx));
    ui.wait_until("the last provider", |window, _, _| {
        is_usable(window, last.clone())
    });
    ui.act(|window, cx| window.click(last.clone(), cx));
    ui.wait_until("the last provider picked", |window, _, _| {
        window
            .try_find(format!("{last}-radio"))
            .is_some_and(|radio| radio.checked() == Some(true))
    });
    ui.shot("provider-picked");

    next(&mut ui);
    ui.wait_until("its sign-in", |window, cx, app| {
        let journey = app.onboarding().read(cx).journey(&MachineId::local());
        matches!(
            journey.map(Journey::step),
            Some(Step::SignIn { provider: on, .. }) if *on == provider
        ) && is_visible(window, "onboarding-key")
    });
}

/// A remote machine that isn't set up sets up in the pane, named, when a
/// draft starts on it, while this machine stays as it was. The draft's
/// session, which rho refuses with no model, opens once it is set up. A refused key
/// keeps the step with the provider's words; a saved one lists its
/// models. Done shows the draft, signed in.
#[test]
fn a_remote_machine_sets_up_from_a_draft_with_a_key() {
    let local = FakeDaemon::start(Script::default());
    keep(&local, &["s1", "old"]);
    let remote = FakeDaemon::start(unset());
    keep(&remote, &["s1"]);
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("workstation")];
    let mut ui = Harness::open_with(
        "onboarding-remote",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("workstation".to_owned(), remote_socket)],
            ..Machines::default()
        },
    );
    ui.click("session-workstation-s1");
    ui.choose_new("Session");
    ui.wait_until("workstation's setup", |window, cx, app| {
        is_visible(window, "onboarding-machine")
            && onboarding(cx, app, &MachineId::remote("workstation"))
            && !onboarding(cx, app, &MachineId::local())
    });
    shoot_at(&mut ui, "onboarding-provider-0", "providers");
    // On a phone's page it fills the window, and would scroll under the
    // button that opens the sidebar.
    let mut wide = gpui_kit::Size::default();
    ui.act(|window, _| wide = window.viewport_size());
    scale_window(&mut ui, 100, (320., 568.));
    ui.shot("providers-phone");
    let (button, setup) = (ui.bounds_of("toggle-sidebar"), ui.bounds_of("onboarding"));
    assert!(button.bottom() <= setup.top(), "{button:?} on {setup:?}");
    scale_window(&mut ui, 100, (wide.width.into(), wide.height.into()));

    ui.act(|window, cx| window.click("onboarding-provider-0", cx));
    next(&mut ui);
    // The provider's first way in is its account; its key is the other.
    click_label(&mut ui, "API key");
    shoot_at(&mut ui, "onboarding-key", "key");
    ui.click("onboarding-key");
    ui.act(|window, cx| window.press("secondary-l", cx));
    ui.act(|window, cx| window.input(REFUSED_KEY, cx));
    next(&mut ui);
    shoot_at(&mut ui, "onboarding-problem", "key-refused");
    assert!(!remote.signed_in(KEY_AUTH));

    ui.click("onboarding-key");
    ui.act(|window, cx| window.input("sk-fake", cx));
    next(&mut ui);
    wait_for_models(&mut ui);
    assert!(remote.signed_in(KEY_AUTH));
    ui.shot("model");

    next(&mut ui);
    ui.wait_until("the model saved", |_, _, _| {
        remote.agent_setting("model") == Some(fake_model("small"))
    });
    shoot_at(&mut ui, "onboarding-model", "ready");

    next(&mut ui);
    ui.wait_until("the draft's session, signed in", |window, cx, app| {
        app.draft()
            .and_then(|draft| draft.read(cx).session_key())
            .is_some()
            && !is_visible(window, "onboarding")
            && !is_visible(window, "sign-in-card")
    });
    ui.shot("draft");
}

/// Runs `act` on the app's installs.
fn installs(
    ui: &mut Harness,
    act: impl FnOnce(&mut Installs, &mut gpui_kit::Context<'_, Installs>),
) {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let installs = app.read(cx).installs().clone();
        installs.update(cx, act);
    });
    ui.frame();
}

/// Waits for this machine's install step to be at `want`.
fn install_at(ui: &mut Harness, want: Install) {
    ui.wait_until("the install step", move |_, cx, app| {
        let journey = app.onboarding().read(cx).journey(&MachineId::local());
        journey.map(Journey::step) == Some(&Step::Install(want.clone()))
    });
}

/// Installs rho on this machine in place of rho's installer, which a test
/// can't run, ending as the sender it returns says.
fn install_without_installer(ui: &mut Harness) -> oneshot::Sender<Result<(), DaemonError>> {
    let (end, ended) = oneshot::channel();
    let run = async move {
        ended
            .await
            .unwrap_or_else(|_| Err(DaemonError::Unreachable("the test ended".to_owned())))
    };
    installs(ui, |installs, cx| {
        installs.install_with(&MachineId::local(), run, cx);
    });
    end
}

/// This machine without rho sets up over the whole window from the
/// install, in place of the connection's error, whose Reconnect couldn't help.
/// The step follows an install wherever it was started: one that failed
/// shows the installer's words, and Settings stays in reach. Once rho is
/// there, a daemon that doesn't
/// answer says why on the step, whose Reconnect connects; once it
/// answers, the setup goes on.
#[test]
fn this_machine_installs_rho_first() {
    let dir = tempfile::tempdir().expect("a folder for rho");
    let rho = dir.path().join("bin").join("rho");
    let fake = FakeDaemon::start(unset());
    // No rho runs until it is installed and Reconnect is clicked.
    fake.turn_away(usize::MAX);
    let machines = Machines {
        rho: Some(rho.clone()),
        ..Machines::default()
    };
    let local = MachineId::local();
    let mut ui = Harness::open_with("onboarding-install", fake.target(), Some(fake), machines);
    ui.wait_until("the welcome, with rho missing", |window, cx, app| {
        onboarding(cx, app, &local)
            && app.rho_offer(&local, cx) == Some(Offer::Install)
            && is_visible(window, "onboarding-continue")
    });
    next(&mut ui);
    install_at(&mut ui, Install::Offered);
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "retry-local"),
            "the install stands in for the connection's error"
        );
    });
    ui.shot("offered");

    let end = install_without_installer(&mut ui);
    install_at(&mut ui, Install::Running);
    ui.shot("running");
    let said = "==> Downloading rho 3.10.0 for x86_64-linux\ncurl: (6) Could not resolve host: github.com\nerror: download failed";
    let _ = end.send(Err(DaemonError::Unreachable(said.to_owned())));
    ui.wait_until("the installer's words", |window, cx, app| {
        let journey = app.onboarding().read(cx).journey(&MachineId::local());
        matches!(
            journey.map(Journey::step),
            Some(Step::Install(Install::Failed(_)))
        ) && is_visible(window, "onboarding-problem")
    });
    ui.shot("failed");
    // Settings is in reach, as for adding a remote machine instead.
    ui.click("onboarding-settings");
    ui.wait_until("the settings dialog", |window, _, _| {
        is_visible(window, "scroll-off")
    });
    close_dialogs(&mut ui);

    // The fake rho is a POSIX sh script.
    if cfg!(windows) {
        return;
    }
    let end = install_without_installer(&mut ui);
    install_at(&mut ui, Install::Running);
    std::fs::create_dir_all(rho.parent().expect("rho's folder")).expect("rho's folder");
    write_fake_rho(&rho, "false");
    let _ = end.send(Ok(()));
    install_at(&mut ui, Install::Installed);
    shoot_at(&mut ui, "onboarding-retry", "unreachable");

    ui.fake().turn_away(0);
    ui.click("onboarding-retry");
    ui.wait_until("rho's settings", |window, _, _| {
        window
            .try_find("onboarding-continue")
            .is_some_and(|button| button.disabled() != Some(true))
    });
    ui.shot("installed");
    next(&mut ui);
    shoot_at(&mut ui, "onboarding-provider-0", "on");
}
