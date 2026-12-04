//! The settings a new session's draft hands the session its first message
//! starts: those the user picked, even one the daemon has yet to answer.

use super::*;

/// A model picked in a draft, then Send before the daemon answered the
/// switch: from Send until the session's turn waits on its approval, the
/// composer names the picked model, never the one the draft opened on, and
/// the session runs on it.
#[test]
fn a_draft_sent_before_its_model_switch_is_answered_keeps_the_pick() {
    let mut ui = Harness::start("draft-pick-unanswered", Script::default());
    ui.open_draft();
    ui.fake().hold(Answers::Configures);
    ui.click("config-panel");
    ui.click("model-fake/large");
    ui.wait_for_daemon("the switch asked", |fake| {
        fake.waiting(Answers::Configures) == 1
    });
    let picked = ui.label("config-panel").expect("the model button");
    assert!(picked.starts_with("Large"), "the pick shows: {picked:?}");

    ui.send("list files");
    let shows_pick = |ui: &mut Harness| {
        ui.frame();
        let shown = ui.label("config-panel");
        assert_eq!(shown.as_deref(), Some(picked.as_str()), "from Send on");
    };
    shows_pick(&mut ui);
    ui.shot("sent");
    ui.fake().release(Answers::Configures);
    let large = ModelRef::new("fake", "large");
    ui.poll(
        WAIT,
        "the session running on the pick",
        |ui| {
            shows_pick(ui);
            let app = ui.app.clone();
            ui.cx.update(|cx| {
                app.read(cx).active_session().is_some_and(|view| {
                    let session = view.read(cx).session();
                    !session.is_replaying()
                        && session.state() == &RunState::NeedsAction
                        && session
                            .options()
                            .is_some_and(|options| options.model().current() == &large)
                })
            })
        },
        Harness::labels_seen,
    );
    ui.shot("running");
}
