//! GPUI Kit's keys, for a Mac's or an iPad's browser. Kit 1.2 picks its text
//! fields' keys and its Copy when it is compiled, so its web build has
//! Linux's wherever it runs.
//!
//! Delete this module, and its calls, once Kit picks them by
//! `App::platform_info`.

use gpui_kit::base::input::{
    AddCursorAbove, AddCursorBelow, Backspace, Copy, Cut, Delete, DeleteToBeginningOfLine,
    DeleteToEndOfLine, DeleteToNextWordEnd, DeleteToPreviousWordStart, Enter, Indent, MoveDown,
    MoveEnd, MoveHome, MoveLeft, MoveRight, MoveToEnd, MoveToNextWord, MoveToPreviousWord,
    MoveToStart, MoveUp, Outdent, Paste, Redo, Replace, Search, SelectAll, SelectToEnd,
    SelectToEndOfLine, SelectToNextWordEnd, SelectToPreviousWordStart, SelectToStart,
    SelectToStartOfLine, ShowCharacterPalette, SignatureHelpNext, SignatureHelpPrevious,
    ToggleCodeActions, Undo,
};
use gpui_kit::{App, KeyBinding, KeyBindingContextPredicate, Modifiers};

use crate::keys::{in_page, mac_keys};

/// The key context of Kit's text fields.
const INPUT: Option<&str> = Some("Input");

/// Gives Kit's keys their macOS set in a Mac's browser. Call it right after
/// `gpui_kit::init`, while the keymap holds Kit's bindings alone.
pub(crate) fn init(cx: &mut App) {
    if in_page(cx) && mac_keys(cx) {
        take_mac_keys(cx);
    }
}

/// Text fields differ by more than Cmd for Ctrl, but only in the keys held
/// with more than Shift, Shift+Delete and Shift+Insert: [`input_keys`]
/// takes their place. Elsewhere, what
/// Kit binds to Ctrl off a Mac, it binds to Cmd on one.
fn take_mac_keys(cx: &mut App) {
    let input = KeyBindingContextPredicate::Identifier("Input".into());
    let mut bindings = Vec::new();
    for binding in bound(cx) {
        let [key] = binding.keystrokes() else {
            bindings.push(binding);
            continue;
        };
        let held = *key.modifiers();
        if binding.predicate().as_deref() == Some(&input) {
            let cuts_or_pastes =
                held == Modifiers::shift() && matches!(key.key(), "delete" | "insert");
            if held.is_subset_of(&Modifiers::shift()) && !cuts_or_pastes {
                bindings.push(binding);
            }
        } else if held == Modifiers::control() {
            bindings.push(rebound(&binding, &format!("cmd-{}", key.key()), cx));
        } else {
            bindings.push(binding);
        }
    }
    bindings.extend(input_keys());
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
}

/// The keymap's bindings, in order.
fn bound(cx: &App) -> Vec<KeyBinding> {
    cx.key_bindings().borrow().bindings().cloned().collect()
}

/// `binding` on `keys` instead.
fn rebound(binding: &KeyBinding, keys: &str, cx: &App) -> KeyBinding {
    let action = binding.action().boxed_clone();
    KeyBinding::load(keys, action, binding.predicate(), false, None, cx)
        .expect("a key's name parses")
}

