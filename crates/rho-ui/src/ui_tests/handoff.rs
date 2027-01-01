//! The notice a model switch's handoff leaves in the transcript
//! (`transcript/handoff.rs`): running, done with its summary behind a
//! disclosure, failed with Retry, and the permission mode it changed.

use gpui_kit::test::TestWindowExt as _;
use rho_ui_core::{
    fake_daemon::{NextHandoff, Script},
    Entry, HandoffState, ModelRef, PermissionMode, RunState, Session,
};

use super::{active_key, confirm_switch, is_usable, is_visible, label_of, replied, Harness};

/// The index and state of every handoff in `session`, oldest first.
pub(super) fn handoffs(session: &Session) -> Vec<(usize, HandoffState)> {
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

/// Whether `session` runs on fake model `model`.
pub(super) fn runs_on(session: &Session, model: &str) -> bool {
    session
        .options()
        .is_some_and(|options| options.model().current() == &ModelRef::new("fake", model))
}

/// Switches the active session, which has a reply, to fake model `model`
/// from the composer's model list.
pub(super) fn pick(ui: &mut Harness, model: &'static str) {
    ui.click("config-panel");
    ui.click(id(format!("model-fake/{model}")));
    confirm_switch(ui);
}

/// Find opens the shut summary `summary_text` for a match in it.
fn find_opens(ui: &mut Harness, summary_text: &'static str) {
    ui.wait_until("the summary shut", |window, _, _| {
        !is_visible(window, summary_text)
    });
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.wait_until("the find bar", |window, _, _| {
        is_visible(window, "find-bar")
    });
    ui.act(|window, cx| window.input("Exact next step", cx));
    ui.wait_until("the match in the summary", |window, _, _| {
        is_visible(window, summary_text)
    });
    ui.act(|window, cx| window.press("escape", cx));
}

/// Stop cancels a switch while its summary is written, though no turn runs:
/// the session keeps its model, and nothing says the switch failed, as the
/// user stopped it. A draft sent meanwhile can be taken back.
/// The next switch goes ahead.
#[test]
fn stop_cancels_a_model_switch() {
    let mut ui = Harness::start("handoff-stop", Script::default());
    replied(&mut ui);
    let key = active_key(&mut ui);
    ui.fake().hand_off_model_changes(&key.id);

    ui.fake().script_handoff(&key.id, NextHandoff::Holds);
    pick(&mut ui, "large");
    ui.wait_until("Stop while the summary is written", |window, _, _| {
        is_usable(window, "composer-stop")
    });
    ui.cx.update(|cx| cx.set_global(crate::keys::AsPage));
    ui.type_in("and then the tests");
    assert_eq!(ui.composer_text(), "and then the tests");
    ui.wait_for_label("composer-queue", "Send when done");
    ui.shot("queue");
    super::narrow_window::finger(&mut ui, "composer-queue", super::narrow_window::TAP);
    assert_eq!(ui.composer_text(), "");
    ui.click("composer-stop");
    assert_eq!(ui.composer_text(), "and then the tests");
    assert!(matches!(
        handoffs(&ui.session())[..],
        [(_, HandoffState::Running)]
    ));
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_for_session("the handoff to go", |session| handoffs(session).is_empty());
    ui.wait_until("Send again, on the old model", |window, _, _| {
        !is_visible(window, "composer-stop")
            && label_of(window, "config-panel").is_some_and(|label| label.starts_with("Small"))
    });
    ui.act(|window, _| assert!(!is_visible(window, "session-error")));
    assert_eq!(ui.composer_text(), "and then the tests");
    ui.shot("stopped");

    pick(&mut ui, "large");
    ui.wait_for_session("the next switch", |session| {
        matches!(handoffs(session)[..], [(_, HandoffState::Done(_))]) && runs_on(session, "large")
    });
}

/// A model switch hands off: the notice spins while the summary is
/// written and the session stays on its model; once done it names the
/// move and the context's size, and opens to the summary, as a match of
/// Find in it does. One that fails says why in the transcript alone,
/// keeping the model, and its Retry hands off again; only the latest
/// failure offers it. A switch refused before its handoff began says why
/// above the composer.
#[test]
fn a_model_switch_leaves_a_handoff_notice() {
    let mut ui = Harness::start("handoff", Script::default());
    replied(&mut ui);
    let key = active_key(&mut ui);
    ui.fake().hand_off_model_changes(&key.id);

    ui.fake().script_handoff(&key.id, NextHandoff::Holds);
    pick(&mut ui, "large");
    ui.wait_for_session("the handoff to run", |session| {
        matches!(handoffs(session)[..], [(_, HandoffState::Running)])
    });
    let (first, _) = handoffs(&ui.session())[0];
    let notice = id(format!("handoff-{first}"));
    // The machine's list signs in to `fake` as OpenAI, so its models take
    // OpenAI's mark, as on the model button.
    ui.wait_until("the running notice, both sides marked", |window, _, _| {
        is_visible(window, notice)
            && is_visible(window, "handoff-mark-2-openai")
            && is_visible(window, "handoff-mark-4-openai")
    });
    assert_eq!(
        ui.label(notice).as_deref(),
        Some("Handing off · Small → Large")
    );
    assert!(
        runs_on(&ui.session(), "small"),
        "the model waits for the summary"
    );
    ui.shot("running");

    ui.fake().finish_handoff(&key.id);
    ui.wait_for_session("the handoff to finish", |session| {
        matches!(handoffs(session)[..], [(_, HandoffState::Done(_))]) && runs_on(session, "large")
    });
    let summary = id(format!("handoff-{first}-summary"));
    let summary_text = id(format!("handoff-{first}-summary-text"));
    ui.wait_until("the summary disclosure", |window, _, _| {
        is_usable(window, summary)
    });
    assert_eq!(
        ui.label(notice).as_deref(),
        Some("Handed off · Small → Large · 247k → 54k tokens")
    );
    ui.act(|window, _| {
        assert!(!is_visible(window, summary_text), "the summary starts shut");
    });
    ui.shot("done");
    ui.click(summary);
    ui.wait_until("the summary", |window, _, _| {
        is_visible(window, summary_text)
    });
    ui.shot("summary");
    ui.click(summary);
    find_opens(&mut ui, summary_text);

    // Only a reply since the last handoff makes a switch hand off again.
    ui.send("report");
    ui.wait_for_session("a reply on Large", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
            && session.entries().len() > first + 1
    });
    ui.fake()
        .script_handoff(&key.id, NextHandoff::Fails("rate limited".to_owned()));
    pick(&mut ui, "huge");
    ui.wait_for_session("the handoff to fail", |session| {
        matches!(handoffs(session).get(1), Some((_, HandoffState::Failed(_))))
    });
    let (failed, _) = handoffs(&ui.session())[1];
    let notice = id(format!("handoff-{failed}"));
    let retry = id(format!("handoff-{failed}-retry"));
    // The composer shows the model it keeps once the refusal is in, and
    // the notice says why, with no alert above the composer too.
    ui.wait_until("Retry, and the refusal", |window, _, _| {
        is_usable(window, retry)
            && label_of(window, "config-panel").is_some_and(|label| label.starts_with("Large"))
            && !is_visible(window, "session-error")
    });
    assert_eq!(
        ui.label(notice).as_deref(),
        Some("Couldn't hand off to Huge: rate limited · still on Large")
    );
    assert!(
        runs_on(&ui.session(), "large"),
        "a failed handoff keeps the model"
    );
    ui.shot("failed");

    // A switch refused before any handoff began shows its refusal: the
    // failure on screen is another's.
    let unsaved = "could not switch the model: the last compaction isn't saved";
    ui.fake()
        .script_handoff(&key.id, NextHandoff::Refused(unsaved.to_owned()));
    ui.click(retry);
    ui.wait_until("the refusal", |window, _, _| {
        is_visible(window, "session-error")
    });
    assert_eq!(handoffs(&ui.session()).len(), 2, "no handoff began");
    ui.shot("refused");

    ui.click(retry);
    ui.wait_for_session("the retried handoff", |session| {
        matches!(handoffs(session).get(2), Some((_, HandoffState::Done(_))))
            && runs_on(session, "huge")
    });
    ui.wait_until("Retry gone from the older failure", |window, _, _| {
        is_visible(window, notice) && !is_visible(window, retry)
    });
    assert_eq!(
        ui.label(notice).as_deref(),
        Some("Couldn't hand off to Huge: rate limited · still on Large"),
        "an older failure names the model it kept then"
    );
}

