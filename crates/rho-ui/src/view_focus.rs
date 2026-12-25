//! Where a session or a draft keeps the keyboard when none of its fields
//! has it, and what keeps the rest of a half-typed secret out of a message.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    component::{
        input::{InputState, TextareaState},
        WindowExt as _,
    },
    div, App, Div, Entity, EntityId, EntityInputHandler as _, FocusHandle, Focusable as _, Global,
    InteractiveElement as _, KeyDownEvent, Styled as _, Subscription, WeakFocusHandle, Window,
};

use crate::keys;

gpui_kit::actions!(
    view_focus,
    [
        /// Move to the field a first letter goes to, as an input method
        /// starts a word. The web build sends it; no key does.
        StartWord
    ]
);

/// A view's own focus, in two places: one where what is typed reaches
/// nothing, and one that waits for the first letter of its message.
pub(crate) struct ViewFocus {
    quiet: FocusHandle,
    waiting: FocusHandle,
    message: Entity<TextareaState>,
    /// Keep the rest of a [`HalfTyped`] secret out of the message.
    _guards: [Subscription; 3],
}

/// The secret box last typed in, from when it holds text until it is saved
/// or emptied, or the user asks for a message box. Outlives the box: the
/// user may be typing on as a dialog closes or a session goes.
#[derive(Default)]
struct HalfTyped(Option<EntityId>);

impl Global for HalfTyped {}

/// Has the rest of a secret half typed in `secret` go on in no message,
/// however the box loses the keyboard. Every masked box needs it.
pub(crate) fn guard_secret(secret: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    window
        .observe(secret, cx, |secret, window, cx| {
            let (id, input) = (secret.entity_id(), secret.read(cx));
            let empty = input.value().is_empty();
            let focused = input.focus_handle(cx).is_focused(window);
            let half_typed = &mut cx.default_global::<HalfTyped>().0;
            if !empty && focused {
                *half_typed = Some(id);
            } else if empty && *half_typed == Some(id) {
                *half_typed = None;
            }
        })
        .detach();
}

/// Whether what the user types may be the rest of a half-typed secret, so
/// nothing may take the keyboard by itself.
pub(crate) fn secret_half_typed(cx: &App) -> bool {
    cx.try_global::<HalfTyped>()
        .is_some_and(|half_typed| half_typed.0.is_some())
}

/// What the user types next is no secret's rest: they saved it in a box
/// that keeps its text, or asked for a message box.
pub(crate) fn secret_over(cx: &mut App) {
    cx.default_global::<HalfTyped>().0 = None;
}

/// Each view's message box, and where the view waits for its next letter.
#[derive(Default)]
struct MessageBoxes(Vec<(WeakFocusHandle, WeakFocusHandle)>);

impl Global for MessageBoxes {}

impl ViewFocus {
    /// The focus of a view whose messages are written in `message`.
    pub(crate) fn new(message: Entity<TextareaState>, window: &mut Window, cx: &mut App) -> Self {
        let (quiet, waiting) = (cx.focus_handle(), cx.focus_handle());
        let field = message.focus_handle(cx).downgrade();
        let boxes = &mut cx.default_global::<MessageBoxes>().0;
        // A draft kept from a closed view comes back in another.
        boxes.retain(|(other, _)| *other != field && other.upgrade().is_some());
        boxes.push((field, waiting.downgrade()));
        let tabbed = Rc::new(Cell::new(false));
        let [on_box, on_waiting] = [message.focus_handle(cx), waiting.clone()].map(|on_message| {
            let (quiet, tabbed) = (quiet.clone(), Rc::clone(&tabbed));
            window.on_focus_in(&on_message, cx, move |window, cx| {
                if tabbed.get() && window.last_input_was_keyboard() {
                    // The user asked for it.
                    secret_over(cx);
                } else if secret_half_typed(cx) {
                    window.focus(&quiet, cx);
                }
            })
        });
        let keys = cx.intercept_keystrokes({
            let quiet = quiet.clone();
            move |pressed, window, cx| {
                tabbed.set(pressed.keystroke.key == "tab");
                // The frame that showed the message box with the keyboard
                // would still have it take this key's text. In a page
                // Ctrl+Alt may be AltGr or a shortcut, which runs after this.
                if quiet.is_focused(window)
                    && !pressed.keystroke.modifiers.control
                    && secret_half_typed(cx)
                    && keys::written(&pressed.keystroke, cx).is_some()
                {
                    cx.stop_propagation();
                }
            }
        });
        Self {
            quiet,
            waiting,
            message,
            _guards: [on_box, on_waiting, keys],
        }
    }

