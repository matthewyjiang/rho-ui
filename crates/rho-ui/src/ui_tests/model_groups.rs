//! The model picker's groups: folding a runtime's section or a provider's
//! group, which a search ignores and the next run remembers, and dragging a
//! provider's group to reorder them.

use gpui_kit::{point, InputEvent as _, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Point};

use super::*;

/// Gives session `s1`'s provider list three providers besides `fake`,
/// whose group holds the session's model, then opens `s1` and
/// its picker.
fn open_picker_with_providers(ui: &mut Harness) {
    ui.fake().add_models(
        "matthew",
        &[
            ("codex-auto-review", "matthew/codex-auto-review"),
            ("gpt-5.6-luna", "matthew/gpt-5.6-luna"),
            ("gpt-5.6", "matthew/gpt-5.6"),
            ("gpt-5.5", "matthew/gpt-5.5"),
            ("gpt-5.5-mini", "matthew/gpt-5.5-mini"),
            ("gpt-image-2.5", "matthew/gpt-image-2.5"),
        ],
    );
    ui.fake().add_models(
        "anthropic",
        &[
            ("claude-opus-5-5", "Claude Opus 5.5"),
            ("claude-sonnet-5", "Claude Sonnet 5"),
        ],
    );
    ui.fake().add_models(
        "ollama",
        &[
            ("qwen3-coder:30b", "qwen3-coder:30b"),
            ("gpt-oss:20b", "gpt-oss:20b"),
        ],
    );
    open_picker(ui);
}

/// Opens session `s1` and its picker, once it lists the groups.
fn open_picker(ui: &mut Harness) {
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_until("the model button", |window, _, _| {
        is_usable(window, "config-panel")
    });
    ui.click("config-panel");
    ui.wait_until("the provider groups", |window, _, _| {
        is_visible(window, header("fake")) && is_visible(window, header("matthew"))
    });
}

/// `provider`'s group's label's element ID.
fn header(provider: &str) -> SharedString {
    format!("model-provider-{provider}").into()
}

/// A click on `provider`'s label, which folds or opens its group.
fn toggle(ui: &mut Harness, provider: &str) {
    let id = header(provider);
    ui.act(|window, cx| window.click(id, cx));
}

/// Whether element `id` is shown folded to assistive tech.
fn is_folded(window: &Window, id: impl Into<ElementId>) -> bool {
    window.find(id).expanded() == Some(false)
}

/// The middle of `provider`'s label.
fn middle(ui: &mut Harness, provider: &str) -> Point<Pixels> {
    ui.bounds_of(header(provider)).center()
}

/// Where a pointer above the middle of `provider`'s label is, clear of the
/// drag's image, which it draws under the pointer.
fn over(ui: &mut Harness, provider: &str) -> Point<Pixels> {
    let label = middle(ui, provider);
    point(label.x + px(150.), label.y)
}

/// Presses the left button at `at` and moves past GPUI's drag threshold,
/// which starts a drag of what was pressed.
fn start_drag(ui: &mut Harness, at: Point<Pixels>) {
    ui.act(|window, cx| {
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
    });
    drag_to(ui, point(at.x + px(8.), at.y));
}

/// Moves the pointer to `at` with the left button held.
fn drag_to(ui: &mut Harness, at: Point<Pixels>) {
    ui.act(|window, cx| {
        window.dispatch_event(
            MouseMoveEvent {
                position: at,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::default(),
            }
            .to_platform_input(),
            cx,
        );
    });
    ui.frame();
}

