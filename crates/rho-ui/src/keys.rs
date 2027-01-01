//! Which keys the app takes: Cmd or Ctrl by the computer the keyboard is
//! on, which for the web build is the browser's, and in a page only what
//! the browser leaves it.

use std::time::Duration;

use gpui_kit::{
    component::{input::Paste, notification::Notification, tooltip::TooltipDefaults},
    App, FocusHandle, KeyBinding, Keystroke, Modifiers, NoAction, OperatingSystem, PlatformTarget,
    Window,
};

gpui_kit::actions!(projects, [AddProject]);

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

/// Makes a headless test's app a page: only GPUI's other test context can
/// set the platform.
#[cfg(test)]
pub(crate) struct AsPage;
#[cfg(test)]
impl gpui_kit::Global for AsPage {}

/// Whether the app runs in a browser, as rho-ui's web build does.
pub(crate) fn in_page(cx: &App) -> bool {
    #[cfg(test)]
    if cx.has_global::<AsPage>() {
        return true;
    }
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
    // Asked once, as the keys are bound: later, an app's window gone full
    // screen looks as a tab does.
    static IN_APP_WINDOW: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        web_sys::window()
            .and_then(|window| {
                window
                    .match_media("(display-mode: browser), (display-mode: fullscreen)")
                    .ok()?
            })
            .is_some_and(|tab| !tab.matches())
    });
    *IN_APP_WINDOW
}

#[cfg(not(target_family = "wasm"))]
fn in_app_window() -> bool {
    false
}

/// Whether a text field given the keyboard now would raise one on the
/// screen, over half of a phone's: in a page, after a tap, on a device used
/// with fingers. A tap on a field asks for that; any other doesn't.
pub(crate) fn raises_keyboard(window: &Window, cx: &App) -> bool {
    by_touch(cx) && window.last_input_was_touch()
}

/// Whether the person uses the page with fingers, on a device whose keyboard
/// is on its screen.
pub(crate) fn by_touch(cx: &App) -> bool {
    in_page(cx) && by_finger()
}

/// Kit's tooltips wait for a pointer to rest, which a finger never does: GPUI
/// has the pointer stay where the last tap was, and what a new layout puts
/// there would show its own. Kit turns them off only in a phone's own app.
/// Asked once, as the page starts, and so for a mouse on a tablet too.
pub(crate) fn no_tooltips_by_touch(cx: &mut App) {
    if by_touch(cx) {
        // Never, though a browser's timer takes no more than 24 days.
        let day = Duration::from_hours(24);
        TooltipDefaults::new().with_show_delay(day).install(cx);
    }
}

