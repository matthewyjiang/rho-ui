//! The provider of the model on the composer's button.

use super::*;

fn draft_on(app: &RhoApp, model: &ModelRef, cx: &App) -> bool {
    app.draft().is_some_and(|draft| {
        draft.read(cx).session().is_some_and(|session| {
            !session.is_replaying()
                && session
                    .options()
                    .is_some_and(|options| options.model().current() == model)
        })
    })
}

fn search(ui: &mut Harness, query: &str) {
    ui.click("config-panel");
    ui.settle();
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
        window.input(query, cx);
    });
}

/// The draft's model and visible mark must change together, even for the
/// same model offered by several providers.
#[test]
fn the_model_button_marks_the_models_provider() {
    let mut ui = Harness::start("provider-mark", Script::default());
    ui.open_draft();
    let cases = [
        ("openai-codex", "config-panel-mark-codex"),
        ("openai", "config-panel-mark-openai"),
        ("cliproxyapi", "config-panel-mark-none"),
    ];
    for (provider, _) in cases {
        ui.fake().add_models(provider, &[("gpt-6.2", "GPT-6.2")]);
    }
    for (provider, mark) in cases {
        let model = ModelRef::new(provider, "gpt-6.2");
        let row = SharedString::from(format!("model-{provider}/gpt-6.2"));
        search(&mut ui, "gpt");
        ui.wait_until("the matching providers", |window, _, _| {
            is_visible(window, "model-cliproxyapi/gpt-6.2") && is_usable(window, row.clone())
        });
        if provider == "openai-codex" {
            shots(&mut ui, "headers");
        }
        ui.act(|window, cx| window.click(row, cx));
        ui.act(|window, cx| window.press("escape", cx));
        ui.wait_until(&format!("the draft on {model}"), |window, cx, app| {
            is_visible(window, mark) && draft_on(app, &model, cx)
        });
        shots(&mut ui, provider);
        search(&mut ui, "opus");
        assert_eq!(
            ui.label("config-adjustment-target"),
            Some(format!("GPT-6.2 · {provider}")),
            "even when the checked row is filtered out"
        );
        ui.act(|window, cx| window.press("escape", cx));
    }

    search(&mut ui, "opus");
    ui.click("model-claude-code/opus");
    let opus = ModelRef::new("claude-code", "opus");
    ui.wait_until("the draft on Claude Code", |window, cx, app| {
        is_visible(window, "config-panel-mark-claude") && draft_on(app, &opus, cx)
    });
    shots(&mut ui, "claude-code");
}
