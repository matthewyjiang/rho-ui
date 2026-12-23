//! The options of a session's agent a person chooses, Devin's platform, in
//! the settings panel's band (`session_settings/runtime_options.rs`), and
//! the mode a Devin draft opens its session in
//! (`fake_daemon/runtime_options.rs`).

use std::collections::BTreeMap;

use rho_ui_core::agent_settings::SettingValue;
use rho_ui_core::fake_daemon::{started_reason, DevinOptions};
use rho_ui_core::{AgentRuntime, PermissionMode, Runtime};

use super::experimental::offer;
use super::*;

/// The draft's session's id, once it is open on `runtime`.
fn draft_on(ui: &mut Harness, runtime: Runtime) -> String {
    ui.wait_until("the draft's session", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            draft.read(cx).session().is_some_and(|session| {
                !session.is_replaying() && session.engine().runtime() == Some(runtime)
            })
        })
    });
    ui.cx.update(|cx| {
        let draft = ui.app.read(cx).draft().expect("a draft");
        let session = draft.read(cx).session().expect("its session");
        session.id().to_string()
    })
}

/// Switches Devin on in Settings → Experimental, and picks one of its
/// models in the open draft's panel.
fn pick_devin(ui: &mut Harness) {
    offer(ui, Runtime::Devin);
    ui.click("config-panel");
    ui.wait_until("the runtimes", |window, _, _| {
        is_visible(window, "model-runtime-claude-code")
    });
    ui.act(|window, cx| window.input("devin", cx));
    ui.wait_until("Devin's models", |window, _, _| {
        is_usable(window, "model-devin/devin-swe21-low")
    });
    ui.click("model-devin/devin-swe21-low");
}

/// Opens the panel of the session shown, on its Platform row.
fn open_platform(ui: &mut Harness) {
    ui.act(|window, cx| {
        if is_visible(window, "config-panel-content") {
            window.press("escape", cx);
        }
    });
    ui.click("config-panel");
    ui.wait_until("the Platform row", |window, _, _| {
        is_visible(window, "runtime-option-platform-linux")
    });
}

/// A draft whose mode was set to Bypass, which isn't the machine's, asks
/// for it as it moves to Devin, the one mode Devin opens in; the draft's
/// first session asked for none. Platform picked there reaches the daemon
/// with the option no row shows, and a move to another project opens the
/// new session with both, in Bypass again; as does a daemon restart, with
/// the platform picked since.
#[test]
fn a_draft_on_devin_keeps_its_platform_and_mode() {
    let daemon = FakeDaemon::start(Script::default());
    let target = daemon.target();
    let projects = Projects::of(["/w/a", "/w/b"]);
    let mut ui = Harness::open("runtime-options", target, Some(daemon), projects);
    ui.open_draft();
    pick_project(&mut ui, "project-local:/w/a");
    ui.wait_until("the draft in /w/a", draft_in(Path::new("/w/a")));
    let first = draft_on(&mut ui, Runtime::Rho);
    assert_eq!(
        ui.fake().asked_mode(),
        None,
        "the machine's mode isn't asked"
    );

    ui.fake()
        .set_permission_mode(&first, PermissionMode::Bypass);
    ui.wait_until("Bypass in the draft", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            (draft.read(cx).session())
                .and_then(|session| session.options())
                .and_then(|options| options.permission_mode())
                .is_some_and(|mode| mode.current() == PermissionMode::Bypass)
        })
    });
    pick_devin(&mut ui);
    let on_devin = draft_on(&mut ui, Runtime::Devin);
    assert_eq!(ui.fake().asked_mode(), Some(PermissionMode::Bypass));

    ui.fake()
        .give_runtime_options(&on_devin, &[("org_id", "org-2")]);
    ui.wait_until("the session's options", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            (draft.read(cx).session()).is_some_and(|session| session.runtime_options().is_some())
        })
    });
    open_platform(&mut ui);
    ui.act(|window, _| assert_eq!(checked(window, "runtime-option-platform-linux"), Some(true)));
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(&mut ui, "choices");
    ui.click("runtime-option-platform-macos");
    let wanted = BTreeMap::from([
        ("org_id".to_owned(), "org-2".to_owned()),
        ("platform".to_owned(), "macos".to_owned()),
    ]);
    ui.wait_for_daemon("the platform", |fake| {
        fake.runtime_options(&on_devin).as_ref() == Some(&wanted)
    });
    ui.wait_until("macos shown", |window, _, _| {
        checked(window, "runtime-option-platform-macos") == Some(true)
    });
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(&mut ui, "picked");

    ui.act(|window, cx| window.press("escape", cx));
    pick_project(&mut ui, "project-local:/w/b");
    ui.wait_until("the draft in /w/b", draft_in(Path::new("/w/b")));
    let moved = draft_on(&mut ui, Runtime::Devin);
    assert_ne!(moved, on_devin, "a move opens another session");
    assert_eq!(ui.fake().runtime_options(&moved), Some(wanted));
    assert_eq!(ui.fake().asked_mode(), Some(PermissionMode::Bypass));

    open_platform(&mut ui);
    ui.click("runtime-option-platform-linux");
    let wanted = BTreeMap::from([
        ("org_id".to_owned(), "org-2".to_owned()),
        ("platform".to_owned(), "linux".to_owned()),
    ]);
    ui.wait_for_daemon("linux", |fake| {
        fake.runtime_options(&moved).as_ref() == Some(&wanted)
    });
    ui.fake().restart();
    ui.wait_until("the draft's session after the restart", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            draft
                .read(cx)
                .session()
                .is_some_and(|session| session.id().to_string() != moved && !session.is_replaying())
        })
    });
    let reopened = draft_on(&mut ui, Runtime::Devin);
    assert_eq!(ui.fake().runtime_options(&reopened), Some(wanted));
    assert_eq!(ui.fake().asked_mode(), Some(PermissionMode::Bypass));
}

