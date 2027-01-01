//! Sessions on another runtime than rho's own loop: the composer's model
//! picker, grouped by runtime, which opens a new session on Claude Code or
//! Antigravity; what such a session greys out; and the one whose
//! conversation Claude Code couldn't restore (`fake_daemon/runtimes.rs`).

use std::path::Path;

use rho_ui_core::fake_daemon::{
    runtimes::{ANTIGRAVITY_UNAVAILABLE, LOST_PROMPT},
    Answers, Antigravity, RuntimeMethods, StartedRuntimes,
};
use rho_ui_core::Runtime;

use super::*;

/// Claude Code's model `name`, as rho-ui names it.
fn claude(name: &str) -> ModelRef {
    ModelRef::new("claude-code", name)
}

/// Antigravity's model `name`, as rho-ui names it.
fn agy(name: &str) -> ModelRef {
    ModelRef::new("antigravity", name)
}

/// The draft's session, once it is followed on `runtime` with `model`.
pub(super) fn wait_for_draft_on(ui: &mut Harness, runtime: Runtime, model: Option<&ModelRef>) {
    ui.wait_until("the draft's session on the runtime", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            draft.read(cx).session().is_some_and(|session| {
                !session.is_replaying()
                    && session.engine().runtime() == Some(runtime)
                    && model.is_none_or(|model| {
                        session
                            .options()
                            .is_some_and(|options| options.model().current() == model)
                    })
            })
        })
    });
}

/// Opens a new session's draft, and from its picker moves it to Claude
/// Code's model `name`, found by searching for it.
pub(super) fn draft_on_claude(ui: &mut Harness, name: &str) {
    ui.open_draft();
    ui.click("config-panel");
    ui.wait_until("the runtimes", |window, _, _| {
        is_visible(window, "model-runtime-claude-code")
    });
    ui.act(|window, cx| window.input(name, cx));
    ui.wait_until("the match", |window, _, _| {
        is_visible(window, format!("model-claude-code/{name}"))
            && !is_visible(window, "model-fake/small")
    });
    ui.act(|window, cx| window.press("enter", cx));
    wait_for_draft_on(ui, Runtime::ClaudeCode, Some(&claude(name)));
}

fn draft_with_pending_list(name: &'static str) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    ui.wait_for_daemon("the connection's list", |fake| fake.runtime_lists() == 1);
    ui.fake().hold(Answers::RuntimeLists);
    ui.open_draft();
    ui.wait_for_daemon("the draft's list", |fake| {
        fake.waiting(Answers::RuntimeLists) == 1
    });
    ui.fake()
        .install_claude_code(Path::new("/rho-ui-test/no-adapter"));
    assert_eq!(ui.fake().path_refreshes(), 0);
    ui
}

/// A full model refresh finishing before the draft's first runtime list
/// must not replace a queued picker open with a passive list.
#[test]
fn a_model_refresh_keeps_the_pending_picker_open() {
    let mut ui = draft_with_pending_list("runtime-picker-refresh");
    ui.click("config-panel");
    ui.act(|window, cx| window.input("no-such-model", cx));
    ui.wait_until("no match", |window, _, _| {
        is_usable(window, "model-refresh")
    });
    ui.click("model-refresh");
    ui.wait_until("refreshed", |window, _, _| {
        is_visible(window, "model-refresh-note")
    });
    ui.fake().release(Answers::RuntimeLists);
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.input("claude code", cx);
    });
    ui.wait_until("Claude Code gone", |window, _, _| {
        is_visible(window, "model-reason-claude-code")
    });
    assert_eq!(ui.fake().path_refreshes(), 1);
    assert_eq!(ui.fake().runtime_lists(), 3);
}

