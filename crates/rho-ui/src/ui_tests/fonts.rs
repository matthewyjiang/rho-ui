//! The font pickers on the Appearance page.

use std::time::Duration;

use gpui_kit::component::Theme;
use gpui_kit::test::TestWindowExt as _;
use rho_ui_core::fake_daemon::Script;

use super::{open_settings, Harness};
use crate::settings::{Settings, SYSTEM_FONT};

/// macOS leaves its system font out of the installed fonts, so the picker
/// has to offer it, and applying the choice has to know it.
#[test]
fn the_macos_system_font_can_be_chosen() {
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
    super::open_settings_page(&mut ui, "Appearance");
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
