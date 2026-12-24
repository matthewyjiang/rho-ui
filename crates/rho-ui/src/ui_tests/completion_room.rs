//! The names that complete a command, over a composer with little room above
//! it: a phone's, over the phone's keyboard, and a short window's.

use super::*;
use crate::{keys::AsPage, window_fit::on_phone::OnPhone};

/// A session with more names than the menu shows, in a page `size`, and `/`
/// typed ahead of `draft`.
fn typed(name: &'static str, size: (f32, f32), draft: &str) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    replied(&mut ui);
    for n in 0..12 {
        ui.fake().write_template(&format!("extra-{n}"));
    }
    scale_window(&mut ui, 100, size);
    ui.type_in(draft);
    ui.act(|window, cx| {
        window.press(key("ctrl-home", "cmd-up"), cx);
        window.input("/", cx);
    });
    ui.wait_for_session("the names", |session| {
        session.lists_command("prompt:extra-11")
    });
    ui.settle();
    ui
}

/// The menu's bounds, which the page holds, over the composer.
#[track_caller]
fn menu(ui: &mut Harness, shot: &str) -> Bounds<Pixels> {
    ui.settle();
    ui.shot(shot);
    let (menu, composer) = (ui.bounds_of("completion-menu"), ui.bounds_of("composer"));
    assert!(menu.top() >= px(0.), "{shot}: {menu:?} leaves the page");
    assert!(menu.bottom() <= composer.top(), "{shot}: {menu:?}");
    menu
}

/// The menu stays in the page over a phone's keyboard, upright over a long
/// message too, and takes the room that comes back as the keyboard goes with
/// the menu open.
#[test]
fn completions_fit_over_a_phones_keyboard() {
    let long = " a line of a message that wraps in a narrow composer".repeat(8);
    for (name, page, typing, draft) in [
        ("completions-upright", (402., 731.), (402., 432.), &*long),
        ("completions-sideways", (750., 320.), (750., 149.), ""),
    ] {
        let mut ui = typed(name, page, draft);
        // From here on, as a phone starts with no sidebar to open one from.
        let _phone = OnPhone::new();
        ui.cx.update(|cx| cx.set_global(AsPage));
        scale_window(&mut ui, 100, typing);
        let over_keyboard = menu(&mut ui, "typing");
        scale_window(&mut ui, 100, page);
        let whole = menu(&mut ui, "keyboard-gone");
        assert!(whole.size.height > over_keyboard.size.height, "{name}");
        scale_window(&mut ui, 100, typing);
        assert_eq!(menu(&mut ui, "typing-again"), over_keyboard, "{name}");
    }
}

/// In a narrow window on a computer the menu gives way only as the window
/// gets short, and a mouse takes a name from it.
#[test]
fn completions_fit_a_short_window_with_a_mouse() {
    let mut ui = typed("completions-mouse", (700., 900.), "");
    let tall = menu(&mut ui, "tall");
    scale_window(&mut ui, 100, (700., 200.));
    let short = menu(&mut ui, "short");
    assert!(short.size.height < tall.size.height, "{short:?}, {tall:?}");
    ui.click("completion-compact");
    ui.act(|window, _| assert!(!is_visible(window, "completion-menu")));
    assert_eq!(ui.composer_text().trim(), "/compact");
}
