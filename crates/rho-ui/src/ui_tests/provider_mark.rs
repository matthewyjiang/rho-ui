//! The model button's mark of the model's provider, from the provider id
//! its model carries.

use super::*;

/// Whether the draft's session runs on `model`.
fn draft_on(app: &RhoApp, model: &ModelRef, cx: &App) -> bool {
    app.draft().is_some_and(|draft| {
        draft.read(cx).session().is_some_and(|session| {
            session
                .options()
                .is_some_and(|options| options.model().current() == model)
        })
    })
}

/// As the draft's model changes, the model button marks its provider: the
/// `openai` entry's for the fake's own provider, which signs in through it;
/// Codex's for `openai-codex`; and the neutral glyph for a custom provider
/// rho-ui has no mark for.
#[test]
fn the_model_button_marks_the_models_provider() {
    let mut ui = Harness::start("provider-mark", Script::default());
    ui.open_draft();
    ui.fake()
        .add_models("openai-codex", &[("gpt-6.3-codex", "GPT-6.3 Codex")]);
    ui.fake()
        .add_models("cliproxyapi", &[("claude-opus-5-5", "Claude Opus 5.5")]);
    ui.wait_until("the fake's model, marked", |window, _, _| {
        is_visible(window, "config-panel-mark-openai")
    });
    ui.shot("openai");

    let cases = [
        (
            "model-openai-codex/gpt-6.3-codex",
            ModelRef::new("openai-codex", "gpt-6.3-codex"),
            "config-panel-mark-codex",
            "codex",
        ),
        (
            "model-cliproxyapi/claude-opus-5-5",
            ModelRef::new("cliproxyapi", "claude-opus-5-5"),
            "config-panel-mark-none",
            "custom",
        ),
    ];
    for (row, model, mark, step) in cases {
        ui.click("config-panel");
        ui.click(row);
        ui.act(|window, cx| window.press("escape", cx));
        ui.wait_until(
            &format!("the draft on {model}, marked {mark}"),
            |window, cx, app| is_visible(window, mark) && draft_on(app, &model, cx),
        );
        shots(&mut ui, step);
    }
}
