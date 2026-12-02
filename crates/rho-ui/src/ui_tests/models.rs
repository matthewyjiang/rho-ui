//! Refreshing the model lists the daemon keeps (`rho/model/refresh`), from
//! Settings → Providers and from a model search with no match
//! (`fake_daemon/models.rs`).

use rho_ui_core::{ModelListKind, ModelListRefresh, ModelRefreshOutcome};

use super::configured::{scroll_page, End};
use super::*;

/// The fetch of `provider`'s `list`, as the daemon reports it.
fn fetched(provider: &str, list: ModelListKind, outcome: ModelRefreshOutcome) -> ModelListRefresh {
    ModelListRefresh {
        provider: provider.to_owned(),
        list,
        outcome,
    }
}

/// A provider's refusal of its key, in its words.
fn refused() -> ModelRefreshOutcome {
    ModelRefreshOutcome::Failed {
        message: "API key not valid. Please pass a valid API key. (400)".to_owned(),
    }
}

/// Shoots the picker as `step` once the search field's spinner, which
/// GPUI Kit keeps for 100 ms after each search, is gone.
fn shoot_picker(ui: &mut Harness, step: &str) {
    ui.cx.advance_clock(Duration::from_millis(200));
    ui.frame();
    ui.shot(step);
}

/// Refresh models on Settings → Providers asks the page's machine to fetch
/// its lists again, once, busy until the daemon answers; then each list and
/// the catalog says how its fetch went, a failed one in the daemon's words.
#[test]
fn providers_refresh_the_model_lists() {
    let mut ui = Harness::start("providers-models", Script::default());
    ui.fake().answer_model_refresh(Some(vec![
        fetched(
            "fake",
            ModelListKind::Chat,
            ModelRefreshOutcome::Refreshed { models: 3 },
        ),
        fetched(
            "fake",
            ModelListKind::Decision,
            ModelRefreshOutcome::Refreshed { models: 1 },
        ),
        fetched("google", ModelListKind::Chat, refused()),
    ]));
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Providers");
    ui.wait_until("Refresh models", |window, _, _| {
        is_visible(window, "providers-refresh-models") && is_visible(window, "providers-add")
    });
    ui.shot("listed");

    ui.fake().hold(Answers::ModelRefreshes);
    ui.click("providers-refresh-models");
    ui.wait_for_daemon("the refresh asked", |fake| {
        fake.waiting(Answers::ModelRefreshes) == 1
    });
    ui.act(|window, cx| {
        assert!(
            !is_usable(window, "providers-refresh-models"),
            "busy while the daemon fetches"
        );
        window.click("providers-refresh-models", cx);
    });
    ui.shot("refreshing");

    ui.fake().release(Answers::ModelRefreshes);
    // The button takes clicks again in the update that adds the rows.
    ui.wait_until("the daemon's answer", |window, _, _| {
        is_usable(window, "providers-refresh-models")
    });
    // The rows end the group, which can fall below the page's fold, as
    // Windows' taller text puts the catalog's row.
    scroll_page(&mut ui, End::Bottom);
    ui.wait_until("a row for each fetch", |window, _, _| {
        [
            "providers-model-list-fake-chat",
            "providers-model-list-fake-decision",
            "providers-model-list-google-chat",
            "providers-model-catalog",
        ]
        .into_iter()
        .all(|row| is_visible(window, row))
    });
    ui.act(|window, _| {
        assert!(is_visible(
            window,
            "providers-model-list-google-chat-reason"
        ));
        assert!(!is_visible(window, "providers-model-list-fake-chat-reason"));
    });
    assert_eq!(
        ui.fake().model_refreshes(),
        1,
        "a busy button sends no more"
    );
    ui.shot("refreshed");
}

/// A model search with no match offers to refresh the lists on the
/// session's daemon. A failed fetch adds nothing and says why, only while
/// that search is on; once the fetch succeeds, the model released since joins the session's models and
/// the picker, which still searches for what was typed.
#[test]
fn a_model_search_without_a_match_refreshes_the_lists() {
    let mut ui = Harness::start("model-picker-refresh", Script::default());
    ui.fake().release_models(&[("fresh", "Fresh")]);
    ui.fake()
        .answer_model_refresh(Some(vec![fetched("fake", ModelListKind::Chat, refused())]));
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.click("config-panel");
    ui.wait_until("the model list", |window, _, _| {
        is_visible(window, "model-fake/small")
    });
    ui.act(|window, cx| window.input("fresh", cx));
    ui.wait_until("no match", |window, _, _| {
        is_visible(window, "model-none") && !is_visible(window, "model-fake/small")
    });
    shoot_picker(&mut ui, "no-match");

    ui.click("model-refresh");
    ui.wait_for_daemon("the failed refresh", |fake| fake.model_refreshes() == 1);
    ui.wait_until("still no match, after the refresh", |window, _, _| {
        is_visible(window, "model-refresh-problem") && is_usable(window, "model-refresh")
    });
    ui.act(|window, _| assert!(!is_visible(window, "model-fake/fresh")));
    shoot_picker(&mut ui, "failed");

    // Another search hasn't been refreshed for.
    ui.act(|window, cx| window.input("x", cx));
    ui.wait_until("the problem clears on a new search", |window, _, _| {
        is_visible(window, "model-none") && !is_visible(window, "model-refresh-problem")
    });
    ui.act(|window, cx| window.press("backspace", cx));

    ui.fake().answer_model_refresh(None);
    ui.click("model-refresh");
    ui.wait_until("the new model, still searched for", |window, _, _| {
        is_visible(window, "model-fake/fresh") && !is_visible(window, "model-fake/small")
    });
    ui.wait_for_session("the session offers it", |session| {
        session.options().is_some_and(|options| {
            options
                .model()
                .available()
                .iter()
                .any(|choice| choice.model() == &ModelRef::new("fake", "fresh"))
        })
    });
    shoot_picker(&mut ui, "found");
}