/// A picker opened while the runtimes are still being listed shows what is
/// so as it opens, not what that earlier list read: here Claude Code's
/// adapter went between the two. Only the open asks for a fresh PATH,
/// and the answer must not move the keyboard back to the active model.
#[test]
fn a_picker_opened_during_a_list_shows_what_changed_since() {
    let mut ui = draft_with_pending_list("runtime-picker-late-list");
    ui.click("config-panel");
    ui.wait_until("the known models", |window, _, _| {
        is_usable(window, "model-fake/large")
    });
    ui.act(|window, cx| window.press("down", cx));
    ui.fake().release(Answers::RuntimeLists);
    ui.wait_until("Claude Code gone", |window, _, _| {
        is_visible(window, "model-reason-claude-code")
    });
    ui.act(|window, cx| window.press("enter", cx));
    wait_for_draft_on(&mut ui, Runtime::Rho, Some(&ModelRef::new("fake", "large")));
    assert_eq!(ui.fake().path_refreshes(), 1);
}

/// Checks that the menu of message `prompt` has a Copy that works, and its
/// moves greyed out with why.
fn greys_out_moves(ui: &mut Harness, prompt: usize) {
    ui.wait_until("that it has no tree", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).transcript().refuses_moves())
    });
    history::open_menu(ui, &SharedString::from(format!("user-{prompt}")));
    shots(ui, "refused");
    ui.act(|window, cx| {
        let items = history::menu_items(window);
        let greyed: Vec<_> = items.iter().map(|(_, greyed)| *greyed).collect();
        assert_eq!(greyed, [false, true, true, true], "{items:?}");
        window.press("escape", cx);
    });
}

/// A new session's picker lists each runtime's models under its heading,
/// one this machine can't run greyed out with the daemon's reason; picking
/// one of Claude Code's reopens the draft's session there, with that model,
/// and the message sent from it runs there. That session greys out what
/// only rho's loop does: Edit on its messages, attaching; its picker folds
/// rho's models away and has no reasoning; another of Claude Code's models
/// switches it.
#[test]
fn a_claude_code_model_starts_a_claude_code_session() {
    let script = Script {
        antigravity: Antigravity::Missing,
        ..Script::default()
    };
    let mut ui = Harness::start("runtime-picker", script);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    ui.click("config-panel");
    ui.wait_until("every runtime", |window, _, _| {
        ["model-runtime-rho", "model-runtime-claude-code"]
            .into_iter()
            .all(|header| is_visible(window, header))
            && is_visible(window, "model-fake/small")
    });
    // The connection's, for its preview marks, the draft's, and at most
    // the panel's.
    assert!(ui.fake().runtime_lists() <= 3);
    // A second provider's models group under its name, as the machine's
    // setup lists it.
    ui.fake()
        .add_models("ollama", &[("qwen3-coder:30b", "qwen3-coder:30b")]);
    ui.wait_until("Ollama's models, named", |window, _, _| {
        label_of(window, "model-provider-ollama").as_deref() == Some("Ollama")
            && is_visible(window, "model-ollama/qwen3-coder:30b")
    });
    shoot_settled(&mut ui, "draft");
    ui.act(|window, cx| window.input("antigravity", cx));
    ui.wait_until("Antigravity's reason", |window, _, _| {
        is_visible(window, "model-reason-antigravity")
    });
    // The reason wraps, whole, over the rows it needs: more than one in
    // the narrowest window at the largest UI scale, which narrows the panel.
    scale_window(&mut ui, 175, (720., 480.));
    let mut rows = ui
        .label("model-reason-antigravity")
        .into_iter()
        .collect::<Vec<_>>();
    rows.extend((1..).map_while(|n| ui.label(format!("model-reason-antigravity-{n}"))));
    assert!(rows.len() > 1, "{rows:?}");
    assert_eq!(rows.join(" "), ANTIGRAVITY_UNAVAILABLE);
    scale_window(&mut ui, 100, (1200., 800.));
    ui.act(|window, _| assert!(!is_visible(window, "model-antigravity-default")));
    shoot_settled(&mut ui, "missing");

    // Searching keeps the headings over their matches.
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
        window.input("opus", cx);
    });
    ui.wait_until("the match", |window, _, _| {
        is_visible(window, "model-claude-code/opus") && !is_visible(window, "model-fake/small")
    });
    shoot_settled(&mut ui, "search");
    ui.act(|window, cx| window.press("enter", cx));
    wait_for_draft_on(&mut ui, Runtime::ClaudeCode, Some(&claude("opus")));
    assert_eq!(ui.fake().asked_runtime(), Some(Runtime::ClaudeCode));
    ui.wait_until("the panel closed", |window, _, _| {
        !is_visible(window, "model-runtime-claude-code")
    });
    shoot_settled(&mut ui, "picked");

    send_on(
        &mut ui,
        Runtime::ClaudeCode,
        "Plan the port of lex.rs to logos.",
    );
    let session = ui.session();
    assert_eq!(
        ui.fake().engine(session.id().as_str()),
        Some(Runtime::ClaudeCode)
    );
    let prompt = session
        .entries()
        .iter()
        .position(|entry| matches!(entry, Entry::User(_)))
        .expect("the prompt");
    greys_out_moves(&mut ui, prompt);
    ui.act(|window, _| {
        assert!(is_visible(window, "title-runtime"));
        assert!(!is_usable(window, "composer-attach"));
    });

    // The runtime is fixed: rho lists only its heading, for new sessions
    // only; Claude Code's models switch.
    ui.click("config-panel");
    ui.wait_until("the open session's picker", |window, _, _| {
        is_visible(window, "model-claude-code/sonnet") && is_visible(window, "model-runtime-rho")
    });
    // Claude Code sets its own reasoning and fast mode, and starts none of
    // rho's sessions: no band, no switch. A runtime that can't run here
    // still says why.
    ui.act(|window, _| {
        assert!(!is_visible(window, "model-fake/small"));
        assert!(is_visible(window, "model-reason-antigravity"));
        assert!(!is_visible(window, "config-reasoning-medium"));
        assert!(!is_visible(window, "config-fast_mode"));
        assert!(!is_visible(window, "config-scope-started"));
    });
    shoot_settled(&mut ui, "open");
    ui.click("model-claude-code/sonnet");
    let sonnet = claude("sonnet");
    ui.wait_for_session("Sonnet", |session| {
        session
            .options()
            .is_some_and(|options| options.model().current() == &sonnet)
    });
}