/// What Kit binds in its text fields on macOS to keys held with more than
/// Shift, and to Shift+Delete (`input/base/state.rs`).
fn input_keys() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("shift-delete", Delete, INPUT),
        KeyBinding::new("ctrl-h", Backspace, INPUT),
        KeyBinding::new("ctrl-backspace", Backspace, INPUT),
        KeyBinding::new("ctrl-d", Delete, INPUT),
        KeyBinding::new("cmd-backspace", DeleteToBeginningOfLine, INPUT),
        KeyBinding::new("ctrl-k", DeleteToEndOfLine, INPUT),
        KeyBinding::new("cmd-delete", DeleteToEndOfLine, INPUT),
        KeyBinding::new("alt-backspace", DeleteToPreviousWordStart, INPUT),
        KeyBinding::new("alt-delete", DeleteToNextWordEnd, INPUT),
        KeyBinding::new(
            "cmd-enter",
            Enter {
                secondary: true,
                shift: false,
            },
            INPUT,
        ),
        KeyBinding::new("ctrl-p", MoveUp, INPUT),
        KeyBinding::new("ctrl-n", MoveDown, INPUT),
        KeyBinding::new("alt-up", SignatureHelpPrevious, INPUT),
        KeyBinding::new("alt-down", SignatureHelpNext, INPUT),
        KeyBinding::new("ctrl-b", MoveLeft, INPUT),
        KeyBinding::new("ctrl-f", MoveRight, INPUT),
        KeyBinding::new("cmd-]", Indent, INPUT),
        KeyBinding::new("cmd-[", Outdent, INPUT),
        KeyBinding::new("cmd-alt-up", AddCursorAbove, INPUT),
        KeyBinding::new("cmd-alt-down", AddCursorBelow, INPUT),
        KeyBinding::new("ctrl-shift-a", SelectToStartOfLine, INPUT),
        KeyBinding::new("ctrl-shift-e", SelectToEndOfLine, INPUT),
        KeyBinding::new("shift-cmd-left", SelectToStartOfLine, INPUT),
        KeyBinding::new("shift-cmd-right", SelectToEndOfLine, INPUT),
        KeyBinding::new("alt-shift-left", SelectToPreviousWordStart, INPUT),
        KeyBinding::new("alt-shift-right", SelectToNextWordEnd, INPUT),
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, INPUT),
        KeyBinding::new("cmd-a", SelectAll, INPUT),
        KeyBinding::new("cmd-c", Copy, INPUT),
        KeyBinding::new("cmd-x", Cut, INPUT),
        KeyBinding::new("cmd-v", Paste, INPUT),
        KeyBinding::new("ctrl-a", MoveHome, INPUT),
        KeyBinding::new("cmd-left", MoveHome, INPUT),
        KeyBinding::new("ctrl-e", MoveEnd, INPUT),
        KeyBinding::new("cmd-right", MoveEnd, INPUT),
        KeyBinding::new("cmd-z", Undo, INPUT),
        KeyBinding::new("cmd-shift-z", Redo, INPUT),
        KeyBinding::new("cmd-up", MoveToStart, INPUT),
        KeyBinding::new("cmd-down", MoveToEnd, INPUT),
        KeyBinding::new("alt-left", MoveToPreviousWord, INPUT),
        KeyBinding::new("alt-right", MoveToNextWord, INPUT),
        KeyBinding::new("cmd-shift-up", SelectToStart, INPUT),
        KeyBinding::new("cmd-shift-down", SelectToEnd, INPUT),
        KeyBinding::new("cmd-.", ToggleCodeActions, INPUT),
        KeyBinding::new("cmd-f", Search, INPUT),
        KeyBinding::new("cmd-shift-f", Replace, INPUT),
    ]
}

/// Kit is right on macOS itself, so there it is what this module must match.
#[cfg(all(test, target_os = "macos"))]
mod tests {
    use gpui_kit::{TestAppContext, TestDispatcher};

    use super::*;

    /// Kit changing a key on macOS fails here rather than leaving a Mac's
    /// browser behind the desktop app.
    #[test]
    fn a_macs_browser_gets_kits_macos_keys() {
        let text_system = crate::ui_tests::text_system();
        let cx = TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text_system);
        cx.update(|cx| {
            gpui_kit::init(cx);
            let kits = bound(cx);
            take_mac_keys(cx);
            let mut ours = bound(cx);
            for kit in &kits {
                let same = ours.iter().position(|our| {
                    our.keystrokes() == kit.keystrokes()
                        && our.predicate() == kit.predicate()
                        && our.action().partial_eq(kit.action())
                });
                assert!(same.is_some(), "Kit binds {kit:?} on macOS");
                same.map(|at| ours.remove(at));
            }
            assert!(ours.is_empty(), "Kit doesn't bind these on macOS: {ours:?}");
        });
    }
}