/// Once a turn's prompt reached Devin, the Platform row stays, naming the
/// platform the session runs on, but takes no change, under rho's reason.
#[test]
fn the_platform_is_fixed_once_a_turn_started() {
    let mut ui = Harness::start("runtime-options-started", Script::default());
    ui.fake().edit_agent_setting(
        "behavior.permission_mode",
        SettingValue::Text("bypass".to_owned()),
    );
    ui.open_draft();
    draft_on(&mut ui, Runtime::Rho);
    pick_devin(&mut ui);
    draft_on(&mut ui, Runtime::Devin);
    assert_eq!(ui.fake().asked_mode(), None, "Bypass is the machine's mode");
    ui.send("hello");
    ui.wait_for_session("the agent's turn", |session| {
        session
            .engine()
            .unavailable(rho_ui_core::Capability::RuntimeOptions)
            .is_some()
    });
    open_platform(&mut ui);
    ui.wait_until("rho's reason", |window, _, _| {
        is_visible(window, "config-runtime-options-unavailable")
    });
    ui.wait_until("the row disabled", |window, _, _| {
        is_visible(window, "runtime-option-platform-macos")
            && !is_usable(window, "runtime-option-platform-macos")
    });
    assert_eq!(
        ui.label("config-runtime-options-unavailable"),
        Some(started_reason(AgentRuntime::Devin))
    );
    ui.act(|window, _| assert_eq!(checked(window, "runtime-option-platform-linux"), Some(true)));
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(&mut ui, "fixed");
}

/// Rho 3.18 lists every option Devin offered, those rho sets among them,
/// and says nothing of a preview: Devin gets no rows, and its name no mark.
#[test]
fn rho_3_18_shows_no_options() {
    let script = Script {
        devin: DevinOptions::Rho318,
        ..Script::default()
    };
    let mut ui = Harness::start("runtime-options-3-18", script);
    ui.fake().edit_agent_setting(
        "behavior.permission_mode",
        SettingValue::Text("bypass".to_owned()),
    );
    ui.open_draft();
    draft_on(&mut ui, Runtime::Rho);
    pick_devin(&mut ui);
    draft_on(&mut ui, Runtime::Devin);
    ui.click("config-panel");
    ui.wait_until("the panel", |window, _, _| {
        is_visible(window, "config-panel-content")
    });
    ui.act(|window, cx| window.input("devin", cx));
    ui.wait_until("Devin's section", |window, _, _| {
        is_visible(window, "model-runtime-devin")
    });
    assert_eq!(ui.label("model-runtime-devin").as_deref(), Some("Devin"));
    ui.wait_until("no Platform row", |window, _, _| {
        !is_visible(window, "runtime-option-platform")
            && !is_visible(window, "runtime-option-platform-linux")
    });
}
