//! Which keys the app takes: Cmd or Ctrl by the computer the keyboard is
//! on, which for the web build is the browser's, and in a page only what
//! the browser leaves it.

use gpui_kit::{
    component::notification::Notification, App, KeyBinding, Keystroke, Modifiers, NoAction,
    OperatingSystem, PlatformTarget,
};

/// Whether shortcuts take Cmd, as on a Mac and on an iPad's or iPhone's
/// keyboard, rather than Ctrl. GPUI's `secondary-` and `is_mac` leave the
/// last two out.
pub(crate) fn mac_keys(cx: &App) -> bool {
    matches!(
        cx.platform_info().os,
        OperatingSystem::Mac | OperatingSystem::Ios
    )
}

/// Whether `modifiers` hold the shortcuts' own: Cmd or Ctrl ([`mac_keys`]).
pub(crate) fn main_modifier(modifiers: Modifiers, cx: &App) -> bool {
    if mac_keys(cx) {
        modifiers.platform
    } else {
        modifiers.control
    }
}

/// Whether the app runs in a browser, as rho-ui's web build does.
pub(crate) fn in_page(cx: &App) -> bool {
    cx.platform_info().target == PlatformTarget::Web
}

/// Whether the app runs in a browser's tab, where the browser keeps the
/// keys for tabs and windows, and a page never sees them. A page installed
/// as an app, in a window of its own, does.
pub(crate) fn in_tab(cx: &App) -> bool {
    in_page(cx) && !in_app_window()
}

#[cfg(target_family = "wasm")]
fn in_app_window() -> bool {
    // A tab gone full screen is still a tab.
    web_sys::window()
        .and_then(|window| {
            window
                .match_media("(display-mode: browser), (display-mode: fullscreen)")
                .ok()?
        })
        .is_some_and(|tab| !tab.matches())
}

#[cfg(not(target_family = "wasm"))]
fn in_app_window() -> bool {
    false
}

/// In a page, leaves the paste key in text fields to the browser, over
/// Kit's binding of it: the browser then hands the page what was copied,
/// where reading the clipboard asks the user first. Call it after
/// `gpui_kit::init`.
pub(crate) fn leave_paste_to_browser(cx: &mut App) {
    if in_page(cx) {
        let paste = if mac_keys(cx) { "cmd-v" } else { "ctrl-v" };
        cx.bind_keys([KeyBinding::new(paste, NoAction, Some("Input"))]);
    }
}

/// Says a menu's Paste failed: the browser didn't let the page read the
/// clipboard, which its own paste key doesn't need. One at a time.
pub(crate) fn couldnt_paste() -> Notification {
    struct CouldntPaste;
    Notification::error("Paste with the keyboard instead.")
        .title("Couldn't paste")
        .id::<CouldntPaste>()
}

/// A panel that sends every key it gets to what runs in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Panel {
    Terminal,
    Browser,
}

/// Whether `panel` lets `keystroke` go on to the browser the app runs in:
/// paste, reload, the address bar, tabs and windows. Never on the desktop.
/// Off a Mac, a shell's own Ctrl keys stay the terminal's, such as Ctrl+R
/// and Ctrl+L.
pub(crate) fn browser_keeps(keystroke: &Keystroke, panel: Panel, cx: &App) -> bool {
    if !in_page(cx) {
        return false;
    }
    let held = keystroke.modifiers;
    let key = keystroke.key.as_str();
    let letter = matches!(key, "v" | "r" | "l" | "t" | "n" | "w");
    let digit = matches!(key.as_bytes(), [b'1'..=b'9']);
    if mac_keys(cx) {
        let tab = matches!(key, "{" | "}") || (held.alt && matches!(key, "left" | "right"));
        return held.platform && !held.control && (letter || digit || tab || key == "q");
    }
    if key == "f5" {
        return panel == Panel::Browser;
    }
    if !held.control || held.alt || held.platform {
        return false;
    }
    let tab = matches!(key, "tab" | "pageup" | "pagedown");
    tab || match panel {
        Panel::Terminal => letter && held.shift,
        Panel::Browser => letter || digit,
    }
}

