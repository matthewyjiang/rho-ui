//! The font pickers on the Appearance page.

use super::*;

/// A font's menu is as wide as its field, in the window and on a phone.
#[test]
fn a_font_menu_is_as_wide_as_its_field() {
    let mut ui = Harness::start("fonts-menu", Script::default());
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Appearance");
    for (size, window) in [("390", (390., 844.)), ("100", (1200., 800.))] {
        scale_window(&mut ui, 100, window);
        ui.click("setting-ui-font");
        ui.settle();
        shots(&mut ui, size);
        provider_forms::menu(&mut ui, "setting-ui-font");
        ui.act(|window, cx| window.press("escape", cx));
    }
}

/// macOS leaves its system font out of the installed fonts, so the picker
/// has to offer it, and applying the choice has to know it.
#[cfg(target_os = "macos")]
#[test]
fn the_macos_system_font_can_be_chosen() {
    use gpui_kit::component::Theme;

    use crate::settings::{Settings, SYSTEM_FONT};

    let mut ui = Harness::start("fonts", Script::default());
    // Every Mac has Helvetica. The system font is the default, so start
    // from another.
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.ui_font = "Helvetica".into();
        settings.apply(cx);
        assert_eq!(Theme::global(cx).font_family, "Helvetica");
    });
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Appearance");
    ui.click("setting-ui-font");
    ui.act(|window, cx| window.input("SF Pro", cx));
    // The menu fades in.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("search");
    ui.act(|window, cx| window.press("down", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the system font", |_, cx, _| {
        Theme::global(cx).font_family == SYSTEM_FONT
    });
    ui.cx.update(|cx| {
        assert_eq!(cx.global::<Settings>().ui_font, SYSTEM_FONT);
    });
    ui.shot("chosen");
}
