//! The Appearance page's mode tiles and the theme palette behind the theme
//! buttons under them.

use std::time::Duration;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{px, size};
use rho_ui_core::fake_daemon::Script;

use super::{is_visible, open_settings, Harness};
use crate::{
    settings::{Appearance, Settings},
    themes::RecentThemes,
};

/// The theme the window shows, and its mode.
fn showing(ui: &mut Harness) -> (String, ThemeMode) {
    ui.cx.update(|cx| {
        let theme = Theme::global(cx);
        (theme.theme_name().to_string(), theme.mode)
    })
}

fn saved(ui: &mut Harness) -> Settings {
    ui.cx.update(|cx| cx.global::<Settings>().clone())
}

/// Clicks `button` and waits for the palette, past its entrance.
fn open_palette(ui: &mut Harness, button: &'static str) {
    ui.click(button);
    ui.wait_until("the theme palette", |window, _, _| {
        is_visible(window, "command")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
}

fn press(ui: &mut Harness, key: &str) {
    ui.act(|window, cx| window.press(key, cx));
}

/// Moving through the dark themes shows each on the whole window and saves
/// nothing; Escape puts the saved one back and leaves settings open; Enter
/// keeps the one shown, which the palette then lists as recent.
#[test]
fn the_palette_previews_reverts_and_keeps() {
    let mut ui = Harness::start("themes", Script::default());
    open_settings(&mut ui);
    super::open_settings_page(&mut ui, "Appearance");
    ui.wait_until("the theme tiles", |window, _, _| {
        is_visible(window, "appearance-dark")
    });
    ui.shot("tiles");

    open_palette(&mut ui, "change-dark-theme");
    assert_eq!(showing(&mut ui), ("rho Dark".to_owned(), ThemeMode::Dark));
    press(&mut ui, "down");
    ui.wait_until("the next theme shown", |_, cx, _| {
        Theme::global(cx).theme_name() == "rho Blue"
    });
    assert_eq!(
        saved(&mut ui).dark_theme,
        "rho Dark",
        "a preview saves nothing"
    );
    ui.shot("preview");

    press(&mut ui, "escape");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the palette closed", |window, _, _| {
        !is_visible(window, "command")
    });
    assert_eq!(showing(&mut ui), ("rho Dark".to_owned(), ThemeMode::Dark));
    ui.act(|window, _| {
        assert!(is_visible(window, "appearance-dark"), "settings stay open");
    });
    ui.shot("reverted");

    open_palette(&mut ui, "change-dark-theme");
    ui.act(|window, cx| window.input("tokyo", cx));
    press(&mut ui, "down");
    let (shown, _) = showing(&mut ui);
    assert!(shown.starts_with("Tokyo"), "a match is shown: {shown}");
    press(&mut ui, "enter");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the palette closed", |window, _, _| {
        !is_visible(window, "command")
    });
    assert_eq!(
        saved(&mut ui).dark_theme,
        shown,
        "Enter keeps the theme shown"
    );
    assert_eq!(showing(&mut ui).0, shown);
    let recent = ui.cx.update(|cx| RecentThemes::of(ThemeMode::Dark, cx));
    assert_eq!(
        recent.first().map(|theme| theme.name().to_string()),
        Some(shown.clone())
    );

    open_palette(&mut ui, "change-dark-theme");
    ui.act(|window, _| {
        let palette = window.find("command").bounds();
        let rows = window
            .find_all_by_label(&shown)
            .iter()
            .filter(|row| palette.contains(&row.bounds().center()))
            .count();
        assert_eq!(
            rows, 2,
            "{shown} is listed under Recent and among the dark themes"
        );
    });
    ui.shot("palette");
}

/// With Dark fixed, the Light palette shows the light themes on the window
/// while it's open, and keeping one switches to light mode; a tile picks
/// the mode.
#[test]
fn keeping_a_light_theme_in_dark_mode_switches_to_light() {
    let mut ui = Harness::start("themes-light", Script::default());
    open_settings(&mut ui);
    super::open_settings_page(&mut ui, "Appearance");
    open_palette(&mut ui, "change-light-theme");
    ui.wait_until("the saved light theme shown", |_, cx, _| {
        Theme::global(cx).mode == ThemeMode::Light
    });
    assert_eq!(saved(&mut ui).appearance, Appearance::Dark, "only shown");
    press(&mut ui, "down");
    let (shown, _) = showing(&mut ui);
    press(&mut ui, "enter");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the palette closed", |window, _, _| {
        !is_visible(window, "command")
    });
    let settings = saved(&mut ui);
    assert_eq!(settings.appearance, Appearance::Light);
    assert_eq!(settings.light_theme, shown);
    assert_eq!(showing(&mut ui), (shown, ThemeMode::Light));
    ui.shot("light");

    ui.click("appearance-dark");
    assert_eq!(saved(&mut ui).appearance, Appearance::Dark);
    assert_eq!(showing(&mut ui), ("rho Dark".to_owned(), ThemeMode::Dark));
}

/// Tab reaches a theme button, and it opens the palette. The shots show
/// its hover and focus, and the tiles in the smallest window.
#[test]
fn a_theme_button_takes_the_keyboard() {
    let mut ui = Harness::start("theme-tiles", Script::default());
    open_settings(&mut ui);
    super::open_settings_page(&mut ui, "Appearance");
    ui.wait_until("the theme tiles", |window, _, _| {
        is_visible(window, "appearance-dark")
    });

    let button = ui.bounds_of("change-dark-theme");
    ui.act(|window, cx| window.pointer_move(button.center(), None, cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("hover");

    // Ten presses from the settings search reach it; the bound only stops
    // a loop that never would.
    let reached = (0..40).any(|_| {
        let focused = ui.cx.update_window(ui.window, |_, window, _| {
            window.find("change-light-theme").focused()
        });
        let reached = focused.expect("window is open") == Some(true);
        if !reached {
            press(&mut ui, "tab");
        }
        reached
    });
    assert!(reached, "Tab reaches the Light theme button");
    ui.shot("focus");
    press(&mut ui, "space");
    ui.wait_until("the light palette", |window, _, _| {
        is_visible(window, "command")
    });
    assert_eq!(
        showing(&mut ui).1,
        ThemeMode::Light,
        "the palette shows a light theme"
    );
    press(&mut ui, "escape");
    ui.cx.advance_clock(Duration::from_secs(1));

    // The smallest window rho-ui allows (`window_min_size` in main.rs).
    ui.act(|window, cx| {
        window.resize(size(px(720.), px(480.)));
        window.bounds_changed(cx);
    });
    ui.shot("narrow");
}

mod custom;