/// A handoff that moved the permission mode to a stricter one says so
/// under the rule, from and to, and the session runs in the new mode.
#[test]
fn a_handoff_names_the_mode_it_moved_to() {
    let mut ui = Harness::start("handoff-mode", Script::default());
    replied(&mut ui);
    let key = active_key(&mut ui);
    let was = ui
        .session()
        .options()
        .and_then(|options| options.permission_mode().map(rho_ui_core::Choices::current))
        .expect("the session has a mode");
    ui.fake().hand_off_model_changes(&key.id);
    ui.fake()
        .script_handoff(&key.id, NextHandoff::MovesMode(PermissionMode::Plan));
    pick(&mut ui, "large");
    ui.wait_for_session("the handoff to finish", |session| {
        matches!(handoffs(session)[..], [(_, HandoffState::Done(_))])
            && session
                .options()
                .and_then(|options| options.permission_mode())
                .is_some_and(|modes| modes.current() == PermissionMode::Plan)
    });
    let (ix, _) = handoffs(&ui.session())[0];
    let mode = id(format!("handoff-{ix}-mode"));
    ui.wait_until("the mode line", |window, _, _| is_visible(window, mode));
    assert_eq!(
        ui.label(mode).as_deref(),
        Some(format!("{} → Plan", was.label()).as_str())
    );
    ui.shot("mode");
}

/// `/handoff` is in the slash menu, as `/compact` is: it starts the
/// session over from a summary on the model it runs on, a notice naming
/// that one model, and its reply, which says so again, stays out.
#[test]
fn handoff_starts_over_on_the_same_model() {
    let mut ui = Harness::start("handoff-command", Script::default());
    replied(&mut ui);
    ui.type_in("/hand");
    ui.wait_until("the command", |window, _, _| {
        is_visible(window, "completion-handoff")
    });
    ui.type_in("off");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_session("the handoff, the turn's end", |session| {
        session.state() == &RunState::Idle
            && matches!(handoffs(session)[..], [(_, HandoffState::Done(_))])
    });
    let session = ui.session();
    let (ix, _) = handoffs(&session)[0];
    assert!(
        !session.entries()[ix..]
            .iter()
            .any(|entry| matches!(entry, Entry::Agent(_))),
        "the reply stays out"
    );
    let notice = id(format!("handoff-{ix}"));
    ui.wait_until("the notice", |window, _, _| is_visible(window, notice));
    assert_eq!(
        ui.label(notice).as_deref(),
        Some("Handed off · Small · 247k → 54k tokens")
    );
    ui.shot("notice");
}
