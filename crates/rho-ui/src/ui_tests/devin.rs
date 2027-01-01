//! Sessions on Devin, a preview runtime (rho 3.18): the picker, a draft
//! opened on it, the open and the switch rho refuses outside Bypass, going
//! on in Bypass from either refusal (`session_settings/bypass.rs`),
//! rho's words when its `devin` is signed out, and the name it goes by
//! (`fake_daemon/runtimes.rs`).

use rho_ui_core::agent_settings::SettingValue;
use rho_ui_core::fake_daemon::runtimes::{DEVIN_SIGNED_OUT, DEVIN_SIGNED_OUT_PROMPT};
use rho_ui_core::fake_daemon::NextHandoff;
use rho_ui_core::{AgentRuntime, Choices, HandoffState, PermissionMode, Runtime, Session};

use super::experimental::{offer, withdraw};
use super::*;

/// Why rho 3.20 refuses to open a Devin session while the config's mode is
/// Auto, the fake's, in its words.
const DEVIN_REFUSES_AUTO: &str = "could not open session: Devin can't run Auto; it takes \
    Bypass: devin agents run only in Bypass, not auto: Devin runs every tool on its own cloud \
    VM and asks no permission, so Rho cannot fence or approve its tool calls";

/// Devin's model `name`, as rho-ui names it.
fn devin(name: &str) -> ModelRef {
    ModelRef::new("devin", name)
}

/// Switches Devin on in Settings → Experimental, then opens the composer's
/// model list and searches it for Devin, whose section is under the list's
/// fold.
fn search_devin(ui: &mut Harness) {
    offer(ui, Runtime::Devin);
    ui.click("config-panel");
    ui.wait_until("the runtimes", |window, _, _| {
        is_visible(window, "model-runtime-claude-code")
    });
    ui.act(|window, cx| window.input("devin", cx));
    ui.wait_until("Devin's models", |window, _, _| {
        is_usable(window, "model-devin/devin-swe21-low")
    });
}

/// Whether `session` runs on `runtime` in `mode`.
fn runs(session: &Session, runtime: Runtime, mode: PermissionMode) -> bool {
    session.engine().runtime() == Some(runtime)
        && (session.options())
            .and_then(|options| options.permission_mode())
            .map(Choices::current)
            == Some(mode)
}

/// Waits for the draft's session, loaded on `runtime` in `mode`.
fn draft_runs(ui: &mut Harness, runtime: Runtime, mode: PermissionMode) {
    ui.wait_until(
        &format!("the draft on {runtime:?} in {mode:?}"),
        |_, cx, app| {
            app.draft().is_some_and(|draft| {
                (draft.read(cx).session())
                    .is_some_and(|session| !session.is_replaying() && runs(session, runtime, mode))
            })
        },
    );
}

/// Clicks the refusal's button, and `answer` in the question it asks.
fn answer_bypass(ui: &mut Harness, answer: &str) {
    ui.click("use-in-bypass");
    ui.wait_until("the question", |window, _, _| {
        window.try_find_by_label("Use Devin in Bypass?").is_some()
    });
    ui.settle();
    shots(ui, "question");
    click_label(ui, answer);
    ui.settle();
    ui.wait_until("the question gone", |window, _, _| {
        window.try_find_by_label("Use Devin in Bypass?").is_none()
    });
}

/// Picks a Devin model in the active session, agreeing to the handoff, and
/// waits for rho to refuse its mode.
fn refused_switch(ui: &mut Harness) {
    search_devin(ui);
    ui.click("model-devin/devin-swe21-low");
    confirm_switch(ui);
    ui.wait_until("the refusal", |window, _, _| {
        is_usable(window, "use-in-bypass")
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

    ui.wait_for_label("title-runtime", "Devin preview");
    let row = format!("session-local-{}", ui.session().id());
    let card = session_card::facts(&mut ui, &row);
    assert!(card.contains(&"Devin preview".to_owned()), "{card:?}");
    shots(&mut ui, "mark");
}

/// A draft moved to Devin while rho's mode is Auto, which Devin can't
/// open in, goes back to Rho with rho's words, so it can still start, not
/// stuck on a runtime that refuses it. The refusal offers Devin in Bypass:
/// Cancel leaves the draft in Auto, and a yes opens it on the model picked,
/// in Bypass, which a Rho model picked later keeps. The next new session
/// opens as the machine's rho does.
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
            draft.error() == Some(DEVIN_REFUSES_AUTO)
                && draft
                    .session()
                    .is_some_and(|session| session.engine().runtime() == Some(Runtime::Rho))
        }) && is_visible(window, "draft-error-notice")
    });
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(&mut ui, "back-on-rho");

    answer_bypass(&mut ui, "Cancel");
    draft_runs(&mut ui, Runtime::Rho, PermissionMode::Auto);
    assert_eq!(ui.fake().asked_mode(), None);

    answer_bypass(&mut ui, "Use in Bypass");
    draft_runs(&mut ui, Runtime::Devin, PermissionMode::Bypass);
    ui.wait_until("the model picked, the refusal gone", |window, _, _| {
        label_of(window, "config-panel").as_deref() == Some("Devin preview · SWE-2.1 Low (Preview)")
            && !is_visible(window, "draft-error-notice")
    });
    shots(&mut ui, "in-bypass");

    ui.click("config-panel");
    ui.wait_until("the model picker", |window, _, _| {
        is_visible(window, "model-runtime-devin")
    });
    ui.act(|window, cx| window.input("large", cx));
    ui.wait_until("a Rho model", |window, _, _| {
        is_usable(window, "model-fake/large")
    });
    ui.click("model-fake/large");
    draft_runs(&mut ui, Runtime::Rho, PermissionMode::Bypass);

    // Sent, so the next is another draft.
    ui.send("hello");
    ui.wait_for_session("the session", |session| !session.entries().is_empty());
    ui.open_draft();
    draft_runs(&mut ui, Runtime::Rho, PermissionMode::Auto);
}

