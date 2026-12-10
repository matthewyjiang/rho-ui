//! A Rho session that hands off to Claude Code from its model picker, as
//! rho 3.17 switches one in place (`fake_daemon/model_handoff.rs`): the
//! picker lists the other runtime's models, the seam the handoff leaves,
//! a switch picked mid-turn waiting for the turn, and a refused one.

use rho_ui_core::fake_daemon::{runtimes::CLAUDE_PROVIDER, NextHandoff, RuntimeMethods};
use rho_ui_core::{HandoffState, Runtime};

use super::*;

/// Claude Code's model `name`.
fn claude(name: &str) -> ModelRef {
    ModelRef::new(CLAUDE_PROVIDER, name)
}

/// Every handoff in `session`, oldest first, by its entry's index.
fn handoffs(session: &Session) -> Vec<(usize, HandoffState)> {
    let entries = session.entries().iter().enumerate();
    entries
        .filter_map(|(ix, entry)| match entry {
            Entry::Handoff(handoff) => Some((ix, handoff.state.clone())),
            _ => None,
        })
        .collect()
}

/// An element ID for the UI test helpers, which take `'static` ones.
fn id(text: String) -> &'static str {
    text.leak()
}

/// A Rho session with a reply to hand off, open, and its key.
fn replied_session(ui: &mut Harness) -> SessionKey {
    new_session_with(ui, "report");
    ui.wait_for_session("the reply", |session| session.state() == &RunState::Idle);
    active_key(ui)
}

/// Picks Claude Code's model `name` from the composer's model list, and
/// confirms the handoff.
fn pick_claude(ui: &mut Harness, name: &str) {
    ui.click("config-panel");
    let row = id(format!("model-claude-code/{name}"));
    ui.wait_until("Claude Code's models", |window, _, _| {
        is_usable(window, row)
    });
    ui.click(row);
    confirm_switch(ui);
}

/// Whether the composer's model button names `name`.
fn button_names(window: &Window, name: &str) -> bool {
    label_of(window, "config-panel").is_some_and(|label| label.starts_with(name))
}

/// A Rho session's picker lists Claude Code's models beside its own;
/// picking one hands the session off. While the summary is written the
/// session, and its model button, stay on Rho; once done the seam names
/// both sides, the session runs on Claude Code, and its picker offers no
/// way back to Rho, saying so.
#[test]
fn a_rho_session_hands_off_to_claude_code() {
    let mut ui = Harness::start("runtime-switch", Script::default());
    let key = replied_session(&mut ui);
    ui.click("config-panel");
    ui.wait_until("Claude Code's models beside rho's", |window, _, _| {
        is_usable(window, "model-claude-code/sonnet") && is_usable(window, "model-fake/large")
    });
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(&mut ui, "picker");
    ui.act(|window, cx| window.press("escape", cx));

    ui.fake().script_handoff(&key.id, NextHandoff::Holds);
    pick_claude(&mut ui, "sonnet");
    ui.wait_for_session("the handoff to run", |session| {
        matches!(handoffs(session)[..], [(_, HandoffState::Running)])
    });
    let (ix, _) = handoffs(&ui.session())[0];
    let notice = id(format!("handoff-{ix}"));
    ui.wait_until("the running notice", |window, _, _| {
        is_visible(window, notice) && button_names(window, "Small")
    });
    assert_eq!(
        ui.label(notice).as_deref(),
        Some("Handing off · Rho · Small → Claude Code · Sonnet")
    );
    assert_eq!(ui.fake().engine(key.id.as_str()), Some(Runtime::Rho));

    ui.fake().finish_handoff(&key.id);
    ui.wait_for_session("the session on Claude Code", |session| {
        session.engine().runtime() == Some(Runtime::ClaudeCode)
            && !session.is_replaying()
            && matches!(handoffs(session)[..], [(_, HandoffState::Done(_))])
            && session
                .options()
                .is_some_and(|options| options.model().current() == &claude("sonnet"))
    });
    let (ix, _) = handoffs(&ui.session())[0];
    let notice = id(format!("handoff-{ix}"));
    let summary = id(format!("handoff-{ix}-summary"));
    ui.wait_until("the seam, the button on Claude Code", |window, _, _| {
        is_visible(window, notice)
            && is_usable(window, summary)
            && button_names(window, "Claude Code · Sonnet")
            && is_visible(window, "title-runtime")
    });
    assert_eq!(
        ui.label(notice).as_deref(),
        Some("Handed off · Rho · Small → Claude Code · Sonnet · 247k → 54k tokens"),
        "each side named as the runtimes list it"
    );
    shots(&mut ui, "done");
    ui.click(summary);
    ui.wait_until("the summary", |window, _, _| {
        is_visible(window, id(format!("handoff-{ix}-summary-text")))
    });

    // Claude Code hands nothing back yet: rho's models aren't offered,
    // and its heading says it is for new sessions only.
    ui.click("config-panel");
    ui.wait_until("the open session's picker", |window, _, _| {
        is_visible(window, "model-runtime-rho") && is_visible(window, "model-claude-code/opus")
    });
    ui.act(|window, _| assert!(!is_visible(window, "model-fake/small")));
}

