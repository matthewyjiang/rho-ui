//! Puts right what GPUI's web platform does with a key that also types in
//! the hidden text box it takes text from. Delete this, `keys.rs`'s
//! `browser_types` and `shortcut_amid_word`, the terminal's exception for Enter, and what
//! `web/index.html` does to that text box, each once `gpui-fast-web` handles
//! it itself; so too what `right_panel/browser/keyboard.rs` asks of that box,
//! its stand-in text, `is_up`, `end_composing` and `refill_box`, and
//! `drive.rs`'s `NAMELESS`.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    component::{input::AnyInputState, WindowExt as _},
    App, Entity, EntityInputHandler, Global, KeyDownEvent, Keystroke, Modifiers, PlatformInput,
    WeakFocusHandle, Window,
};
use wasm_bindgen::{closure::Closure, JsCast as _};

use super::files::{listen_to, page_app};
use crate::keys::shortcut_amid_word;

pub(super) fn init(cx: &mut App) {
    let shift = Rc::new(Cell::new(false));
    let heard = Rc::new(Cell::new(false));
    listen(Rc::clone(&shift), Rc::clone(&heard));
    give_shortcuts(Rc::clone(&heard), cx);
    keep_ended_words(cx);
    hear_typing(cx);
    cx.intercept_keystrokes(move |pressed, window, cx| {
        heard.set(true);
        if pressed.keystroke.key == "enter" && pressed.keystroke.key_char.is_none() {
            let mut keystroke = pressed.keystroke.clone();
            keystroke.modifiers.shift |= shift.get();
            enter(keystroke, window, cx);
        }
    })
    .detach();
}

/// What had the focus when the page last heard of it.
struct Focused(Option<WeakFocusHandle>);

impl Global for Focused {}

/// Tells the page when the focus has moved, for `web/index.html` to end a word
/// half composed: GPUI would have it go on in the next field. Called as the app
/// draws, which it does after each move.
pub(crate) fn follow_focus(window: &Window, cx: &mut App) {
    // Once drawn, as a view may take the focus as it draws, and the field
    // that lost it has then kept what it had of the word.
    window.defer(cx, |window, cx| {
        if !note_focus(window, cx) {
            return;
        }
        if let Some((page, moved)) = web_sys::window().zip(web_sys::Event::new("rho:field").ok()) {
            let _ = page.dispatch_event(&moved);
        }
    });
}

/// Notes what has the focus, and says whether that is news. Noted ahead of
/// [`follow_focus`], a move leaves a word half composed to go on there.
pub(super) fn note_focus(window: &Window, cx: &mut App) -> bool {
    let focused = window.focused(cx).map(|handle| handle.downgrade());
    let moved = cx
        .try_global::<Focused>()
        .is_none_or(|last| last.0 != focused);
    if moved {
        cx.set_global(Focused(focused));
    }
    moved
}

/// Has a field keep a word whose end GPUI didn't hear, or the next word would
/// replace it. GPUI hears none amid an update, as when a tap in the field has
/// it restart the keyboard, which ends the word.
fn keep_ended_words(cx: &App) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let app = cx.to_async();
    let on_end = Closure::<dyn Fn()>::new(move || {
        let app = app.clone();
        // Once the update is over, and before the browser's next event.
        wasm_bindgen_futures::spawn_local(async move {
            app.update(|cx| {
                let Some(window) = cx.windows().first().copied() else {
                    return;
                };
                let _ = window.update(cx, |_, window, cx| match window.focused_input(cx) {
                    Some(AnyInputState::Input(field)) => keep_marked(&field, window, cx),
                    Some(AnyInputState::Textarea(field)) => keep_marked(&field, window, cx),
                    Some(AnyInputState::Editor(field)) => keep_marked(&field, window, cx),
                    Some(AnyInputState::Otp(_)) | None => {}
                });
            });
        });
    });
    let on_end = on_end.into_js_value();
    // As the event bubbles, so after GPUI's own listener: ahead of it, this
    // would have GPUI drop the text that a word ends with.
    let listening =
        document.add_event_listener_with_callback("compositionend", on_end.unchecked_ref());
    if let Err(error) = listening {
        log::error!("rho-ui: a tap amid a word may lose it: {error:?}");
    }
}