/// Sets rho's mode on the harness's machine to Plan, one Antigravity runs
/// in, so a session opens on it.
fn plan_mode(ui: &mut Harness) {
    ui.fake().edit_agent_setting(
        "behavior.permission_mode",
        rho_ui_core::agent_settings::SettingValue::Text("plan".to_owned()),
    );
}

/// Antigravity's models, as its last session offered them, list in a new
/// session's picker under its name; picking one, in Plan, reopens the
/// draft's session on Antigravity with that model. Its picker then lists agy's
/// models as its own, though the session offers only the one it runs, and
/// another of them switches it.
#[test]
fn an_antigravity_model_starts_an_antigravity_session() {
    let mut ui = Harness::start("runtime-antigravity", Script::default());
    plan_mode(&mut ui);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    ui.click("config-panel");
    ui.wait_until("the runtimes", |window, _, _| {
        is_visible(window, "model-runtime-claude-code")
    });
    // The runtime's name matches its whole section.
    ui.act(|window, cx| window.input("antigravity", cx));
    ui.wait_until("Antigravity's models", |window, _, _| {
        is_visible(window, "model-antigravity/gemini-4-flash")
            && !is_visible(window, "model-fake/small")
    });
    ui.act(|window, _| assert!(!is_visible(window, "model-reason-antigravity")));
    shoot_settled(&mut ui, "draft");

    ui.click("model-antigravity/gemini-4-flash");
    wait_for_draft_on(&mut ui, Runtime::Antigravity, Some(&agy("gemini-4-flash")));
    assert_eq!(ui.fake().asked_runtime(), Some(Runtime::Antigravity));
    // The button names the model as the list does, without the reasoning
    // agy sets itself.
    ui.wait_for_label("config-panel", "Antigravity · Gemini 4 Flash");

    ui.click("config-panel");
    ui.wait_until("agy's models as the session's own", |window, _, _| {
        is_visible(window, "model-antigravity/claude-sonnet-5")
    });
    shoot_settled(&mut ui, "open");
    ui.click("model-antigravity/claude-sonnet-5");
    wait_for_draft_on(&mut ui, Runtime::Antigravity, Some(&agy("claude-sonnet-5")));
}

