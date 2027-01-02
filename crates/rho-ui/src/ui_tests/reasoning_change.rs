//! A settings change waiting for the daemon's answer: the controls show it
//! at once, and nothing else on screen changes meanwhile.

use std::collections::BTreeMap;

use gpui_kit::{Bounds, Pixels};

use super::*;

/// The elements that may change: the reasoning levels, the model button
/// that names the level, and the context ring beside it, which moves as
/// the button's label changes width.
const CHANGING: [&str; 3] = ["config-reasoning", "config-panel", "composer-usage"];

/// What is on screen: every element shown but those in [`CHANGING`], by
/// its path, with what it says of itself; and the box each of those fills
/// with its parts, the gaps between them too.
fn screen(ui: &mut Harness) -> (BTreeMap<String, String>, Vec<Bounds<Pixels>>) {
    let changing = CHANGING.map(ElementId::from);
    ui.cx
        .update_window(ui.window, |_, window, _| {
            let mut stays = BTreeMap::new();
            let mut boxes: [Option<Bounds<Pixels>>; CHANGING.len()] = [None; CHANGING.len()];
            for element in window.elements().iter().filter(|element| element.visible()) {
                match changing.iter().position(|id| element.path().contains(id)) {
                    Some(part) => {
                        let bounds = element.bounds();
                        boxes[part] = Some(boxes[part].map_or(bounds, |b| b.union(&bounds)));
                    }
                    None => {
                        stays.insert(format!("{:?}", element.path()), format!("{element:?}"));
                    }
                }
            }
            (stays, boxes.into_iter().flatten().collect())
        })
        .expect("window is open")
}

/// The pixels of shot `after` that differ from `before`'s outside `skip`,
/// in a window drawn at `scale` device pixels a pixel.
fn pixels_changed(before: &Path, after: &Path, skip: &[Bounds<Pixels>], scale: f32) -> usize {
    let before = image::open(before).expect("the shot before").to_rgba8();
    let after = image::open(after).expect("the shot after").to_rgba8();
    let logical =
        |device: u32| px(f32::from(u16::try_from(device).expect("a shot's size")) / scale);
    let skipped = |x: u32, y: u32| {
        let at = gpui_kit::point(logical(x), logical(y));
        skip.iter().any(|bounds| bounds.contains(&at))
    };
    before
        .enumerate_pixels()
        .filter(|&(x, y, pixel)| !skipped(x, y) && after.get_pixel(x, y) != pixel)
        .count()
}

/// Picking a reasoning level shows it in the panel and on the model
/// button at once, and nothing else changes while the daemon answers: no
/// control dims or disables. A model picked meanwhile goes once the level
/// is answered, and a prompt sent meanwhile once both are, so its turn
/// runs on them.
#[test]
fn a_reasoning_change_on_its_way_changes_nothing_else() {
    let mut ui = Harness::start("reasoning-change", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.click("config-panel");
    ui.wait_until("the reasoning levels", |window, _, _| {
        is_visible(window, "config-reasoning-high")
    });
    // A click on the level in use takes the keyboard from the search, as
    // the click on High will, and sends nothing; the pointer rests on
    // High: the shots differ by the change alone.
    ui.click("config-reasoning-medium");
    let high = ui.bounds_of("config-reasoning-high").center();
    ui.act(|window, cx| window.pointer_move(high, None, cx));
    ui.settle();
    let (before, mut changing) = screen(&mut ui);
    let shot_before = ui.save_shot("before");

    ui.fake().hold(Answers::Configures);
    ui.act(|window, cx| window.click("config-reasoning-high", cx));
    ui.wait_for_daemon("the change asked", |fake| {
        fake.waiting(Answers::Configures) == 1
    });
    ui.act(|window, _| {
        assert_eq!(
            checked(window, "config-reasoning-high"),
            Some(true),
            "the level shows at once"
        );
    });
    let button = ui.label("config-panel").expect("the model button");
    assert!(button.ends_with("High"), "the button says {button:?}");
    // The selection's fade plays out, as it did before the first shot.
    ui.settle();
    let (during, changed_at) = screen(&mut ui);
    let changed: Vec<_> = before
        .iter()
        .filter(|&(path, element)| during.get(path) != Some(element))
        .map(|(path, _)| path)
        .collect();
    assert!(changed.is_empty(), "changed meanwhile: {changed:?}");
    let shot_during = ui.save_shot("during");
    // The button's label is shorter now: it keeps its right edge.
    changing.extend(changed_at);
    let scale = ui
        .cx
        .update_window(ui.window, |_, window, _| window.scale_factor())
        .expect("window is open");
    assert_eq!(
        pixels_changed(&shot_before, &shot_during, &changing, scale),
        0
    );

    // A pick while the level waits goes after it, and a prompt after both.
    ui.click("model-fake/large");
    ui.wait_until("the panel to close", |window, _, _| {
        !is_visible(window, "model-fake/large")
    });
    confirm_switch(&mut ui);
    ui.send("hello");
    ui.frame();
    assert_eq!(ui.fake().waiting(Answers::Configures), 1, "one at a time");
    assert_eq!(ui.fake().prompts("old"), 0, "the prompt waits");
    ui.fake().release(Answers::Configures);
    ui.wait_for_daemon("the prompt's turn", |fake| fake.prompts("old") == 1);
    let large = ModelRef::new("fake", "large");
    ui.wait_for_session("both changes", |session| {
        session.options().is_some_and(|options| {
            options.model().current() == &large
                && options.reasoning().map(Choices::current) == Some(ReasoningLevel::High)
        })
    });
}

/// Every mode picked during a turn goes to the daemon at once, though it
/// answers none before the turn ends: a stricter one still here would come
/// too late for the turn after this one, and quitting would drop it.
#[test]
fn a_mode_picked_during_a_turn_waits_for_no_other() {
    let mut ui = Harness::start("mode-during-turn", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.send("list files");
    ui.wait_until("the turn under way", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    // As a daemon whose turn goes on: it has each change and answers none.
    ui.fake().hold(Answers::Configures);
    for (sent, mode) in ["Supervised", "Allow edits", "Supervised"]
        .into_iter()
        .enumerate()
    {
        ui.click("config-mode");
        click_label(&mut ui, mode);
        ui.wait_for_daemon(&format!("{mode} asked"), |fake| {
            fake.waiting(Answers::Configures) == sent + 1
        });
        ui.wait_for_label("config-mode", &format!("Mode, {mode}"));
    }
}