/// Lets the left button go at `at`.
fn drop_at(ui: &mut Harness, at: Point<Pixels>) {
    ui.act(|window, cx| {
        window.dispatch_event(
            MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    });
    ui.frame();
}

/// Whether Ollama's label is above `fake`'s.
fn ollama_first(ui: &mut Harness) -> bool {
    middle(ui, "ollama").y < middle(ui, "fake").y
}

/// A click on a provider's label folds its group to the label, picking
/// nothing, and the next run remembers it; a folded group keeps the session's model, and a
/// search shows every match, folded or not. A runtime's section folds the
/// same way.
#[test]
fn a_folded_group_stays_folded_and_keeps_the_model_in_effect() {
    let mut ui = Harness::start("model-groups-fold", Script::default());
    open_picker_with_providers(&mut ui);
    shoot_settled(&mut ui, "open");

    toggle(&mut ui, "matthew");
    ui.wait_until("matthew's group folded", |window, _, _| {
        is_folded(window, header("matthew")) && !is_visible(window, "model-matthew/gpt-5.6")
    });
    // The group with the session's model keeps that model's row.
    toggle(&mut ui, "fake");
    ui.wait_until(
        "OpenAI's group folded to the model in effect",
        |window, _, _| {
            is_folded(window, header("fake"))
                && is_visible(window, "model-fake/small")
                && !is_visible(window, "model-fake/large")
        },
    );
    assert_eq!(
        ui.state.get(Key::FoldedModelProviders).as_deref(),
        Some("fake\nmatthew")
    );
    let small = ModelRef::new("fake", "small");
    assert_eq!(
        ui.session()
            .options()
            .map(|options| options.model().current()),
        Some(&small),
        "a click on a label picks nothing"
    );
    shoot_settled(&mut ui, "folded");

    ui.act(|window, cx| window.input("rho gpt-5", cx));
    ui.wait_until("every match, folded or not", |window, _, _| {
        is_visible(window, "model-matthew/gpt-5.6") && !is_visible(window, "model-fake/small")
    });
    shoot_settled(&mut ui, "search");
    // A heading clicked during a search picks nothing.
    ui.act(|window, cx| window.click("model-runtime-rho", cx));
    ui.act(|window, _| {
        assert!(
            is_visible(window, "model-matthew/gpt-5.6"),
            "the panel stays open"
        );
    });
    assert_eq!(
        ui.session()
            .options()
            .map(|options| options.model().current()),
        Some(&small)
    );
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
    });
    ui.wait_until("folded again once the search is cleared", |window, _, _| {
        is_visible(window, header("matthew")) && !is_visible(window, "model-matthew/gpt-5.6")
    });

    let mut ui = ui.reopen("model-groups-fold-reopened");
    open_picker(&mut ui);
    ui.wait_until("the folds, remembered", |window, _, _| {
        is_folded(window, header("matthew"))
            && !is_visible(window, "model-matthew/gpt-5.6")
            && is_visible(window, "model-fake/small")
            && !is_visible(window, "model-fake/large")
            && is_visible(window, "model-anthropic/claude-opus-5-5")
    });

    // A new session's draft lists Claude Code's models, whose section
    // folds to its heading.
    ui.act(|window, cx| window.press("escape", cx));
    ui.open_draft();
    ui.click("config-panel");
    ui.wait_until("Claude Code's models", |window, _, _| {
        is_visible(window, "model-runtime-claude-code")
            && is_visible(window, "model-claude-code/opus")
    });
    // Rho's section folds to the model in effect, which brings Claude
    // Code's into view.
    ui.act(|window, cx| window.click("model-runtime-rho", cx));
    ui.wait_until("Rho's section folded", |window, _, _| {
        is_folded(window, "model-runtime-rho")
            && !is_visible(window, header("fake"))
            && is_visible(window, "model-fake/small")
    });
    ui.act(|window, cx| window.click("model-runtime-claude-code", cx));
    ui.wait_until("Claude Code's section folded", |window, _, _| {
        is_folded(window, "model-runtime-claude-code")
            && !is_visible(window, "model-claude-code/opus")
    });
    assert_eq!(
        ui.state.get(Key::FoldedModelRuntimes).as_deref(),
        Some("claude-code\nrho")
    );
    shoot_settled(&mut ui, "runtime-folded");
}

/// A drag of a provider's label folds every group while it lasts, and
/// moves the group where it drops, the keyboard on its label; the next
/// run keeps the order. A drag that drops elsewhere moves nothing.
#[test]
fn a_dragged_group_moves_and_stays_moved() {
    let mut ui = Harness::start("model-groups-drag", Script::default());
    open_picker_with_providers(&mut ui);
    // Ollama's label, under two folded groups, shows in the list.
    toggle(&mut ui, "matthew");
    toggle(&mut ui, "anthropic");
    ui.wait_until("Ollama's group in view", |window, _, _| {
        is_visible(window, "model-ollama/qwen3-coder:30b")
    });
    shoot_settled(&mut ui, "before");

    let from = middle(&mut ui, "ollama");
    start_drag(&mut ui, from);
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "model-fake/small")
                && !is_visible(window, "model-ollama/qwen3-coder:30b"),
            "every group folds during a drag"
        );
    });
    let target = over(&mut ui, "fake");
    drag_to(&mut ui, target);
    shoot_settled(&mut ui, "dragging");
    drop_at(&mut ui, target);
    ui.wait_until("the groups as they were", |window, _, _| {
        is_visible(window, "model-fake/small") && is_visible(window, "model-ollama/qwen3-coder:30b")
    });
    assert!(ollama_first(&mut ui), "Ollama's group moved above OpenAI's");
    assert_eq!(
        ui.state
            .get(Key::ModelProviderOrder)
            .as_deref()
            .and_then(|order| order.lines().next()),
        Some("ollama")
    );
    shoot_settled(&mut ui, "dropped");
    // The keyboard is on the moved label: Enter folds its group.
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("Ollama's group folded", |window, _, _| {
        is_folded(window, header("ollama")) && !is_visible(window, "model-ollama/qwen3-coder:30b")
    });

    // Dropped on no label: nothing moves, and the folds come back.
    let order = ui.state.get(Key::ModelProviderOrder);
    let from = middle(&mut ui, "anthropic");
    start_drag(&mut ui, from);
    let runtime = ui.bounds_of("model-runtime-claude-code").center();
    drag_to(&mut ui, runtime);
    drop_at(&mut ui, runtime);
    ui.wait_until("the groups as they were", |window, _, _| {
        is_visible(window, "model-fake/large") && is_folded(window, header("ollama"))
    });
    assert_eq!(ui.state.get(Key::ModelProviderOrder), order);

    let mut ui = ui.reopen("model-groups-drag-reopened");
    open_picker(&mut ui);
    assert!(ollama_first(&mut ui), "the order, remembered");
}