/// Before any Antigravity session has run, the picker offers Antigravity's
/// default alone; once a turn runs and records agy's models, reopening the
/// picker on that same session lists them without switching sessions.
#[test]
fn antigravity_models_appear_after_its_first_turn() {
    let script = Script {
        antigravity: Antigravity::Unlisted,
        ..Script::default()
    };
    let mut ui = Harness::start("runtime-antigravity-first-turn", script);
    plan_mode(&mut ui);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    ui.click("config-panel");
    ui.wait_until("the runtimes", |window, _, _| {
        is_visible(window, "model-runtime-claude-code")
    });
    ui.act(|window, cx| window.input("antigravity", cx));
    ui.wait_until("default alone", |window, _, _| {
        is_visible(window, "model-antigravity-default")
            && !is_visible(window, "model-antigravity/gemini-4-flash")
    });

    ui.click("model-antigravity-default");
    wait_for_draft_on(&mut ui, Runtime::Antigravity, Some(&agy("default")));

    // Running a turn lets the daemon record agy's models; this same
    // session's picker then lists them.
    send_on(&mut ui, Runtime::Antigravity, "Hello");
    ui.click("config-panel");
    ui.wait_until("Antigravity's models after the turn", |window, _, _| {
        is_visible(window, "model-antigravity/gemini-4-flash")
            && is_visible(window, "model-antigravity/claude-sonnet-5")
    });
    shoot_settled(&mut ui, "listed");

    ui.click("model-antigravity/gemini-4-flash");
    let flash = agy("gemini-4-flash");
    ui.wait_for_session("Gemini 4 Flash", |session| {
        session
            .options()
            .is_some_and(|options| options.model().current() == &flash)
    });

    // Surfaces the runtime can't serve aren't offered in the panel or the
    // ⋯ menu.
    ui.toggle_panel_key();
    ui.wait_until("the panel's surface list", |window, _, _| {
        is_visible(window, "open-surface-files")
    });
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "open-surface-side-chat"),
            "Side chat should be hidden"
        );
    });
    ui.shot("panel");
    ui.click("session-menu");
    ui.wait_until("the ⋯ menu", |window, _, _| {
        !menu_labels(window).is_empty()
    });
    ui.act(|window, _| {
        let labels = menu_labels(window);
        for hidden in ["Hooks", "History"] {
            assert!(
                !labels.contains(&hidden.to_owned()),
                "{hidden} should be hidden"
            );
        }
    });
    ui.act(|window, cx| window.press("escape", cx));
}

/// A Claude Code session whose own copy of the conversation is gone takes
/// no more turns: it says so, and Start fresh opens a new draft on Claude
/// Code in the same project.
#[test]
fn a_lost_conversation_starts_fresh_on_the_same_runtime() {
    let mut ui = Harness::start("runtime-lost", Script::default());
    draft_on_claude(&mut ui, "default");
    ui.send(LOST_PROMPT);
    ui.wait_for_session("the lost conversation", |session| {
        matches!(session.state(), RunState::NotRestored(_))
    });
    ui.wait_until("the card, the composer off", |window, _, _| {
        is_visible(window, "not-restored") && !is_usable(window, "composer-send")
    });
    ui.act(|window, _| assert!(!is_visible(window, "turn-error")));
    ui.shot("lost");

    let lost = ui.session().id().clone();
    let row = format!("session-local-{lost}");
    assert!(ui
        .label(SharedString::from(row.clone()))
        .is_some_and(|row| row.contains("Can't restore")));
    let facts = session_card::facts(&mut ui, &row);
    assert_eq!(
        facts.first().map(String::as_str),
        Some("Can't restore: its runtime lost the conversation")
    );
    ui.click("start-fresh");
    wait_for_draft_on(&mut ui, Runtime::ClaudeCode, None);
    assert_eq!(ui.fake().asked_runtime(), Some(Runtime::ClaudeCode));
    ui.wait_until("a new draft", |_, cx, app| {
        app.draft()
            .and_then(|draft| draft.read(cx).session().map(|session| session.id().clone()))
            .is_some_and(|id| id != lost)
    });
}