/// Whether the device is mostly used with fingers, as a laptop with a touch
/// screen isn't: GPUI's web platform raises a keyboard only then.
#[cfg(target_family = "wasm")]
pub(crate) fn by_finger() -> bool {
    thread_local! {
        // Kept, as `Room::of` asks many times a frame. It follows changes.
        static COARSE: Option<web_sys::MediaQueryList> = web_sys::window()
            .and_then(|window| window.match_media("(pointer: coarse)").ok()?);
    }
    COARSE.with(|coarse| {
        coarse
            .as_ref()
            .is_some_and(web_sys::MediaQueryList::matches)
    })
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn by_finger() -> bool {
    true
}

/// What to give the keyboard, for what the user may type next: `field`, or
/// the `view` it is in, where the field [`raises_keyboard`].
pub(crate) fn field_or_view(
    field: FocusHandle,
    view: &FocusHandle,
    window: &Window,
    cx: &App,
) -> FocusHandle {
    if raises_keyboard(window, cx) {
        view.clone()
    } else {
        field
    }
}

/// In a page, leaves the paste key in text fields to the browser, over
/// Kit's binding of it: the browser then hands the page what was copied,
/// where reading the clipboard asks the user first. A menu's Paste still
/// names the key, by a binding no keyboard can send. Call it after the
/// other bindings, as Kit shows an action's last.
pub(crate) fn leave_paste_to_browser(cx: &mut App) {
    if !in_page(cx) {
        return;
    }
    let (paste, shown) = if mac_keys(cx) {
        ("cmd-v", "⌘V->⌘V")
    } else {
        ("ctrl-v", "Ctrl+V->Ctrl+V")
    };
    cx.bind_keys([
        KeyBinding::new(paste, NoAction, Some("Input")),
        KeyBinding::new(shown, Paste, Some("Input")),
    ]);
    // Kit binds this one too, off a Mac.
    if !mac_keys(cx) {
        cx.bind_keys([KeyBinding::new("shift-insert", NoAction, Some("Input"))]);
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
/// paste, reload and the address bar, and in a tab, the keys for tabs and
/// windows; from the browser panel, also zoom, full screen (F11) and the
/// developer tools (F12), which are no use to a page far away. Never on the
/// desktop.
/// Off a Mac, a shell's own Ctrl keys stay the terminal's, such as Ctrl+R
/// and Ctrl+L.
pub(crate) fn browser_keeps(keystroke: &Keystroke, panel: Panel, cx: &App) -> bool {
    if !in_page(cx) {
        return false;
    }
    let held = keystroke.modifiers;
    let key = keystroke.key.as_str();
    let tab = in_tab(cx);
    let letter = matches!(key, "v" | "r" | "l") || (tab && matches!(key, "t" | "n" | "w"));
    let digit = tab && matches!(key.as_bytes(), [b'1'..=b'9']);
    let zoom = panel == Panel::Browser && matches!(key, "+" | "=" | "-" | "0");
    if matches!(key, "f11" | "f12") {
        return panel == Panel::Browser;
    }
    if mac_keys(cx) {
        let switch = matches!(key, "{" | "}") || (held.alt && matches!(key, "left" | "right"));
        let kept = letter || digit || zoom || (tab && switch) || matches!(key, "k" | "p" | "q");
        return held.platform && !held.control && kept;
    }
    if key == "f5" {
        return panel == Panel::Browser;
    }
    if !held.control || held.alt || held.platform {
        return false;
    }
    let switch = tab && matches!(key, "tab" | "pageup" | "pagedown");
    switch
        || match panel {
            Panel::Terminal => letter && held.shift,
            Panel::Browser => letter || digit || zoom,
        }
}

/// Whether the browser won't say when `keystroke`'s key comes up: on a Mac,
/// none does for a key released while Cmd is held.
pub(crate) fn loses_key_up(keystroke: &Keystroke, cx: &App) -> bool {
    in_page(cx) && mac_keys(cx) && keystroke.modifiers.platform
}

/// Whether the browser has to type `keystroke`: it types a character
/// outside ASCII, such as `ö`, whose text GPUI's web platform leaves out.
/// Unless the key is taken, the text then comes as an input method's does.
/// Delete it with `web/typing.rs`.
pub(crate) fn browser_types(keystroke: &Keystroke, cx: &App) -> bool {
    if !in_page(cx) || keystroke.key_char.is_some() {
        return false;
    }
    let held = keystroke.modifiers;
    // Option types characters on a Mac, and AltGr, held as Ctrl and Alt,
    // elsewhere.
    let types = if mac_keys(cx) {
        !held.control
    } else {
        held.control == held.alt
    };
    // A key that types nothing has an ASCII name, such as `left`.
    !keystroke.key.is_ascii() && types && !held.platform
}

/// The text `keystroke` writes, if it writes any: a shortcut doesn't, nor do
/// Enter, Tab, Escape and the arrows.
pub(crate) fn written(keystroke: &Keystroke, cx: &App) -> Option<String> {
    let held = keystroke.modifiers;
    if browser_types(keystroke, cx) {
        // GPUI names the key in lowercase. With Caps Lock on, a first
        // letter comes out small.
        let key = &keystroke.key;
        return Some(if held.shift {
            key.to_uppercase()
        } else {
            key.clone()
        });
    }
    // Off a Mac, a page has AltGr as Ctrl and Alt, and Alt alone is the
    // browser's.
    let shortcut = if in_page(cx) && !mac_keys(cx) {
        held.control != held.alt
    } else {
        held.control
    };
    if shortcut || held.platform || held.function {
        return None;
    }
    let text = keystroke.key_char.as_ref()?;
    (!text.is_empty() && !text.chars().any(char::is_control)).then(|| text.clone())
}

/// The shortcut that a browser's `keydown` is while a word is composed, when
/// GPUI's web platform leaves every key to the input method. `None` for a key
/// that is the input method's. Delete it with `web/typing.rs`.
#[cfg(any(target_family = "wasm", test))]
pub(crate) fn shortcut_amid_word(
    key: &str,
    key_code: u32,
    mut held: Modifiers,
) -> Option<Keystroke> {
    /// The `KeyboardEvent.keyCode` of a key an input method took.
    const TAKEN: u32 = 229;
    // Such as Ctrl+N, down an input method's list of words.
    let is_shortcut = held.platform || (held.control && key_code != TAKEN);
    // Enter would send the unfinished text.
    let is_other = matches!(
        key,
        "Enter" | "Control" | "Shift" | "Alt" | "Meta" | "CapsLock" | "Process"
    );
    if !is_shortcut || is_other {
        return None;
    }
    // As GPUI names keys, and leaves Shift out of one it changed.
    let mut key = key.to_lowercase();
    if let Some(arrow) = key.strip_prefix("arrow") {
        key = arrow.to_owned();
    } else if key == " " {
        "space".clone_into(&mut key);
    } else if key.chars().count() == 1 && key.to_uppercase() == key {
        held.shift = false;
    }
    Some(Keystroke {
        modifiers: held,
        key,
        key_char: None,
    })
}

#[cfg(test)]
mod tests {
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
            ("cmd-c", "StoppedTerminal", ["Copy", "-"]),
            ("ctrl-shift-c", "StoppedTerminal", ["-", "Copy"]),
            ("ctrl-a", "Input", ["MoveHome", "SelectAll"]),
            ("cmd-z", "Input", ["Undo", "-"]),
            ("cmd-enter", "List", ["Confirm", "-"]),
            ("ctrl-enter", "List", ["-", "Confirm"]),
            ("cmd-b", "Input", ["ToggleSidebar", "-"]),
            ("ctrl-b", "Input", ["MoveLeft", "ToggleSidebar"]),
            ("ctrl-b", "Terminal", ["-", "-"]),
            ("cmd-f", "Input", ["Search", "-"]),
            ("ctrl-f", "Input", ["MoveRight", "Search"]),
            ("cmd-shift-f", "Input", ["SearchSessions", "-"]),
            ("ctrl-shift-f", "Input", ["-", "SearchSessions"]),
            ("ctrl-h", "Input", ["Backspace", "Replace"]),
            ("cmd-s", "Terminal", ["SaveFile", "-"]),
            ("ctrl-s", "Terminal", ["-", "-"]),
            ("cmd-alt-∫", "Input", ["ToggleRightPanel", "-"]),
            ("cmd-v", "Input", ["-", "-"]),
            ("ctrl-v", "Input", ["-", "-"]),
            ("shift-insert", "Input", ["-", "-"]),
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

    /// Only a tap in a page keeps the keyboard out of a field: a key, a
    /// mouse, and a tap on the desktop's touch screen put it there.
    #[test]
    fn a_tap_in_a_page_leaves_the_field_alone() {
        use gpui_kit::{Empty, InputEvent as _, KeyDownEvent, MouseMoveEvent, TouchEvent};
        let touch = || TouchEvent::default().to_platform_input();
        let mouse = || MouseMoveEvent::default().to_platform_input();
        let press = || {
            KeyDownEvent {
                keystroke: key("tab"),
                is_held: false,
                prefer_character_input: false,
            }
            .to_platform_input()
        };
        let (web, native) = (PlatformTarget::Web, PlatformTarget::Native);
        for (target, input, in_field) in [
            (web, touch(), false),
            (web, mouse(), true),
            (web, press(), true),
            (native, touch(), true),
        ] {
            let mut cx = page_on(OperatingSystem::Ios);
            let os = OperatingSystem::Ios;
            cx.set_platform_info(PlatformInfo { os, target });
            let case = format!("{input:?} on {target:?}");
            let (_, cx) = cx.add_window_view(|_, _| Empty);
            cx.update(|window, cx| {
                window.dispatch_event(input, cx);
                let (field, view) = (cx.focus_handle(), cx.focus_handle());
                let to = field_or_view(field.clone(), &view, window, cx);
                assert!(to == if in_field { field } else { view }, "{case}");
            });
        }
    }

    /// Kit shows an action's last binding: the key's own name, not what
    /// Option types with it; paste's, though the browser keeps that key; and
    /// nothing for a key the page doesn't take.
    #[test]
    fn a_page_shows_its_computers_shortcuts() {
        let shown = |action: &dyn Action, cx: &App| {
            let keymap = cx.key_bindings();
            let keymap = keymap.borrow();
            let last = keymap.bindings_for_action(action).next_back();
            last.map(|last| last.keystrokes()[0].key().to_owned())
        };
        page_on(OperatingSystem::Mac).update(|cx| {
            // Not the ∫ that Option+B types.
            assert_eq!(shown(&crate::ToggleRightPanel, cx).as_deref(), Some("b"));
            assert_eq!(shown(&Paste, cx).as_deref(), Some("⌘V"));
            assert_eq!(shown(&crate::NewSession, cx), None);
        });
        page_on(OperatingSystem::Linux).update(|cx| {
            assert_eq!(shown(&Paste, cx).as_deref(), Some("Ctrl+V"));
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
            (OperatingSystem::Mac, "cmd-p", [true, true]),
            (OperatingSystem::Mac, "cmd-alt-left", [true, true]),
            (OperatingSystem::Mac, "cmd-z", [false, false]),
            (OperatingSystem::Mac, "ctrl-r", [false, false]),
            (OperatingSystem::Mac, "v", [false, false]),
            (OperatingSystem::Mac, "cmd-=", [false, true]),
            (OperatingSystem::Mac, "cmd-0", [false, true]),
            (OperatingSystem::Mac, "ctrl-0", [false, false]),
            (OperatingSystem::Mac, "f12", [false, true]),
            (OperatingSystem::Linux, "ctrl-shift-v", [true, true]),
            (OperatingSystem::Linux, "ctrl-v", [false, true]),
            (OperatingSystem::Linux, "ctrl-r", [false, true]),
            (OperatingSystem::Linux, "ctrl-p", [false, false]),
            (OperatingSystem::Linux, "ctrl-c", [false, false]),
            (OperatingSystem::Linux, "ctrl-tab", [true, true]),
            (OperatingSystem::Linux, "f5", [false, true]),
            (OperatingSystem::Linux, "f11", [false, true]),
            (OperatingSystem::Linux, "f12", [false, true]),
            (OperatingSystem::Linux, "ctrl-shift-+", [false, true]),
            (OperatingSystem::Linux, "ctrl-=", [false, true]),
            (OperatingSystem::Linux, "ctrl--", [false, true]),
            (OperatingSystem::Linux, "ctrl-0", [false, true]),
            (OperatingSystem::Linux, "0", [false, false]),
            (OperatingSystem::Linux, "ctrl-f", [false, false]),
            (OperatingSystem::Linux, "ctrl-s", [false, false]),
        ];
        for (os, keys, lets_go) in expected {
            page_on(os).update(|cx| {
                let kept = [Panel::Terminal, Panel::Browser]
                    .map(|panel| browser_keeps(&key(keys), panel, cx));
                assert_eq!(kept, lets_go, "{keys} on {os:?}");
            });
        }
    }

    /// A character the browser must type is one the browser panel would
    /// otherwise drop, and the terminal might too, or send with Esc before
    /// it. Any other key is still theirs.
    #[test]
    fn the_browser_types_what_gpui_has_no_text_for() {
        let text_system = crate::ui_tests::text_system();
        let mut cx =
            TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text_system);
        let (mac, linux) = (OperatingSystem::Mac, OperatingSystem::Linux);
        let (web, native) = (PlatformTarget::Web, PlatformTarget::Native);
        for (os, target, keys, expected) in [
            (linux, web, "ö", true),
            (linux, web, "shift-ж", true),
            // GPUI lowercases a Turkish İ to an i and a dot.
            (linux, web, "shift-i\u{307}", true),
            (linux, web, "ctrl-alt-€", true),
            (linux, web, "ctrl-ж", false),
            (linux, web, "alt-ж", false),
            (linux, web, "left", false),
            (linux, web, "o", false),
            (mac, web, "alt-ß", true),
            (mac, web, "cmd-alt-∫", false),
            (linux, native, "ö", false),
        ] {
            cx.set_platform_info(PlatformInfo { os, target });
            let keystroke = Keystroke::parse(keys).expect("a keystroke");
            let types = cx.update(|cx| browser_types(&keystroke, cx));
            assert_eq!(types, expected, "{keys} on {os:?}, {target:?}");
        }
    }

    /// A first letter counts in every alphabet, though GPUI gives a page no
    /// text for one outside ASCII; a key that moves or confirms never does.
    #[test]
    fn only_a_key_that_writes_counts() {
        let (mac, linux) = (OperatingSystem::Mac, OperatingSystem::Linux);
        for (os, keys, text) in [
            (mac, "a->a", Some("a")),
            (mac, "shift-a->A", Some("A")),
            (mac, "ö", Some("ö")),
            (mac, "shift-ж", Some("Ж")),
            (mac, "alt-ß", Some("ß")),
            (mac, "space-> ", Some(" ")),
            (linux, "ctrl-alt-q->@", Some("@")),
            (linux, "alt-f->f", None),
            (linux, "ctrl-ж", None),
            (mac, "ctrl-a->a", None),
            (mac, "cmd-a->a", None),
            (mac, "enter->\n", None),
            (mac, "tab->\t", None),
            (mac, "escape", None),
            (mac, "left", None),
        ] {
            let cx = page_on(os);
            let keystroke = Keystroke::parse(keys).expect("a keystroke");
            let written = cx.update(|cx| written(&keystroke, cx));
            assert_eq!(written.as_deref(), text, "{keys} on {os:?}");
        }
    }

    /// While composing, Enter is the input method's whatever is held with
    /// it, or it would send the unfinished text; other shortcuts are the
    /// app's, unless the input method took them.
    #[test]
    fn an_input_method_leaves_the_app_its_shortcuts() {
        for (key, key_code, held, shortcut) in [
            ("Enter", 229, "a", None),
            ("Enter", 229, "cmd-a", None),
            ("Enter", 13, "ctrl-a", None),
            ("a", 229, "a", None),
            ("F", 229, "cmd-shift-a", Some("cmd-shift-f")),
            ("b", 66, "ctrl-a", Some("ctrl-b")),
            ("ArrowUp", 38, "ctrl-a", Some("ctrl-up")),
            ("?", 191, "ctrl-shift-a", Some("ctrl-?")),
            ("n", 229, "ctrl-a", None),
            ("Control", 17, "ctrl-a", None),
        ] {
            let held = Keystroke::parse(held).expect("a key").modifiers;
            let expected = shortcut.map(|keys| Keystroke::parse(keys).expect("a key"));
            let given = shortcut_amid_word(key, key_code, held);
            assert_eq!(given, expected, "{key} {key_code}, {held:?}");
        }
    }
}