/// Whether the browser won't say when `keystroke`'s key comes up: on a Mac,
/// none does for a key released while Cmd is held.
pub(crate) fn loses_key_up(keystroke: &Keystroke, cx: &App) -> bool {
    in_page(cx) && mac_keys(cx) && keystroke.modifiers.platform
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::input::Paste;
    use gpui_kit::{Action, KeyContext, PlatformInfo, TestAppContext, TestDispatcher};

    use super::*;
    use crate::store::StateDb;

    /// The app with its keys, as in the browser of a computer running `os`.
    fn page_on(os: OperatingSystem) -> TestAppContext {
        let text_system = crate::ui_tests::text_system();
        let mut cx =
            TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text_system);
        cx.set_platform_info(PlatformInfo {
            os,
            target: PlatformTarget::Web,
        });
        cx.update(|cx| crate::init(cx, &StateDb::in_memory()));
        cx
    }

    fn key(source: &'static str) -> Keystroke {
        Keystroke::parse(source).expect("a keystroke")
    }

    /// The name of what `keys` do with the keyboard in `context`; `-` for
    /// nothing, which leaves them to the browser.
    fn does(keys: &'static str, context: &str, cx: &App) -> &'static str {
        let stack = ["Root", "RhoApp", context].map(|name| KeyContext::parse(name).expect(name));
        let keymap = cx.key_bindings();
        let (found, _) = keymap.borrow().bindings_for_input(&[key(keys)], &stack);
        let name = found.first().map_or("-", |found| found.action().name());
        name.rsplit("::").next().unwrap_or(name)
    }

    /// In a page, every layer's keys, Kit's and rho-ui's, are those of the
    /// computer its browser runs on, and the browser keeps paste, quit and
    /// the keys of its tabs.
    #[test]
    fn a_pages_keys_are_its_computers() {
        // Keys, where the keyboard is, and what they do on a Mac, on an
        // iPad, and elsewhere.
        let expected = [
            ("cmd-c", "Input", ["Copy", "-"]),
            ("ctrl-c", "Input", ["-", "Copy"]),
            ("cmd-c", "TextView", ["Copy", "-"]),
            ("ctrl-c", "TextView", ["-", "Copy"]),
            ("cmd-c", "Terminal", ["Copy", "-"]),
            ("ctrl-c", "Terminal", ["-", "-"]),
            ("ctrl-shift-c", "Terminal", ["-", "Copy"]),
            ("ctrl-a", "Input", ["MoveHome", "SelectAll"]),
            ("cmd-z", "Input", ["Undo", "-"]),
            ("cmd-enter", "List", ["Confirm", "-"]),
            ("ctrl-enter", "List", ["-", "Confirm"]),
            ("cmd-b", "Input", ["ToggleSidebar", "-"]),
            ("ctrl-b", "Input", ["MoveLeft", "ToggleSidebar"]),
            ("ctrl-b", "Terminal", ["-", "-"]),
            ("cmd-alt-∫", "Input", ["ToggleRightPanel", "-"]),
            ("cmd-v", "Input", ["-", "-"]),
            ("ctrl-v", "Input", ["-", "-"]),
            ("cmd-v", "Terminal", ["-", "-"]),
            ("ctrl-shift-v", "Terminal", ["-", "-"]),
            ("cmd-n", "Input", ["-", "-"]),
            ("ctrl-n", "Input", ["-", "-"]),
            ("cmd-q", "Input", ["-", "-"]),
            ("ctrl-q", "Input", ["-", "-"]),
            ("cmd-t", "Terminal", ["-", "-"]),
            ("ctrl-shift-t", "Terminal", ["-", "-"]),
            ("cmd-d", "Terminal", ["TerminalShortcut", "-"]),
            ("ctrl-shift-o", "Terminal", ["-", "TerminalShortcut"]),
        ];
        for (os, computer) in [
            (OperatingSystem::Mac, 0),
            (OperatingSystem::Ios, 0),
            (OperatingSystem::Linux, 1),
            (OperatingSystem::Windows, 1),
        ] {
            // Kit built on macOS has a Mac's keys everywhere, as no web
            // build does; `web_keys` has a test of its own there.
            if cfg!(target_os = "macos") && computer == 1 {
                continue;
            }
            page_on(os).update(|cx| {
                for (keys, context, actions) in expected {
                    let done = does(keys, context, cx);
                    assert_eq!(done, actions[computer], "{keys} in {context} on {os:?}");
                }
            });
        }
    }

    /// The binding Kit shows for an action, its last, reads as on a Mac in
    /// a Mac's browser, and a key the page doesn't take is shown nowhere.
    #[test]
    fn a_macs_browser_shows_macos_shortcuts() {
        let shown = |action: &dyn Action, cx: &App| {
            let keymap = cx.key_bindings();
            let keymap = keymap.borrow();
            let last = keymap.bindings_for_action(action).next_back();
            last.map(|last| last.keystrokes()[0].key().to_owned())
        };
        page_on(OperatingSystem::Mac).update(|cx| {
            assert_eq!(shown(&crate::SearchSessions, cx).as_deref(), Some("⇧⌘F"));
            assert_eq!(shown(&crate::ToggleRightPanel, cx).as_deref(), Some("⌥⌘B"));
            assert_eq!(shown(&Paste, cx).as_deref(), Some("⌘V"));
            assert_eq!(shown(&crate::NewSession, cx), None);
        });
    }

    /// The panels send what runs in them every key but the browser's own,
    /// and a shell keeps the Ctrl keys it reads.
    #[test]
    fn the_panels_leave_the_browser_its_keys() {
        // Keys, and whether the terminal and the browser panel let them go.
        let expected = [
            (OperatingSystem::Mac, "cmd-v", [true, true]),
            (OperatingSystem::Mac, "cmd-r", [true, true]),
            (OperatingSystem::Mac, "cmd-alt-left", [true, true]),
            (OperatingSystem::Mac, "cmd-z", [false, false]),
            (OperatingSystem::Mac, "ctrl-r", [false, false]),
            (OperatingSystem::Mac, "v", [false, false]),
            (OperatingSystem::Linux, "ctrl-shift-v", [true, true]),
            (OperatingSystem::Linux, "ctrl-v", [false, true]),
            (OperatingSystem::Linux, "ctrl-r", [false, true]),
            (OperatingSystem::Linux, "ctrl-c", [false, false]),
            (OperatingSystem::Linux, "f5", [false, true]),
        ];
        for (os, keys, lets_go) in expected {
            page_on(os).update(|cx| {
                let kept = [Panel::Terminal, Panel::Browser]
                    .map(|panel| browser_keeps(&key(keys), panel, cx));
                assert_eq!(kept, lets_go, "{keys} on {os:?}");
            });
        }
    }
}
