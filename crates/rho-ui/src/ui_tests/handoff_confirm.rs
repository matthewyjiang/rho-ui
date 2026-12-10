//! The confirm before a model switch that hands the conversation off
//! (`SessionSettings::switch`, as `Session::switch_to` decides): Cancel
//! leaves the session as it was, Switch hands off, a pick made mid-turn
//! asks at once and then waits behind its chip, and a change that hands
//! nothing off goes without asking.

use rho_ui_core::{HandoffState, Runtime};

use super::*;

/// Every handoff's state in `session`, oldest first.
fn handoffs(session: &Session) -> Vec<HandoffState> {
    session
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            Entry::Handoff(handoff) => Some(handoff.state.clone()),
            _ => None,
        })
        .collect()
}

/// Whether `session` runs on `provider`'s model `name`.
fn runs_on(session: &Session, provider: &str, name: &str) -> bool {
    session
        .options()
        .is_some_and(|options| options.model().current() == &ModelRef::new(provider, name))
}

/// Picks the composer model list's row `row`.
fn pick(ui: &mut Harness, row: &'static str) {
    ui.click("config-panel");
    ui.wait_until(&format!("the row {row}"), |window, _, _| {
        is_usable(window, row)
    });
    ui.click(row);
}

/// Waits for the confirm titled `title`, past its fade, and saves it in
/// both themes as `step`, which shows its description: Kit's dialog
/// labels only its title.
fn asked(ui: &mut Harness, step: &str, title: &'static str) {
    ui.wait_until(&format!("the confirm {title:?}"), |window, _, _| {
        window.try_find_by_label("Switch").is_some() && window.try_find_by_label(title).is_some()
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(ui, step);
}

/// Lets the app run a while, as long as a switch sent would take to show.
fn idle(ui: &mut Harness) {
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.settle();
}

/// Whether no confirm is open.
fn not_asking(window: &Window) -> bool {
    window.try_find_by_label("Switch").is_none()
}

/// Waits out the confirm's fade as it closes.
fn closed(ui: &mut Harness) {
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the confirm gone", |window, _, _| not_asking(window));
}

/// A session with a reply asks before a switch to another model or to
/// Claude Code. Cancel, by button or Escape, sends the daemon nothing:
/// no handoff, the session on its model. A reasoning change asks nothing.
/// Switch hands off.
#[test]
fn a_switch_that_hands_off_asks_first() {
    let mut ui = Harness::start("handoff-confirm", Script::default());
    replied(&mut ui);
    let key = active_key(&mut ui);
    ui.fake().hand_off_model_changes(&key.id);
    // A change sent waits here, unanswered, where the test can count it.
    ui.fake().hold(Answers::Configures);

    pick(&mut ui, "model-fake/large");
    asked(&mut ui, "model", "Switch to Large?");
    click_label(&mut ui, "Cancel");
    closed(&mut ui);
    idle(&mut ui);
    assert_eq!(
        ui.fake().waiting(Answers::Configures),
        0,
        "Cancel sends nothing"
    );
    assert_eq!(ui.label("config-panel").as_deref(), Some("Small · Medium"));
    let session = ui.session();
    assert!(handoffs(&session).is_empty(), "{:?}", session.entries());
    assert!(runs_on(&session, "fake", "small"));

    pick(&mut ui, "model-claude-code/sonnet");
    asked(&mut ui, "runtime", "Switch to Claude Code · Sonnet?");
    ui.act(|window, cx| window.press("escape", cx));
    closed(&mut ui);
    idle(&mut ui);
    assert_eq!(
        ui.fake().waiting(Answers::Configures),
        0,
        "Escape sends nothing"
    );
    assert_eq!(
        handoffs(&ui.session()),
        Vec::<HandoffState>::new(),
        "Escape sends nothing"
    );
    assert_eq!(ui.fake().engine(key.id.as_str()), Some(Runtime::Rho));
    ui.fake().release(Answers::Configures);

    ui.click("config-panel");
    ui.wait_until("the reasoning levels", |window, _, _| {
        is_usable(window, "config-reasoning-high")
    });
    ui.click("config-reasoning-high");
    ui.wait_for_session("the reasoning changed", |session| {
        session
            .options()
            .and_then(SessionOptions::reasoning)
            .map(Choices::current)
            == Some(ReasoningLevel::High)
    });
    ui.act(|window, _| assert!(not_asking(window), "a reasoning change asks nothing"));
    ui.act(|window, cx| window.press("escape", cx));

    pick(&mut ui, "model-fake/large");
    confirm_switch(&mut ui);
    ui.wait_for_session("the handoff to Large", |session| {
        matches!(handoffs(session)[..], [HandoffState::Done(_)])
            && runs_on(session, "fake", "large")
    });
}

/// A pick made while a turn runs asks at once, saying the handoff waits
/// for the turn; once confirmed, the chip names the switch and the level
/// the new model will run at, the list marks its model, and a pick of it
/// again asks nothing. The reasoning levels are then the new model's: one
/// picked goes nowhere until the handoff runs as the turn ends, and the
/// session then runs at it.
#[test]
fn a_pick_mid_turn_asks_then_waits_behind_its_chip() {
    let mut ui = Harness::start("handoff-confirm-turn", Script::default());
    replied(&mut ui);
    let key = active_key(&mut ui);
    ui.fake().hand_off_model_changes(&key.id);
    ui.fake().add_models("fake", &[FIVE_LEVELS]);
    ui.send("flaky");
    ui.wait_for_session("the turn under way", |session| session.state().is_busy());

    pick(&mut ui, "model-fake/five-levels");
    asked(&mut ui, "midturn", "Switch to Five Levels?");
    confirm_switch(&mut ui);
    ui.wait_until("the chip", |window, _, _| {
        is_usable(window, "config-queued")
    });
    // Small runs at Medium, which Five Levels takes too.
    assert_eq!(
        ui.label("config-queued").as_deref(),
        Some("Cancel the switch to Five Levels · Medium")
    );
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "chip");
    assert!(handoffs(&ui.session()).is_empty(), "nothing goes mid-turn");

    // Picking the queued model again asks nothing again.
    pick(&mut ui, "model-fake/five-levels");
    idle(&mut ui);
    ui.act(|window, _| {
        assert!(not_asking(window));
        assert!(is_usable(window, "config-queued"));
    });

    // The levels are Five Levels', Medium carried over, its row marked.
    ui.click("config-panel");
    ui.wait_until("Five Levels' levels, Medium checked", |window, _, _| {
        is_usable(window, "config-reasoning-max")
            && checked(window, "config-reasoning-medium") == Some(true)
            && is_visible(window, "model-queued")
    });
    ui.act(|window, _| assert!(!is_visible(window, "config-band-waiting")));
    ui.click("config-reasoning-max");
    ui.wait_until("Max checked, and named on the chip", |window, _, _| {
        checked(window, "config-reasoning-max") == Some(true)
            && label_of(window, "config-queued").as_deref()
                == Some("Cancel the switch to Five Levels · Max")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "band-picked");
    idle(&mut ui);
    let session = ui.session();
    assert!(runs_on(&session, "fake", "small"), "still on Small");
    assert_eq!(
        reasoning(&session),
        Some(ReasoningLevel::Medium),
        "nothing went to Small"
    );
    ui.act(|window, cx| window.press("escape", cx));

    ui.fake().finish_retry(&key.id);
    ui.wait_for_session("the handoff as the turn ends, at Max", |session| {
        matches!(handoffs(session)[..], [HandoffState::Done(_)])
            && runs_on(session, "fake", FIVE_LEVELS.0)
            && reasoning(session) == Some(ReasoningLevel::Max)
    });
    ui.wait_until("the chip gone", |window, _, _| {
        !is_visible(window, "config-queued")
    });
    ui.click("config-panel");
    ui.wait_until("the reasoning levels, Max in use", |window, _, _| {
        checked(window, "config-reasoning-max") == Some(true)
            && is_usable(window, "config-reasoning-high")
            && !is_visible(window, "model-queued")
    });
}

/// The reasoning level `session` runs at.
fn reasoning(session: &Session) -> Option<ReasoningLevel> {
    session
        .options()
        .and_then(SessionOptions::reasoning)
        .map(Choices::current)
}

/// A session with nothing said hands nothing off: a draft's pick, which
/// the draft's own session decides, switches at once.
#[test]
fn a_switch_with_nothing_to_hand_off_asks_nothing() {
    let mut ui = Harness::start("handoff-confirm-empty", Script::default());
    ui.wait_until("saved sessions in the sidebar", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("new-session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));

    pick(&mut ui, "model-fake/large");
    ui.wait_until("the button on Large", |window, _, _| {
        label_of(window, "config-panel").is_some_and(|label| label.starts_with("Large"))
    });
    idle(&mut ui);
    ui.act(|window, _| assert!(not_asking(window)));
}
