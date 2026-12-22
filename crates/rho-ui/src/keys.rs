//! What the app does with a key by the computer the keyboard is on, which
//! for the web build is the browser's.

use gpui_kit::{App, Keystroke, OperatingSystem, PlatformTarget};

/// Whether the browser has to type `keystroke`: it types a character
/// outside ASCII, such as `ö`, whose text GPUI's web platform leaves out.
/// Unless the key is taken, the text then comes as an input method's does.
/// Delete this once GPUI gives it.
pub(crate) fn browser_types(keystroke: &Keystroke, cx: &App) -> bool {
    let platform = cx.platform_info();
    if platform.target != PlatformTarget::Web || keystroke.key_char.is_some() {
        return false;
    }
    let mut key = keystroke.key.chars();
    let one = key.next().is_some_and(|first| !first.is_ascii()) && key.next().is_none();
    let held = keystroke.modifiers;
    // Option types characters on a Mac, and AltGr, held as Ctrl and Alt,
    // elsewhere.
    let types = match platform.os {
        OperatingSystem::Mac | OperatingSystem::Ios => !held.control,
        _ => held.control == held.alt,
    };
    one && types && !held.platform
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Keystroke, PlatformInfo, TestAppContext, TestDispatcher};

    use super::*;

    /// A letter the browser must type is one the terminal and the browser
    /// panel would otherwise drop, and any other key is still theirs.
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
}
