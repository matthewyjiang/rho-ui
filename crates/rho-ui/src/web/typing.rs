//! Puts right what GPUI's web platform does with a key that also types in
//! the hidden text box it takes text from. Delete this, `keys.rs`'s
//! `browser_types` and the terminal's exception for Enter, once
//! `gpui-pre-web` handles these itself.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{App, KeyDownEvent, Keystroke, PlatformInput, Window};
use wasm_bindgen::{closure::Closure, JsCast as _};

/// The `KeyboardEvent.keyCode` of a key an input method took.
const TAKEN_BY_INPUT_METHOD: u32 = 229;

pub(super) fn init(cx: &mut App) {
    let shift = Rc::new(Cell::new(false));
    listen(Rc::clone(&shift));
    cx.intercept_keystrokes(move |pressed, window, cx| {
        if pressed.keystroke.key == "enter" && pressed.keystroke.key_char.is_none() {
            let mut keystroke = pressed.keystroke.clone();
            keystroke.modifiers.shift |= shift.get();
            enter(keystroke, window, cx);
        }
    })
    .detach();
}

/// Gives the app one Enter for one press, the one it gets on macOS, in
/// place of what GPUI makes of the browser's: the key, which has
/// no text, so GPUI Kit's questions take it for an input method's; then
/// the line break the text box asks for, as an Enter without its Shift.
/// Taking the key stops the text box asking. With a touch screen GPUI skips
/// the key, as an on-screen keyboard may not send one, and only the line
/// break comes.
fn enter(mut keystroke: Keystroke, window: &Window, cx: &mut App) {
    cx.stop_propagation();
    keystroke.key_char = Some("\n".to_owned());
    let event = web_sys::window().map(|window| window.event());
    let is_held = event
        .and_then(|event| event.dyn_into::<web_sys::KeyboardEvent>().ok())
        .is_some_and(|event| event.repeat());
    // Within the browser's event still, so a copy or a link it leads to is
    // the user's doing.
    window.defer(cx, move |window, cx| {
        let pressed = KeyDownEvent {
            keystroke,
            is_held,
            prefer_character_input: false,
        };
        window.dispatch_event(PlatformInput::KeyDown(pressed), cx);
    });
}

/// Keeps from the app the keys an input method takes, such as the Enter
/// that picks a word, which would send the message as it stands; and keeps
/// `shift` to whether a keyboard's Shift is held with the last key. An
/// on-screen keyboard has no key for it, and may set it to start a
/// sentence.
fn listen(shift: Rc<Cell<bool>>) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let on_key =
        Closure::<dyn Fn(web_sys::KeyboardEvent)>::new(move |event: web_sys::KeyboardEvent| {
            let key = event.key();
            shift.set(event.shift_key() && (shift.get() || key == "Shift"));
            // Safari ends the composition before the key that ended it,
            // which only its code then tells. Android's keyboards give
            // every key that code, and no name.
            let took = event.key_code() == TAKEN_BY_INPUT_METHOD && key != "Unidentified";
            // A shortcut is the app's still, whatever is being composed, but
            // not one with Enter: that would send the unfinished text.
            let shortcut = key != "Enter" && (event.meta_key() || (event.ctrl_key() && !took));
            if (event.is_composing() || took) && !shortcut {
                event.stop_propagation();
            }
        });
    let on_key = on_key.into_js_value();
    // Ahead of GPUI's own listener, which is on an element inside.
    let ahead = true;
    let listening = document.add_event_listener_with_callback_and_bool(
        "keydown",
        on_key.unchecked_ref(),
        ahead,
    );
    if let Err(error) = listening {
        log::error!("rho-ui: input methods won't work: {error:?}");
    }
}