    /// The view itself, which must track it: its shortcuts and the app's
    /// work there, and what is typed reaches nothing.
    pub(crate) fn quiet(&self) -> &FocusHandle {
        &self.quiet
    }

    /// Where the keyboard goes for a message: its box, or after a tap in a
    /// page, which would raise a phone's keyboard, where a tablet's own
    /// keyboard can start one ([`Self::first_letter`]); or nowhere, for the
    /// rest of a secret.
    pub(crate) fn for_message(&self, window: &Window, cx: &App) -> FocusHandle {
        if secret_half_typed(cx) {
            return self.quiet.clone();
        }
        keys::field_or_view(self.message.focus_handle(cx), &self.waiting, window, cx)
    }

    /// Whether what the user types goes in the message: its box has the
    /// keyboard, or the view waits for its next letter. Where it doesn't, it
    /// may be a key or a secret, whose rest must not go on in a message.
    pub(crate) fn on_message(&self, window: &Window, cx: &App) -> bool {
        self.waiting.is_focused(window) || self.message.focus_handle(cx).is_focused(window)
    }

    /// Whether nothing in the view has the keyboard, so the user writes
    /// nothing.
    pub(crate) fn is_idle(&self, window: &Window, cx: &App) -> bool {
        window
            .focused(cx)
            .is_none_or(|focus| focus == self.quiet || focus == self.waiting)
    }

    /// After a tap in a page that nothing in the view took, has the keyboard
    /// wait for the message's next letter, where a click leaves it with the
    /// view. Only if the message had it ([`Self::on_message`]).
    pub(crate) fn tapped(&self, window: &mut Window, cx: &mut App) {
        if self.on_message(window, cx)
            && keys::raises_keyboard(window, cx)
            && !window.default_prevented()
        {
            window.focus(&self.waiting, cx);
            // Or the view would take it.
            window.prevent_default();
        }
    }

    /// Whether the keyboard is in the view.
    pub(crate) fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        // `contains_focused` reads the last painted frame, which a view
        // opened this frame isn't in yet, so what it opens on counts too.
        self.quiet.contains_focused(window, cx) || self.on_message(window, cx)
    }

    /// Goes in the view: with the keyboard waiting there, the first key that
    /// writes text writes it in the message box, which takes the keyboard,
    /// unless the box takes no text now.
    pub(crate) fn first_letter(&self) -> Div {
        let (message, word) = (self.message.clone(), self.message.clone());
        // Without a size, so no click focuses it.
        div()
            .absolute()
            .size_0()
            .track_focus(&self.waiting)
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let Some(text) = keys::written(&event.keystroke, cx) else {
                    return;
                };
                if !message.read(cx).is_editable() {
                    return;
                }
                message.update(cx, |input, cx| {
                    input.replace_text_in_range(None, &text, window, cx);
                });
                window.focus(&message.focus_handle(cx), cx);
                // Or the browser's key would be written once more.
                cx.stop_propagation();
            })
            .on_action(move |_: &StartWord, window, cx| {
                if word.read(cx).is_editable() {
                    window.focus(&word.focus_handle(cx), cx);
                }
            })
    }
}

/// Before a tap in a page opens something that takes the keyboard, takes it
/// from the field that has it: GPUI Kit would give it back to the field as
/// that closes, which [`keys::raises_keyboard`]. A message box leaves it
/// waiting for the message's next letter; another field may hold a secret,
/// whose rest must not go on in a message.
pub(crate) fn leave_field(window: &mut Window, cx: &mut App) {
    if !keys::raises_keyboard(window, cx) || !window.has_focused_input(cx) {
        return;
    }
    let waiting = window.focused(cx).and_then(|field| {
        let boxes = &cx.try_global::<MessageBoxes>()?.0;
        let (_, waiting) = boxes.iter().find(|(message, _)| *message == field)?;
        waiting.upgrade()
    });
    match waiting {
        Some(waiting) => window.focus(&waiting, cx),
        None => window.blur(cx),
    }
}

/// Has a press on what `around` holds leave the field ([`leave_field`]),
/// ahead of what the press opens.
pub(crate) fn leave_field_on_press(around: Div) -> Div {
    around.capture_any_mouse_down(|_, window, cx| leave_field(window, cx))
}
