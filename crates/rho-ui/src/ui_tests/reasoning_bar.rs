//! The settings panel's reasoning levels: side by side while the panel has
//! room for them, a menu where it doesn't, a selection that fades from one
//! level to the next, and the arrow keys moving it.

use std::path::Path;

use gpui_kit::{Bounds, Pixels, Point};

use super::*;
use crate::design::space;

/// The levels of [`FIVE_LEVELS`], as Claude's largest models offer them.
const LEVELS: [&str; 5] = [
    "config-reasoning-low",
    "config-reasoning-medium",
    "config-reasoning-high",
    "config-reasoning-xhigh",
    "config-reasoning-max",
];

/// Picks fake model `model` in the panel, and waits for the session to
/// offer `levels` reasoning levels.
fn pick_model(ui: &mut Harness, model: &str, levels: usize) {
    let row = format!("model-fake/{model}");
    ui.click("config-panel");
    ui.wait_until("the model", |window, _, _| is_visible(window, row.clone()));
    ui.act(|window, cx| window.click(row.clone(), cx));
    confirm_switch(ui);
    ui.wait_for_session("the model's levels", |session| {
        session.options().is_some_and(|options| {
            options.reasoning().map(|choices| choices.available().len()) == Some(levels)
        })
    });
}

/// Five levels sit side by side in the panel, in a row inside it, and a
/// click on the one in use sends nothing. Seven, in the narrowest window
/// at the largest UI scale, give way to a menu that still sets the level,
/// the panel kept inside the window.
#[test]
fn the_reasoning_levels_fit_the_panel_or_become_a_menu() {
    let mut ui = Harness::start("reasoning-bar-fit", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_until("the model button", |window, _, _| {
        is_usable(window, "config-panel")
    });
    ui.fake().add_models("fake", &[FIVE_LEVELS, SEVEN_LEVELS]);
    pick_model(&mut ui, FIVE_LEVELS.0, LEVELS.len());
    ui.click("config-panel");
    ui.wait_until("every level", |window, _, _| {
        LEVELS.iter().all(|&level| is_visible(window, level))
    });
    ui.settle();
    ui.act(|window, _| {
        let panel = window.find("config-panel-content").bounds();
        let levels = LEVELS.map(|level| window.find(level).bounds());
        let row = levels[0].top();
        for (level, bounds) in LEVELS.iter().zip(levels) {
            assert_eq!(bounds.top(), row, "{level} sits in the row");
            assert!(
                bounds.left() >= panel.left() && bounds.right() <= panel.right(),
                "{level} {bounds:?} is inside the panel {panel:?}"
            );
        }
        let gap = window.find("config-fast_mode").bounds().left() - levels[4].right();
        assert_eq!(
            gap,
            space::PART.to_pixels(window.rem_size()),
            "the levels fill the band up to fast mode"
        );
        assert_eq!(checked(window, "config-reasoning-medium"), Some(true));
    });

    ui.fake().hold(Answers::Configures);
    ui.click("config-reasoning-medium");
    ui.frame();
    assert_eq!(ui.fake().waiting(Answers::Configures), 0, "nothing to send");
    ui.act(|window, _| {
        assert_eq!(checked(window, "config-reasoning-medium"), Some(true));
    });
    ui.fake().release(Answers::Configures);
    ui.shot("100-normal");

    ui.act(|window, cx| window.press("escape", cx));
    ui.settle();
    pick_model(&mut ui, SEVEN_LEVELS.0, 7);
    scale_window(&mut ui, 175, (720., 480.));
    ui.click("config-panel");
    ui.wait_until("the levels as a menu", |window, _, _| {
        is_visible(window, "config-reasoning") && !is_visible(window, "config-reasoning-max")
    });
    ui.settle();
    ui.act(|window, _| {
        let panel = window.find("config-panel-content").bounds();
        let viewport = window.viewport_size();
        assert!(
            panel.left() >= px(0.) && panel.right() <= viewport.width,
            "the panel {panel:?} is inside the window {viewport:?}"
        );
    });
    ui.shot("175-narrowest");
    ui.click("config-reasoning");
    click_menu_item(&mut ui, "Max");
    ui.wait_for_session("the level from the menu", |session| {
        session
            .options()
            .and_then(|options| options.reasoning().map(Choices::current))
            == Some(ReasoningLevel::Max)
    });
    let button = ui.label("config-panel").expect("the model button");
    assert!(button.ends_with("Max"), "the button says {button:?}");
}

/// Tab reaches the levels at the one in use, each named to assistive
/// technology as a reasoning level. The arrow keys move the choice, round
/// from the last level to the first, the session's level following each
/// move, and Tab leaves the levels. On the scope switch they move the
/// choice and keep the keyboard, to move back.
#[test]
fn the_arrow_keys_move_the_reasoning_level() {
    const LOW_MEDIUM_HIGH: &[&str] = LEVELS.split_at(3).0;
    let mut ui = Harness::start("reasoning-bar-keys", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.click("config-panel");
    ui.wait_until("the levels", |window, _, _| {
        is_visible(window, "config-reasoning-medium")
    });
    assert_eq!(
        ui.label("config-reasoning-high").as_deref(),
        Some("Reasoning, High")
    );
    tab_to(&mut ui, "config-reasoning-medium");

    for (key, level, id) in [
        ("right", ReasoningLevel::High, "config-reasoning-high"),
        ("right", ReasoningLevel::Low, "config-reasoning-low"),
    ] {
        ui.act(|window, cx| window.press(key, cx));
        ui.wait_for_session("the level from the arrow key", |session| {
            session
                .options()
                .and_then(|options| options.reasoning().map(Choices::current))
                == Some(level)
        });
        ui.act(|window, _| {
            for &other in LOW_MEDIUM_HIGH {
                let on = other == id;
                assert_eq!(checked(window, other), Some(on), "{other} after {key}");
                assert_eq!(focused(window, other), Some(on), "{other} after {key}");
            }
        });
    }
    let button = ui.label("config-panel").expect("the model button");
    assert!(button.ends_with("Low"), "the button says {button:?}");
    ui.settle();
    ui.shot("keys");

    ui.act(|window, cx| window.press("tab", cx));
    ui.act(|window, _| {
        for level in LOW_MEDIUM_HIGH {
            assert_eq!(focused(window, level), Some(false), "Tab leaves {level}");
        }
    });

    tab_to(&mut ui, "config-scope-own");
    ui.act(|window, cx| window.press("right", cx));
    ui.wait_until("the child sessions' band", |window, _, _| {
        is_visible(window, "config-started-mode")
    });
    ui.act(|window, _| {
        assert_eq!(checked(window, "config-scope-started"), Some(true));
        assert_eq!(focused(window, "config-scope-started"), Some(true));
    });
}

/// Whether element `id` has the keyboard.
fn focused(window: &Window, id: &'static str) -> Option<bool> {
    window.try_find(id).and_then(|element| element.focused())
}

/// A level picked lights while the one it leaves dims, over the theme's
/// move: partway through, neither shows as it rests, at 100% and 175%.
/// Under reduced motion the pick shows at rest at once.
#[test]
fn the_reasoning_selection_fades_across_unless_motion_is_reduced() {
    let mut ui = Harness::start("reasoning-bar-fade", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_until("the model button", |window, _, _| {
        is_usable(window, "config-panel")
    });
    let scale = ui
        .cx
        .update_window(ui.window, |_, window, _| window.scale_factor())
        .expect("window is open");
    let motion = ui
        .cx
        .update(|cx| cx.theme().motion_tokens().duration_normal);
    for (percent, from, to) in [
        (100, "config-reasoning-medium", "config-reasoning-high"),
        (175, "config-reasoning-high", "config-reasoning-low"),
    ] {
        set_ui_scale(&mut ui, percent);
        ui.click("config-panel");
        ui.wait_until("the levels", |window, _, _| is_visible(window, to));
        ui.settle();
        let (from_at, to_at) = (fill_point(&mut ui, from), fill_point(&mut ui, to));
        let before = ui.save_shot(&format!("{percent}-0ms"));
        ui.act(|window, cx| window.click(to, cx));
        park_pointer(&mut ui);
        let mut frames = Vec::new();
        for third in 1..3 {
            ui.cx.advance_clock(motion / 3);
            frames.push(ui.save_shot(&format!("{percent}-{}ms", (motion / 3 * third).as_millis())));
        }
        ui.settle();
        let after = ui.save_shot(&format!("{percent}-rest"));
        for frame in &frames {
            for at in [from_at, to_at] {
                let (was, now, end) = (
                    pixel(&before, at, scale),
                    pixel(frame, at, scale),
                    pixel(&after, at, scale),
                );
                assert!(
                    now != was && now != end,
                    "{percent}%: {at:?} partway is {now:?}, between {was:?} and {end:?}"
                );
            }
        }
        // The lit and the unlit fill swap.
        assert_eq!(pixel(&after, to_at, scale), pixel(&before, from_at, scale));
        assert_eq!(pixel(&after, from_at, scale), pixel(&before, to_at, scale));
        ui.act(|window, cx| window.press("escape", cx));
        ui.settle();
    }

    ui.cx.update(|cx| cx.set_reduce_motion(true));
    ui.click("config-panel");
    ui.wait_until("the levels", |window, _, _| {
        is_visible(window, "config-reasoning-medium")
    });
    ui.settle();
    let (low, medium) = (
        fill_point(&mut ui, "config-reasoning-low"),
        fill_point(&mut ui, "config-reasoning-medium"),
    );
    let before = ui.save_shot("reduced-before");
    ui.act(|window, cx| window.click("config-reasoning-medium", cx));
    park_pointer(&mut ui);
    let at_once = ui.save_shot("reduced-at-once");
    assert_eq!(pixel(&at_once, medium, scale), pixel(&before, low, scale));
    assert_eq!(pixel(&at_once, low, scale), pixel(&before, medium, scale));
}

/// Presses Tab until element `id` has the keyboard.
fn tab_to(ui: &mut Harness, id: &'static str) {
    for _ in 0..32 {
        let focused = ui
            .cx
            .update_window(ui.window, |_, window, _| focused(window, id))
            .expect("window is open");
        if focused == Some(true) {
            return;
        }
        ui.act(|window, cx| window.press("tab", cx));
    }
    panic!("Tab never reaches {id}");
}

/// A point of level `id`'s fill, clear of its label and its border.
fn fill_point(ui: &mut Harness, id: &'static str) -> Point<Pixels> {
    let bounds: Bounds<Pixels> = ui.bounds_of(id);
    bounds.origin + gpui_kit::point(px(4.), px(4.))
}

/// Moves the pointer off the levels, onto the search field, so none of
/// them shows its hover.
fn park_pointer(ui: &mut Harness) {
    let search = ui.bounds_of("config-panel-content").origin + gpui_kit::point(px(8.), px(8.));
    ui.act(|window, cx| window.pointer_move(search, None, cx));
}

/// The color shot `path` has at `at`, in a window drawn at `scale` device
/// pixels a pixel.
fn pixel(path: &Path, at: Point<Pixels>, scale: f32) -> image::Rgba<u8> {
    let image = image::open(path).expect("a shot").to_rgba8();
    let device = |logical: Pixels| u32::from(logical.scale(scale));
    *image.get_pixel(device(at.x), device(at.y))
}
