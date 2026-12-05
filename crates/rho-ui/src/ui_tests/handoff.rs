//! Handing a session's reasoning over to another model
//! (`session_view/handoff.rs`): the card above the composer that offers to
//! compact on the model that wrote the reasoning blocks first.

use super::*;

/// The fake model that wrote the session's reasoning.
const WRITER: (&str, &str) = ("fake", "huge");

/// Picks model `name` in the composer's settings panel.
fn pick_model(ui: &mut Harness, name: &str) {
    ui.click("config-panel");
    ui.wait_until("the panel", |window, _, _| {
        is_visible(window, "config-reasoning-high")
    });
    // The list keeps the last search.
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
        window.input(name, cx);
    });
    let rows = ["small", "large", "huge"].map(|model| (model, row(model)));
    ui.wait_until("only the match", |window, _, _| {
        rows.iter()
            .all(|&(model, row)| is_visible(window, row) == (model == name))
    });
    ui.act(|window, cx| window.press("enter", cx));
    let model = ModelRef::new("fake", name);
    ui.wait_for_session("the picked model", |session| on(session, &model));
    // Closed before a later click, which would otherwise close it.
    ui.wait_until("the panel to close", |window, _, _| {
        !is_visible(window, "config-reasoning-high")
    });
}

/// The model list's row for fake model `name`.
fn row(name: &str) -> &'static str {
    match name {
        "small" => "model-fake/small",
        "large" => "model-fake/large",
        "huge" => "model-fake/huge",
        other => panic!("the fake daemon has no model {other}"),
    }
}

fn on(session: &Session, model: &ModelRef) -> bool {
    session
        .options()
        .is_some_and(|options| options.model().current() == model)
}

/// Waits for the handoff's read of what the session's model can't be sent.
fn settled(ui: &mut Harness) {
    ui.wait_until("the handoff's read", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).handoff_settled())
    });
}

/// The active session view's handoff stage.
fn stage(ui: &mut Harness) -> &'static str {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session shows");
        view.read(cx).handoff_stage()
    })
}

/// A session opened on a model that can't read its reasoning offers the
/// handoff, and Switch back takes it to the model that wrote it. Picking
/// another model offers it again: compacting on the writer first moves the
/// session on once the compaction shortened the conversation, and keeps it
/// on the writer when it didn't, or when stopped. The Context surface's
/// left-out line offers the same compaction. Blocks the user chose to go
/// without aren't offered again.
#[test]
fn a_model_that_cant_read_the_reasoning_offers_to_compact_on_its_writer_first() {
    let mut ui = Harness::start("handoff", Script::default());
    let old = SessionId::from("old");
    let (writer, small, large) = (
        ModelRef::new(WRITER.0, WRITER.1),
        ModelRef::new("fake", "small"),
        ModelRef::new("fake", "large"),
    );
    // Opened on fake/small, which can't read what fake/huge wrote.
    ui.fake().reason_with(&old, WRITER);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_until("the offer", |window, _, _| {
        is_visible(window, "handoff-offer")
    });
    ui.click("handoff-switch-back");
    ui.wait_for_session("the writer", |session| on(session, &writer));
    ui.wait_until("the offer to go", |window, _, _| {
        !is_visible(window, "handoff-offer")
    });
    // A turn gives the composer its context ring.
    ui.send("figures");
    ui.wait_for_session("the reply", |session| {
        !session.state().is_busy() && session.usage().is_some()
    });

    // A switch to a model that can't read them offers it again, and so
    // does the Context surface.
    pick_model(&mut ui, "large");
    ui.wait_until("the offer", |window, _, _| {
        is_visible(window, "handoff-offer")
    });
    ui.click_into_panel("composer-usage");
    ui.wait_until("the context's offer", |window, _, _| {
        is_visible(window, "context-left-out") && is_usable(window, "context-compact-first")
    });
    ui.shot("offer");

    // Compacting runs on the writer, then moves the session on.
    ui.fake().hold_compaction(&old);
    ui.click("handoff-compact");
    ui.wait_until("the compaction", |window, _, _| {
        is_visible(window, "handoff-compacting") && !is_visible(window, "handoff-offer")
    });
    ui.wait_for_session("the compaction on the writer", |session| {
        on(session, &writer) && session.state().is_busy()
    });
    assert_eq!(stage(&mut ui), "compacting");
    ui.shot("compacting");
    ui.fake().finish_compaction(&old);
    ui.wait_for_session("the model it was on", |session| {
        on(session, &large) && !session.state().is_busy()
    });
    ui.wait_until("what happened", |window, _, _| {
        is_visible(window, "handoff-moved") && !is_visible(window, "handoff-compacting")
    });
    ui.shot("moved");
    // Gone at the next prompt.
    ui.send("figures");
    ui.wait_until("the outcome to go", |window, _, _| {
        !is_visible(window, "handoff-moved")
    });
    ui.wait_for_session("the reply", |session| !session.state().is_busy());

    // A compaction that removes nothing keeps the session on the writer,
    // from the Context surface's line as from the card.
    ui.fake().reason_with(&old, WRITER);
    ui.fake().compact_without_shortening(&old);
    pick_model(&mut ui, "small");
    ui.wait_until("the context's offer", |window, _, _| {
        is_usable(window, "context-compact-first")
    });
    ui.click("context-compact-first");
    ui.wait_until("the session kept", |window, _, _| {
        is_visible(window, "handoff-kept")
    });
    ui.wait_for_session("the writer", |session| {
        on(session, &writer) && !session.state().is_busy()
    });
    ui.shot("kept");

    // Switching anyway goes without the blocks, which aren't offered
    // again.
    ui.click("handoff-switch-anyway");
    ui.wait_for_session("the model it was on", |session| on(session, &small));
    pick_model(&mut ui, "large");
    settled(&mut ui);
    assert_eq!(stage(&mut ui), "quiet", "the blocks are gone without");

    // Stopped, the compaction keeps the writer and says nothing.
    ui.fake().reason_with(&old, ("fake", "small"));
    pick_model(&mut ui, "huge");
    ui.wait_until("the offer", |window, _, _| {
        is_visible(window, "handoff-offer")
    });
    ui.fake().hold_compaction(&old);
    ui.click("handoff-compact");
    ui.wait_for_session("the compaction on the writer", |session| {
        on(session, &small) && session.state().is_busy()
    });
    ui.click("handoff-stop");
    ui.wait_for_session("the turn to stop", |session| !session.state().is_busy());
    ui.wait_until("the card to go", |window, _, _| {
        !is_visible(window, "handoff-compacting")
    });
    assert_eq!(stage(&mut ui), "quiet");
    assert!(on(&ui.session(), &small), "it stays on the writer");

    // Closed, the card continues without the blocks, and doesn't offer
    // them again.
    pick_model(&mut ui, "large");
    ui.wait_until("the offer", |window, _, _| {
        is_visible(window, "handoff-offer")
    });
    ui.click("handoff-close");
    pick_model(&mut ui, "huge");
    settled(&mut ui);
    assert_eq!(stage(&mut ui), "quiet", "the blocks are gone without");
}