/// A switch picked while a turn runs waits for the turn: a chip beside
/// the model button names it, the button stays on the model in effect,
/// and the daemon hears nothing. A click on the chip clears it, as picking
/// the model in effect does, and nothing is handed off. One left in place
/// goes as the turn ends.
#[test]
fn a_switch_picked_mid_turn_waits_for_the_turn() {
    let mut ui = Harness::start("runtime-switch-held", Script::default());
    let key = replied_session(&mut ui);
    ui.send("flaky");
    ui.wait_for_session("the turn under way", |session| session.state().is_busy());

    pick_claude(&mut ui, "sonnet");
    ui.wait_until("the chip, the button on Small", |window, _, _| {
        is_usable(window, "config-queued") && button_names(window, "Small")
    });
    assert_eq!(
        ui.label("config-queued").as_deref(),
        Some("Cancel the switch to Claude Code · Sonnet")
    );
    shots(&mut ui, "held");
    ui.click("config-queued");
    ui.wait_until("the chip gone", |window, _, _| {
        !is_visible(window, "config-queued")
    });

    // Picking the model in effect clears it too.
    pick_claude(&mut ui, "opus");
    ui.wait_until("the chip", |window, _, _| {
        is_usable(window, "config-queued")
    });
    ui.click("config-panel");
    ui.wait_until("the session's own model", |window, _, _| {
        is_usable(window, "model-fake/small")
    });
    ui.click("model-fake/small");
    ui.wait_until("the chip gone", |window, _, _| {
        !is_visible(window, "config-queued")
    });

    // The turn ends with nothing held: the next prompt runs on Rho.
    ui.fake().finish_retry(&key.id);
    ui.wait_for_session("the turn's end", |session| {
        session.state() == &RunState::Idle
    });
    let entries = ui.session().entries().len();
    ui.send("report");
    ui.wait_for_session("the next reply", |session| {
        session.state() == &RunState::Idle
            && session.entries().len() > entries
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    assert!(handoffs(&ui.session()).is_empty(), "nothing handed off");
    assert_eq!(ui.fake().engine(key.id.as_str()), Some(Runtime::Rho));

    // A switch left in place goes once the turn ends.
    ui.send("flaky");
    ui.wait_for_session("the turn under way", |session| session.state().is_busy());
    pick_claude(&mut ui, "sonnet");
    ui.wait_until("the chip", |window, _, _| {
        is_usable(window, "config-queued")
    });
    ui.fake().finish_retry(&key.id);
    ui.wait_for_session("the session on Claude Code", |session| {
        session.engine().runtime() == Some(Runtime::ClaudeCode)
            && matches!(handoffs(session)[..], [(_, HandoffState::Done(_))])
    });
    ui.wait_until("the chip gone", |window, _, _| {
        !is_visible(window, "config-queued") && button_names(window, "Claude Code · Sonnet")
    });
}

/// A switch rho refuses before anything is handed off says why above the
/// composer, and the session stays on Rho.
#[test]
fn a_refused_switch_says_why() {
    let mut ui = Harness::start("runtime-switch-refused", Script::default());
    let key = replied_session(&mut ui);
    let why = "could not switch to Claude Code: wait for or stop the 1 session it started";
    ui.fake()
        .script_handoff(&key.id, NextHandoff::Refused(why.to_owned()));
    pick_claude(&mut ui, "sonnet");
    ui.wait_until("the refusal, the button on Small", |window, _, _| {
        is_visible(window, "session-error") && button_names(window, "Small")
    });
    let shown = ui.label("session-error").unwrap_or_default();
    assert!(shown.contains(why), "{shown}");
    assert!(handoffs(&ui.session()).is_empty(), "nothing handed off");
    assert_eq!(ui.fake().engine(key.id.as_str()), Some(Runtime::Rho));
    ui.shot("refused");
}

/// An open lead stays on rho's loop, whose lead agent runs there alone:
/// its picker offers no other runtime's models, though its engine could
/// switch, and their headings say why.
#[test]
fn an_open_lead_switches_to_no_other_runtime() {
    let mut ui = Harness::start("runtime-switch-lead", Script::default());
    ui.fake().set_agent("s1", rho_ui_core::LEAD_AGENT);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("the lead", |session| {
        session.agent() == Some(rho_ui_core::LEAD_AGENT) && !session.is_replaying()
    });
    ui.wait_until("the session settings, open to change", |window, _, _| {
        is_usable(window, "config-panel")
    });
    ui.click("config-panel");
    ui.wait_until("Claude Code's heading", |window, _, _| {
        is_visible(window, "model-runtime-claude-code") && is_visible(window, "model-fake/small")
    });
    ui.act(|window, _| assert!(!is_visible(window, "model-claude-code/sonnet")));
    assert_eq!(
        ui.label("model-runtime-claude-code").as_deref(),
        Some("Claude Code (Leads run on Rho)")
    );
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(&mut ui, "picker");
}

/// A daemon before rho 3.17 can't switch an open session's runtime: its
/// picker offers no other runtime's models, for new sessions only.
#[test]
fn a_daemon_before_switches_offers_no_other_runtime() {
    let script = Script {
        runtimes: RuntimeMethods::BeforeSwitch,
        ..Script::default()
    };
    let mut ui = Harness::start("runtime-switch-before", script);
    replied_session(&mut ui);
    ui.click("config-panel");
    ui.wait_until("Claude Code's heading", |window, _, _| {
        is_visible(window, "model-runtime-claude-code") && is_visible(window, "model-fake/small")
    });
    ui.act(|window, _| assert!(!is_visible(window, "model-claude-code/sonnet")));
    assert_eq!(
        ui.label("model-runtime-claude-code").as_deref(),
        Some("Claude Code (New sessions only)")
    );
}
