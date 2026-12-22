//! Sessions on Devin, a preview runtime (rho 3.18): the picker, a draft
//! opened on it, the open and the switch rho refuses outside Bypass,
//! rho's words when its `devin` is signed out, and the name it goes by
//! (`fake_daemon/runtimes.rs`).

use rho_ui_core::agent_settings::SettingValue;
use rho_ui_core::fake_daemon::runtimes::{
    DEVIN_NEEDS_BYPASS, DEVIN_SIGNED_OUT, DEVIN_SIGNED_OUT_PROMPT,
};
use rho_ui_core::{AgentRuntime, PermissionMode, Runtime};

use super::*;

/// Devin's model `name`, as rho-ui names it.
fn devin(name: &str) -> ModelRef {
    ModelRef::new("devin", name)
}

/// Opens the composer's model list and searches it for Devin, whose
/// section is last, below the list's fold.
fn search_devin(ui: &mut Harness) {
    ui.click("config-panel");
    ui.wait_until("the runtimes", |window, _, _| {
        is_visible(window, "model-runtime-claude-code")
    });
    ui.act(|window, cx| window.input("devin", cx));
    ui.wait_until("Devin's models", |window, _, _| {
        is_usable(window, "model-devin/devin-swe21-low")
    });
}

/// A new session's picker lists Devin's models under "Devin preview", with
/// its mark; picking one, with rho's mode Bypass, the only one Devin runs
/// in, reopens the draft's session on Devin, its button naming the
/// runtime. A first turn
/// whose `devin` is signed out shows rho's words, which say how to sign
/// in, and the session's marks name Devin as a preview.
#[test]
fn a_devin_model_starts_a_devin_session() {
    let mut ui = Harness::start("devin", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    search_devin(&mut ui);
    assert_eq!(
        ui.label("model-runtime-devin").as_deref(),
        Some("Devin preview")
    );
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(&mut ui, "picker");

    ui.fake().edit_agent_setting(
        "behavior.permission_mode",
        SettingValue::Text("bypass".to_owned()),
    );
    ui.click("model-devin/devin-swe21-low");
    ui.wait_until("the draft on Devin", |window, cx, app| {
        app.draft().is_some_and(|draft| {
            draft.read(cx).session().is_some_and(|session| {
                session.engine().runtime() == Some(Runtime::Devin)
                    && session.options().is_some_and(|options| {
                        options.model().current() == &devin("devin-swe21-low")
                            && options.permission_mode().map(rho_ui_core::Choices::current)
                                == Some(PermissionMode::Bypass)
                    })
            })
        }) && label_of(window, "config-panel").as_deref()
            == Some("Devin preview · SWE-2.1 Low (Preview)")
    });
    assert_eq!(ui.fake().asked_runtime(), Some(Runtime::Devin));
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(&mut ui, "draft");

    ui.send(DEVIN_SIGNED_OUT_PROMPT);
    ui.wait_for_session("the failed turn", |session| {
        session.state() == &RunState::Failed(DEVIN_SIGNED_OUT.to_owned())
    });
    ui.wait_until("rho's words", |window, _, _| {
        is_visible(window, "turn-error")
    });
    shots(&mut ui, "signed-out");

    let mark: &'static str = format!("session-local-{}-runtime", ui.session().id()).leak();
    ui.wait_until("the marks", |window, _, _| {
        is_visible(window, "title-runtime") && is_visible(window, mark)
    });
    assert_eq!(ui.label("title-runtime").as_deref(), Some("Devin preview"));
    ui.act(|window, cx| window.hover(mark, cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "mark");
}

/// A draft moved to Devin while rho's mode is Auto, which Devin can't
/// open in, goes back to Rho with rho's words, so it can still start, not
/// stuck on a runtime that refuses it.
#[test]
fn a_draft_devin_refuses_goes_back_to_rho() {
    let mut ui = Harness::start("devin-refused-open", Script::default());
    ui.open_draft();
    ui.wait_until("the draft's session", |_, cx, app| {
        app.draft()
            .is_some_and(|draft| draft.read(cx).session().is_some())
    });
    search_devin(&mut ui);
    ui.click("model-devin/devin-swe21-low");
    ui.wait_until("the draft back on Rho", |window, cx, app| {
        app.draft().is_some_and(|draft| {
            let draft = draft.read(cx);
            draft.error() == Some(DEVIN_NEEDS_BYPASS)
                && draft
                    .session()
                    .is_some_and(|session| session.engine().runtime() == Some(Runtime::Rho))
        }) && is_visible(window, "draft-error-notice")
    });
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(&mut ui, "back-on-rho");
}

/// A Rho session's picker lists Devin's models to switch to, and asks
/// first, naming Devin as what starts from the summary. In Auto, the fake's
/// mode, rho refuses the switch, as Devin runs in no stricter mode: its
/// words show, and the session stays on Rho.
#[test]
fn a_switch_to_devin_outside_bypass_is_refused() {
    let mut ui = Harness::start("devin-switch", Script::default());
    replied(&mut ui);
    search_devin(&mut ui);
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(&mut ui, "picker");
    ui.click("model-devin/devin-swe21-low");
    // Kit's dialog labels only its title; the shots show its description,
    // which names Devin bare: "… and Devin starts fresh from the summary."
    ui.wait_until("the confirm", |window, _, _| {
        window
            .try_find_by_label("Switch to Devin preview · SWE-2.1 Low (Preview)?")
            .is_some()
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "confirm");
    confirm_switch(&mut ui);
    ui.wait_until("the refusal", |window, _, _| {
        is_visible(window, "session-error")
    });
    let shown = ui.label("session-error").unwrap_or_default();
    assert!(
        shown.contains(
            "could not switch to Devin: it can't run Auto or any stricter mode; it takes Bypass"
        ),
        "{shown}"
    );
    assert_eq!(ui.session().engine().runtime(), Some(Runtime::Rho));
    shots(&mut ui, "refused");
}

/// Settings → Agents names a user's agent on Devin by the runtime's name,
/// a preview, not as an unknown runtime.
#[test]
fn an_agent_on_devin_names_its_runtime() {
    let daemon = FakeDaemon::start(Script::default());
    daemon.set_agent_runtime("reviewer", AgentRuntime::Devin);
    let target = daemon.target();
    let mut ui = Harness::open("devin-agent", target, Some(daemon), Projects::of(["/w/a"]));
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Agents");
    ui.wait_until("the reviewer's lines", |window, _, _| {
        is_visible(window, "agent-def-reviewer/details-shown-1")
    });
    assert_eq!(
        ui.label("agent-def-reviewer/details-shown-1").as_deref(),
        Some("Prefers fake/large · Runs on Devin preview")
    );
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "agents");
}
