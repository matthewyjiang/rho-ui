//! First-run onboarding against a fake rho that no one has set up
//! ([`ConversationModel::Unchosen`]): a login or a key, then the model,
//! which rho-ui writes to the agent setting `model`.

use rho_ui_core::fake_daemon::ConversationModel;

use super::*;

/// A rho no one has set up: no model, nothing signed in.
fn unset() -> Script {
    Script {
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
fn onboarding(cx: &App, app: &RhoApp, machine: &MachineId) -> bool {
    app.onboarding().read(cx).journey(machine).is_some()
}

/// Waits for `id`, then shoots `step`.
fn shoot_at(ui: &mut Harness, id: &'static str, step: &str) {
    ui.wait_until(id, |window, _, _| is_visible(window, id));
    ui.shot(step);
}

/// Clicks Continue once it takes a click.
fn next(ui: &mut Harness) {
    ui.click("onboarding-continue");
}

/// Waits for the provider's models, the first picked.
fn wait_for_models(ui: &mut Harness) {
    ui.wait_until("the provider's models", |window, _, _| {
        window
            .try_find("onboarding-model-0-radio")
            .is_some_and(|radio| radio.checked() == Some(true))
    });
}

/// This machine, the only one, sets up over the whole window. A login
/// starts only from Continue in browser and waits for it; one the daemon
/// refuses, as busy with another client's, can be tried again; Back stops
/// it, so another can start. The model picked is written to rho, and Done
/// returns to the app.
#[test]
fn this_machine_sets_up_with_a_login() {
    let mut ui = Harness::start("onboarding", unset());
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
    shoot_at(&mut ui, "onboarding-provider-1", "providers");
    ui.act(|window, cx| window.click("onboarding-provider-1", cx));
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
        is_visible(window, "onboarding-provider-1")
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

/// A remote machine that isn't set up sets up in the pane, named, when a
/// draft starts on it, while this machine stays as it was. A refused key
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
    ui.click("new-session");
    ui.wait_until("workstation's setup", |window, cx, app| {
        is_visible(window, "onboarding-machine")
            && onboarding(cx, app, &MachineId::remote("workstation"))
            && !onboarding(cx, app, &MachineId::local())
    });
    shoot_at(&mut ui, "onboarding-provider-0", "providers");

    ui.act(|window, cx| window.click("onboarding-provider-0", cx));
    next(&mut ui);
    shoot_at(&mut ui, "onboarding-key", "key");
    ui.click("onboarding-key");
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
    ui.wait_until("the draft, signed in", |window, _, app| {
        app.draft().is_some()
            && !is_visible(window, "onboarding")
            && !is_visible(window, "sign-in-card")
    });
    ui.shot("draft");
}