/// A daemon from before runtimes lists none: the picker is rho's models
/// alone, as it was, and a session opens without naming a runtime.
#[test]
fn an_older_daemon_lists_rho_models_alone() {
    let script = Script {
        runtimes: RuntimeMethods::Absent,
        ..Script::default()
    };
    let mut ui = Harness::start("runtime-absent", script);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    ui.click("config-panel");
    ui.wait_until("rho's models", |window, _, _| {
        is_visible(window, "model-fake/small")
    });
    ui.act(|window, _| assert!(!is_visible(window, "model-runtime-rho")));
    assert_eq!(ui.fake().asked_runtime(), None);
}

/// A draft moved to another machine opens there on rho's own loop: the
/// runtime picked may not run there, and a rho from before runtimes would
/// ignore it and run its own loop under the picked runtime's name.
#[test]
fn a_draft_moved_to_another_machine_opens_on_rho() {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script {
        runtimes: RuntimeMethods::Absent,
        ..Script::default()
    });
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("box")];
    let mut ui = Harness::open_with(
        "runtime-moved",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("box".to_owned(), remote_socket)],
            ..Machines::default()
        },
    );
    draft_on_claude(&mut ui, "opus");
    // With no project, the draft moves to any machine.
    ui.click("draft-no-project");
    ui.click("project-machine");
    click_menu_item(&mut ui, "box");
    ui.wait_until("the draft on the box, on rho", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            let draft = draft.read(cx);
            draft.cwd().machine == MachineId::remote("box")
                && draft.runtime() == Runtime::Rho
                && draft
                    .session()
                    .is_some_and(|session| !session.is_replaying())
        })
    });
    assert_eq!(remote.asked_runtime(), None, "no runtime goes to the box");
    // The box's daemon lasts the test.
    drop(remote);
}

/// Opens "old"'s settings panel on the sessions it starts, once the
/// daemon has listed its runtimes: the session's own list folds the others.
pub(super) fn open_started_tab(ui: &mut Harness) {
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_until("the session settings, open to change", |window, _, _| {
        is_usable(window, "config-panel")
    });
    ui.click("config-panel");
    ui.wait_until("the switch, the runtimes listed", |window, _, _| {
        is_visible(window, "config-scope-started")
            && is_visible(window, "model-runtime-claude-code")
    });
    ui.click("config-scope-started");
}

/// The sessions a session starts can run on another runtime: the started
/// tab lists every runtime's models, and a pick sends the runtime and model
/// together. A saved runtime this machine can't run says why, as each
/// start would fail; the runtime itself is greyed out. Default puts them
/// back on rho's loop.
#[test]
fn the_sessions_a_session_starts_can_run_on_another_runtime() {
    let script = Script {
        antigravity: Antigravity::Missing,
        ..Script::default()
    };
    let mut ui = Harness::start("started-runtimes", script);
    let old = SessionId::from("old");
    ui.fake().save_started_runtime(&old, Runtime::Antigravity);
    let started = |session: &Session| session.started_session_defaults().cloned();
    open_started_tab(&mut ui);
    ui.wait_until("the saved runtime, and why it can't run", |window, _, _| {
        is_visible(window, "config-started-unavailable")
            && is_visible(window, "model-claude-code/sonnet")
    });
    shoot_settled(&mut ui, "unavailable");

    ui.click("model-claude-code/sonnet");
    let sonnet = StartedSessionDefaults::new(StartedMode::Default, Some(claude("sonnet")))
        .on(Runtime::ClaudeCode);
    ui.wait_for_session("Sonnet on Claude Code", |session| {
        started(session).as_ref() == Some(&sonnet)
    });
    ui.wait_until("the warning gone", |window, _, _| {
        !is_visible(window, "config-started-unavailable")
    });
    shoot_settled(&mut ui, "chosen");

    // Antigravity can't run here: its models aren't offered.
    ui.act(|window, cx| window.input("antigravity", cx));
    ui.wait_until("Antigravity's reason", |window, _, _| {
        is_visible(window, "model-reason-antigravity")
    });
    ui.act(|window, _| assert!(!is_visible(window, "model-antigravity-default")));

    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
    });
    ui.click("model-started-default");
    ui.wait_for_session("back on rho's loop", |session| {
        started(session) == Some(StartedSessionDefaults::default())
    });
}