/// A draft that Devin refuses even in Bypass goes back to Rho in the mode
/// it was in: the yes was to Devin in Bypass, not Rho.
#[test]
fn a_draft_devin_refuses_in_bypass_goes_back_to_its_mode() {
    let mut ui = Harness::start("devin-refused-twice", Script::default());
    ui.open_draft();
    search_devin(&mut ui);
    ui.click("model-devin/devin-swe21-low");
    ui.wait_until("the refusal", |window, _, _| {
        is_usable(window, "use-in-bypass")
    });
    let why = "could not open session: no Devin here";
    ui.fake().refuse_opens_on(Runtime::Devin, Some(why));
    answer_bypass(&mut ui, "Use in Bypass");
    ui.wait_until("the other refusal, with no way on", |window, cx, app| {
        (app.draft()).is_some_and(|draft| draft.read(cx).error() == Some(why))
            && !is_visible(window, "use-in-bypass")
    });
    draft_runs(&mut ui, Runtime::Rho, PermissionMode::Auto);
}

/// A draft moved to another project while Devin opens has no session to go
/// back to when Devin refuses it: the refusal still offers Bypass, and the
/// model picked survives another failed open.
#[test]
fn a_refused_draft_with_nothing_to_go_back_to_keeps_its_model() {
    let daemon = FakeDaemon::start(Script::default());
    let target = daemon.target();
    let projects = Projects::of(["/w/a", "/w/b"]);
    let mut ui = Harness::open("devin-refused-moved", target, Some(daemon), projects);
    ui.open_draft();
    pick_project(&mut ui, "project-local:/w/a");
    draft_runs(&mut ui, Runtime::Rho, PermissionMode::Auto);
    ui.fake().hold(Answers::NewSessions);
    search_devin(&mut ui);
    ui.click("model-devin/devin-swe21-low");
    pick_project(&mut ui, "project-local:/w/b");
    ui.fake().release(Answers::NewSessions);
    ui.wait_until("the refusal", |window, _, _| {
        is_usable(window, "use-in-bypass")
    });
    let why = "could not open session: no Devin here";
    ui.fake().refuse_opens_on(Runtime::Devin, Some(why));
    answer_bypass(&mut ui, "Use in Bypass");
    ui.wait_until("the other refusal", |_, cx, app| {
        (app.draft()).is_some_and(|draft| draft.read(cx).error() == Some(why))
    });
    ui.fake().refuse_opens_on(Runtime::Devin, None);
    ui.send("hello");
    ui.wait_for_session("the session, on the model picked", |session| {
        runs(session, Runtime::Devin, PermissionMode::Bypass)
            && (session.options())
                .is_some_and(|options| options.model().current() == &devin("devin-swe21-low"))
    });
}