/// Tells the app of what is typed with no key GPUI hears, by an input method
/// or an on-screen keyboard: as after a key, a link that waits gives way.
fn hear_typing(cx: &App) {
    let Some(page) = web_sys::window() else {
        return;
    };
    let app = cx.to_async();
    listen_to(&page, "beforeinput", move |_: web_sys::Event| {
        let app = app.clone();
        // Not amid an update, as in `keep_ended_words`.
        wasm_bindgen_futures::spawn_local(async move {
            app.update(|cx| {
                let window = cx.windows().first().copied();
                if let Some((window, app)) = window.zip(page_app(cx)) {
                    let _ = window.update(cx, |_, window, cx| {
                        app.update(cx, |app, cx| app.drop_restore(window, cx));
                    });
                }
            });
        });
    });
}

/// Makes what `field` has half composed its text, where the caret stays.
fn keep_marked<T: EntityInputHandler>(field: &Entity<T>, window: &mut Window, cx: &mut App) {
    field.update(cx, |field, cx| {
        if field.marked_text_range(window, cx).is_some() {
            field.unmark_text(window, cx);
        }
    });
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

/// Gives the app the shortcuts pressed while a word is composed, which GPUI
/// takes for the input method's: those in its text box that the app hasn't
/// `heard` once GPUI has had the key. A key elsewhere in the page, as in a
/// panel's field or the box that says it stopped, isn't the app's.
fn give_shortcuts(heard: Rc<Cell<bool>>, cx: &App) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let app = cx.to_async();
    let on_key =
        Closure::<dyn Fn(web_sys::KeyboardEvent)>::new(move |event: web_sys::KeyboardEvent| {
            let pressed_in = event.target().and_then(|on| on.dyn_into().ok());
            if !pressed_in.is_some_and(|on: web_sys::Element| {
                on.matches("body > textarea").unwrap_or_default()
            }) {
                return;
            }
            let held = Modifiers {
                control: event.ctrl_key(),
                alt: event.alt_key(),
                shift: event.shift_key(),
                platform: event.meta_key(),
                function: false,
            };
            let shortcut = shortcut_amid_word(&event.key(), event.key_code(), held);
            let Some(keystroke) = shortcut.filter(|_| !heard.get()) else {
                return;
            };
            let pressed = KeyDownEvent {
                keystroke,
                is_held: event.repeat(),
                prefer_character_input: false,
            };
            app.update(|cx| {
                let Some(window) = cx.windows().first().copied() else {
                    return;
                };
                let _ = window.update(cx, |_, window, cx| {
                    if !(window.dispatch_event(PlatformInput::KeyDown(pressed), cx)).propagate {
                        event.prevent_default();
                    }
                });
            });
        });
    let on_key = on_key.into_js_value();
    // As the event bubbles, so after GPUI's own listener.
    let listening = document.add_event_listener_with_callback("keydown", on_key.unchecked_ref());
    if let Err(error) = listening {
        log::error!("rho-ui: shortcuts won't work amid a word: {error:?}");
    }
}

/// Keeps `shift` to whether a keyboard's Shift is held with the last key, and
/// `heard` to whether the app got that key. An on-screen keyboard has no key
/// for Shift, and may set it to start a sentence.
fn listen(shift: Rc<Cell<bool>>, heard: Rc<Cell<bool>>) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let on_key =
        Closure::<dyn Fn(web_sys::KeyboardEvent)>::new(move |event: web_sys::KeyboardEvent| {
            heard.set(false);
            let key = event.key();
            shift.set(event.shift_key() && (shift.get() || key == "Shift"));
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
        log::error!("rho-ui: Shift+Enter won't start a line: {error:?}");
    }
}