/// A daemon that can't start sessions on another runtime offers only rho's
/// models for them.
#[test]
fn an_older_daemon_starts_sessions_on_rhos_loop_alone() {
    let script = Script {
        started_runtimes: StartedRuntimes::RhoOnly,
        ..Script::default()
    };
    let mut ui = Harness::start("started-rho-only", script);
    open_started_tab(&mut ui);
    ui.wait_until("rho's models", |window, _, _| {
        is_visible(window, "model-fake/large")
    });
    ui.act(|window, _| {
        assert!(!is_visible(window, "model-runtime-claude-code"));
        assert!(!is_visible(window, "model-runtime-antigravity"));
    });
}

/// Where a lead runs on rho's own loop alone, on an older daemon or as the
/// user's own `lead` does, its own list is rho's models; the sessions it
/// starts can still run on another runtime.
#[test]
fn a_leads_draft_offers_other_runtimes_for_the_sessions_it_starts() {
    lead_on_rho_alone(FakeDaemon::start(Script::default()));
    let own_lead = FakeDaemon::start(Script {
        runtimes: RuntimeMethods::ClaudeDelegates,
        ..Script::default()
    });
    own_lead.keep_leads_on_rho();
    lead_on_rho_alone(own_lead);
}

fn lead_on_rho_alone(daemon: FakeDaemon) {
    let rho_home = tempfile::tempdir().expect("a rho home");
    let machines = Machines {
        rho_home: Some(rho_home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("lead-runtimes", daemon.target(), Some(daemon), machines);
    ui.wait_until("the sidebar", |window, _, _| is_visible(window, "new"));
    ui.choose_new("Lead");
    ui.wait_until("the lead's draft", |_, cx, app| {
        app.draft()
            .is_some_and(|draft| draft.read(cx).session_key().is_some())
    });
    ui.click("config-panel");
    ui.wait_until("the switch", |window, _, _| {
        is_visible(window, "config-scope-started")
    });
    ui.click("config-scope-started");
    ui.wait_until("the child session models", |window, _, _| {
        is_visible(window, "model-runtime-rho")
    });
    ui.click("model-runtime-rho");
    ui.wait_until("Claude Code for the sessions it starts", |window, _, _| {
        is_visible(window, "model-runtime-claude-code")
    });
    ui.click("model-runtime-rho");
    ui.click("config-scope-own");
    ui.wait_until("rho's models alone for the lead", |window, _, _| {
        is_visible(window, "model-fake/small") && !is_visible(window, "model-runtime-claude-code")
    });
}

/// The first message of each session [`a_session_shows_its_runtimes_mark`]
/// opens, its title: long enough that a narrow title bar cuts it.
const LONG_PROMPT: &str = "Port the lexer and the parser from lex.rs to logos, keeping every token";

/// Sends `prompt` from the draft, and waits for the session it opened to
/// take it on `runtime`, allowing the command its turn runs. Returns the
/// session's sidebar row.
fn send_on(ui: &mut Harness, runtime: Runtime, prompt: &str) -> SharedString {
    ui.send(prompt);
    ui.click("approval-allow-once");
    ui.wait_for_session("the reply", |session| {
        session.engine().runtime() == Some(runtime)
            && !session.state().is_busy()
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    format!("session-local-{}", ui.session().id()).into()
}

/// A session on Claude Code or Antigravity shows the runtime's mark after
/// its title in the title bar, and the card of its sidebar row names it;
/// one on rho's own loop shows none. In a narrow title bar, the title gives way before the mark.
#[test]
fn a_session_shows_its_runtimes_mark() {
    let mut ui = Harness::start("runtime-mark", Script::default());
    plan_mode(&mut ui);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    draft_on_claude(&mut ui, "sonnet");
    let claude_row = send_on(&mut ui, Runtime::ClaudeCode, LONG_PROMPT);
    ui.wait_for_label("title-runtime", "Claude Code");
    let card = session_card::facts(&mut ui, &claude_row);
    assert!(card.contains(&"Claude Code".to_owned()), "{card:?}");
    ui.act(|window, cx| window.hover("title-runtime", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("claude");

    ui.open_draft();
    ui.click("config-panel");
    ui.wait_until("the runtimes", |window, _, _| {
        is_visible(window, "model-runtime-claude-code")
    });
    ui.act(|window, cx| window.input("antigravity", cx));
    ui.wait_until("Antigravity's models", |window, _, _| {
        is_visible(window, "model-antigravity/gemini-4-flash")
    });
    ui.click("model-antigravity/gemini-4-flash");
    wait_for_draft_on(&mut ui, Runtime::Antigravity, Some(&agy("gemini-4-flash")));
    let agy_row = send_on(&mut ui, Runtime::Antigravity, LONG_PROMPT);
    ui.wait_for_label("title-runtime", "Antigravity");
    let card = session_card::facts(&mut ui, &agy_row);
    assert!(card.contains(&"Antigravity".to_owned()), "{card:?}");
    ui.shot("antigravity");

    scale_window(&mut ui, 100, (720., 600.));
    ui.shot("narrow");
    ui.act(|window, _| {
        let bar = window.find("title-bar").bounds();
        let title = window.find("title-text").bounds();
        let mark = window.find("title-runtime").bounds();
        assert!(title.right() <= mark.left(), "{title:?} before {mark:?}");
        assert!(mark.right() <= bar.right(), "{mark:?} in {bar:?}");
    });
    scale_window(&mut ui, 100, (1200., 800.));

    ui.click("session-local-s1");
    ui.wait_for_session("the session on rho's loop", |session| {
        session.id().as_str() == "s1" && session.engine().runtime() == Some(Runtime::Rho)
    });
    ui.act(|window, _| {
        assert!(is_visible(window, "title-text"));
        assert!(!is_visible(window, "title-runtime"));
    });
}

/// A second edit must use the first write's revision without losing the
/// other choice, even when resetting the model to the program's default.
#[test]
fn runtime_defaults_edit_one_choice_and_keep_the_others() {
    use rho_ui_core::ConfigTable;
    use serde_json::json;
    let mut ui = Harness::start("runtime-defaults", Script::default());
    super::experimental::offer(&mut ui, Runtime::Devin);
    let table = ConfigTable::RuntimeDefaults;
    let model = json!({"provider":"devin","model":"devin-swe21-low"});
    ui.fake()
        .edit_config_table(table, "devin", Some(json!({"model":model})));
    scale_window(&mut ui, 100, (1200., 1400.));
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Runtimes");
    ui.wait_until("Devin available", |window, _, _| {
        is_visible(window, "runtime-open-devin")
    });
    ui.click("runtime-open-devin");
    ui.wait_until("Devin's platform", |window, _, _| {
        is_visible(window, "runtime-default-option-platform")
    });
    ui.click("runtime-default-option-platform");
    ui.settle();
    click_label(&mut ui, "macos");
    ui.wait_for_daemon("the platform saved with the model", |fake| {
        fake.config_table_entry(table, "devin")
            == Some(json!({"model":model,"options":{"platform":"macos"}}))
    });
    ui.wait_until("the saved platform", |window, _, _| {
        is_visible(window, "runtime-default-model")
    });
    ui.click("runtime-default-model");
    ui.settle();
    click_label(&mut ui, "Default · devin-2-5");
    ui.wait_for_daemon("only the platform remains", |fake| {
        fake.config_table_entry(table, "devin") == Some(json!({"options":{"platform":"macos"}}))
    });
}