/// A draft on Devin whose machine has since gone to Auto is refused as its
/// message starts a session in a new worktree. That refusal offers Bypass
/// too. If Devin then doesn't open, the draft says why, with no session on
/// it to go back to; once it does, the yes and the model picked last to the
/// session the message starts.
#[test]
fn a_refused_start_in_a_new_worktree_goes_on_in_bypass() {
    let dir = tempfile::tempdir().expect("a directory");
    let (main, _) = crate::repo::fake_worktree(dir.path());
    let daemon = FakeDaemon::start(Script::default());
    let opens_in = |daemon: &FakeDaemon, mode: &str| {
        let mode = SettingValue::Text(mode.to_owned());
        daemon.edit_agent_setting("behavior.permission_mode", mode);
    };
    opens_in(&daemon, "bypass");
    let target = daemon.target();
    let projects = Projects::of([main.clone()]);
    let mut ui = Harness::open("devin-refused-start", target, Some(daemon), projects);
    ui.open_draft();
    pick_project(&mut ui, format!("project-local:{}", main.display()).leak());
    draft_runs(&mut ui, Runtime::Rho, PermissionMode::Bypass);
    search_devin(&mut ui);
    ui.click("model-devin/devin-swe21-low");
    draft_runs(&mut ui, Runtime::Devin, PermissionMode::Bypass);
    ui.click("project-checkout");
    click_label(&mut ui, "New worktree");
    ui.wait_until("New worktree", in_checkout(&main, Checkout::NewWorktree));

    opens_in(ui.fake(), "auto");
    ui.send("hello");
    ui.wait_until("the refusal", |window, _, _| {
        is_usable(window, "use-in-bypass")
    });
    let why = "could not open session: no Devin here";
    ui.fake().refuse_opens_on(Runtime::Devin, Some(why));
    answer_bypass(&mut ui, "Use in Bypass");
    ui.wait_until("the other refusal", |_, cx, app| {
        (app.draft()).is_some_and(|draft| draft.read(cx).error() == Some(why))
    });
    ui.fake().refuse_opens_on(Runtime::Devin, None);
    ui.send(" again");
    ui.wait_for_session("the session, on the model picked", |session| {
        runs(session, Runtime::Devin, PermissionMode::Bypass)
            && (session.options())
                .is_some_and(|options| options.model().current() == &devin("devin-swe21-low"))
    });
    assert_eq!(ui.fake().worktrees(), 1);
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

/// The refusal offers Devin in Bypass. If the handoff then fails, the
/// session is back in its own mode on Rho; once one works, it runs on Devin
/// in Bypass.
#[test]
fn a_refused_switch_goes_on_in_bypass() {
    let mut ui = Harness::start("devin-switch-bypass", Script::default());
    replied(&mut ui);
    let key = active_key(&mut ui);
    refused_switch(&mut ui);
    let limited = NextHandoff::Fails("rate limited".to_owned());
    ui.fake().script_handoff(&key.id, limited);
    answer_bypass(&mut ui, "Use in Bypass");
    ui.wait_for_session("the failed handoff, in Auto again", |session| {
        let failed = session.entries().iter().any(|entry| {
            matches!(entry, Entry::Handoff(handoff)
                if matches!(handoff.state, HandoffState::Failed(_)))
        });
        failed && runs(session, Runtime::Rho, PermissionMode::Auto)
    });

    // Its Retry finds the session in Auto, so the refusal offers again.
    let failed = (ui.session().entries().iter())
        .position(|entry| matches!(entry, Entry::Handoff(_)))
        .expect("the failed handoff");
    ui.click(format!("handoff-{failed}-retry").leak());
    answer_bypass(&mut ui, "Use in Bypass");
    ui.wait_for_session("the session on Devin", |session| {
        !session.is_replaying() && runs(session, Runtime::Devin, PermissionMode::Bypass)
    });
}

/// While a turn runs, the yes waits for its end behind the switch's chip,
/// so the turn never runs in Bypass. The picker keeps Devin meanwhile, also
/// once it is switched off in Settings → Experimental.
#[test]
fn a_yes_to_bypass_waits_for_the_turn() {
    let mut ui = Harness::start("devin-switch-bypass-turn", Script::default());
    replied(&mut ui);
    let key = active_key(&mut ui);
    refused_switch(&mut ui);
    // A message of the user's own would take the refusal away.
    ui.fake().prompt_from_starter(key.id.as_str(), "flaky");
    ui.wait_for_session("the turn under way", |session| session.state().is_busy());
    answer_bypass(&mut ui, "Use in Bypass");
    ui.wait_until("the chip", |window, _, _| {
        is_usable(window, "config-queued")
    });
    ui.settle();
    assert!(runs(&ui.session(), Runtime::Rho, PermissionMode::Auto));
    withdraw(&mut ui, Runtime::Devin);
    ui.click("config-panel");
    ui.wait_until("Devin's section, on the waiting model", |window, _, _| {
        is_visible(window, "model-runtime-devin") && is_visible(window, "model-queued")
    });
    ui.act(|window, cx| window.press("escape", cx));
    ui.fake().finish_retry(&key.id);
    ui.wait_for_session("the session on Devin", |session| {
        !session.is_replaying() && runs(session, Runtime::Devin, PermissionMode::Bypass)
    });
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
    click_label(&mut ui, "Your agents");
    ui.wait_until("the reviewer", |window, _, _| {
        is_visible(window, "agent-def-reviewer/details-all")
    });
    ui.click("agent-def-reviewer/details-all");
    ui.wait_for_label("agent-def-reviewer/full-Runtime", "Runtime: Devin preview");
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "agents");
}

/// A session whose mode can't be put back after the switch failed says it
/// may still be in Bypass, though the transcript says why the handoff
/// failed.
#[test]
fn a_mode_that_cant_go_back_is_said() {
    let mut ui = Harness::start("devin-switch-bypass-stuck", Script::default());
    replied(&mut ui);
    let key = active_key(&mut ui);
    refused_switch(&mut ui);
    let limited = NextHandoff::Fails("rate limited".to_owned());
    ui.fake().script_handoff(&key.id, limited);
    ui.fake().refuse_mode(PermissionMode::Auto);
    answer_bypass(&mut ui, "Use in Bypass");
    ui.wait_until("what mode it may be in", |window, _, _| {
        label_of(window, "session-error")
            .is_some_and(|error| error.ends_with("The session may still be in Bypass."))
    });
    assert!(runs(&ui.session(), Runtime::Rho, PermissionMode::Bypass));
    shots(&mut ui, "stuck");
}
