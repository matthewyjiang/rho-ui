//! The settings panel's reasoning levels: side by side while the panel has
//! room for them, a menu where it doesn't, and a selection that fades from
//! one level to the next.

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
    ui.wait_for_session("the model's levels", |session| {
        session.options().is_some_and(|options| {
            options.reasoning().map(|choices| choices.available().len()) == Some(levels)
        })
    });
}

/// Five levels sit side by side in the panel, in a row inside it, and a
/// click on the one in use sends nothing; Tab and Enter pick one. Seven, in
/// the narrowest window at the largest UI scale, give way to a menu that
/// still sets the level, the panel kept inside the window.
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

    // The keyboard picks a level too.
    tab_to(&mut ui, "config-reasoning-high");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_session("the level from the keyboard", |session| {
        session
            .options()
            .and_then(|options| options.reasoning().map(Choices::current))
            == Some(ReasoningLevel::High)
    });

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
        let before = ui.shot(&format!("{percent}-0ms"));
        ui.act(|window, cx| window.click(to, cx));
        park_pointer(&mut ui);
        let mut frames = Vec::new();
        for third in 1..3 {
            ui.cx.advance_clock(motion / 3);
            frames.push(ui.shot(&format!("{percent}-{}ms", (motion / 3 * third).as_millis())));
        }
        ui.settle();
        let after = ui.shot(&format!("{percent}-rest"));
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
    let before = ui.shot("reduced-before");
    ui.act(|window, cx| window.click("config-reasoning-medium", cx));
    park_pointer(&mut ui);
    let at_once = ui.shot("reduced-at-once");
    assert_eq!(pixel(&at_once, medium, scale), pixel(&before, low, scale));
    assert_eq!(pixel(&at_once, low, scale), pixel(&before, medium, scale));
}

/// Presses Tab until element `id` has the keyboard.
fn tab_to(ui: &mut Harness, id: &'static str) {
    for _ in 0..32 {
        let focused = ui
            .cx
            .update_window(ui.window, |_, window, _| {
                window.try_find(id).and_then(|element| element.focused())
            })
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
