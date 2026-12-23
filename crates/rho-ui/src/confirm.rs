//! How dialogs open, the confirmation every question before a loss asks
//! through, and the button a dialog opens on.
//!
//! In any dialog Enter is the focused control's: it presses the button that
//! has the keyboard, and submits the field. Kit confirms a dialog on an
//! Enter its controls leave, which closes one without an `on_ok`, so each
//! dialog here opens with one that does nothing.

use std::{cell::Cell, rc::Rc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::{Dialog, DialogEntrance, DialogFooter, DialogId},
    window_paddings, ActiveTheme as _, FocusableExt as _, Icon, ThemeStyled as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, BoxShadow, Edges, FocusHandle, IntoElement, ParentElement as _, Pixels, SharedString,
    Styled, Window,
};

use crate::{keys, view_focus::leave_field};

/// Opens a dialog `build` lays out, which Enter in a field or on nothing
/// leaves open. Every dialog but a [`Confirmation`] opens through this.
#[expect(
    clippy::disallowed_methods,
    reason = "the one place that opens Kit's dialogs"
)]
pub(crate) fn open_dialog(
    window: &mut Window,
    cx: &mut App,
    build: impl Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static,
) -> DialogId {
    let over = window.has_active_dialog(cx);
    let tapped = keys::raises_keyboard(window, cx);
    leave_field(window, cx);
    let unopened = Rc::new(Cell::new(None));
    let opening = Rc::clone(&unopened);
    let id = window.open_dialog(cx, move |dialog, window, cx| {
        let dialog = build(dialog.on_ok(|_, _, _| false), window, cx);
        if let Some(itself) = opening.take() {
            keep_on_dialog(itself, window, cx);
        }
        dialog.when(over, |dialog| dims_below(dialog, window, cx))
    });
    if tapped {
        // Kit gives a dialog it opens the keyboard.
        unopened.set(window.focused(cx));
    }
    id
}

/// Leaves the keyboard on `itself`, the dialog that opens, where Kit would
/// move it on to the first control, often a search, which raises a phone's
/// keyboard. Not where the dialog chose a field itself, such as the one to
/// rename in: there the tap asked for it.
fn keep_on_dialog(itself: FocusHandle, window: &Window, cx: &mut App) {
    if !itself.is_focused(window) {
        return;
    }
    // Kit moves it once this frame is drawn, by a `defer` it asks for after
    // this one: the second goes after that.
    window.defer(cx, |window, cx| {
        window.defer(cx, move |window, cx| itself.focus(window, cx));
    });
}

/// Has `dialog`, opened over another, dim that one. GPUI Kit 1.1.0 draws a
/// dialog's backdrop under every dialog, so that it fades in (its #4497),
/// and one below a question would look as live as the question. Drop this
/// once Kit's backdrop covers the dialogs below again.
fn dims_below<D: Styled>(dialog: D, window: &Window, cx: &App) -> D {
    // A shadow, as it is drawn just under the dialog, takes no clicks, and
    // fades with it. It covers the window from wherever that is, so not where
    // the app draws the window's own shadow (GNOME on Wayland): that would
    // turn into a dark frame around the window.
    if window_paddings(window) != Edges::default() {
        return dialog;
    }
    let size = window.viewport_size();
    let mut dialog = dialog.shadow_xl();
    dialog.style().box_shadow.get_or_insert_default().push(
        BoxShadow::new(Pixels::ZERO, Pixels::ZERO, cx.theme().overlay)
            .spread_radius(size.width + size.height),
    );
    dialog
}

/// What confirming does, which its icon's and its button's colors say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stakes {
    /// Something is lost.
    Loss,
    /// Something changes, and nothing is lost.
    Change,
}

/// A question asked before something happens. It opens on Cancel, so Enter
/// straight away changes nothing; Tab reaches the button that confirms.
///
/// ```ignore
/// Confirmation {
///     icon: Lucide::Trash,
///     stakes: Stakes::Loss,
///     title: format!("Delete “{title}”?").into(),
///     consequence: "This can't be undone.".into(),
///     confirm: "Delete".into(),
/// }
/// .ask(window, cx, move |_, cx| delete(&id, cx));
/// ```
pub(crate) struct Confirmation {
    pub(crate) icon: Lucide,
    pub(crate) stakes: Stakes,
    pub(crate) title: SharedString,
    /// What is lost, or what happens.
    pub(crate) consequence: SharedString,
    /// The button that confirms: the title's verb.
    pub(crate) confirm: SharedString,
}

impl Confirmation {
    /// Asks over the window; `confirmed` runs once the user confirms and
    /// the dialog has closed.
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place that opens Kit's alert dialogs"
    )]
    pub(crate) fn ask(
        self,
        window: &mut Window,
        cx: &mut App,
        confirmed: impl FnOnce(&mut Window, &mut App) + 'static,
    ) {
        let cancel = cx.focus_handle();
        let opens_on = cancel.clone();
        let confirmed = Rc::new(Cell::new(Some(confirmed)));
        let over = window.has_active_dialog(cx);
        leave_field(window, cx);
        window.open_alert_dialog(cx, move |alert, window, cx| {
            let confirmed = Rc::clone(&confirmed);
            let (color, ok) = (cx.theme(), Button::new("confirm-ok"));
            let (color, ok) = match self.stakes {
                Stakes::Loss => (color.danger, ok.danger()),
                Stakes::Change => (color.primary, ok.primary()),
            };
            let ok = ok
                .label(self.confirm.clone())
                .on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    if let Some(confirmed) = confirmed.take() {
                        confirmed(window, cx);
                    }
                });
            let cancel = Button::new("confirm-cancel")
                .label("Cancel")
                .on_click(|_, window, cx| window.close_dialog(cx));
            alert
                .on_ok(|_, _, _| false)
                .entrance(DialogEntrance::Fade)
                .icon(Icon::new(self.icon).text_color(color))
                .title(self.title.clone())
                .description(self.consequence.clone())
                .footer(
                    DialogFooter::new()
                        .child(opened_on(cancel, &opens_on, window, cx))
                        .child(ok),
                )
                .when(over, |alert| dims_below(alert, window, cx))
        });
        cancel.focus(window, cx);
    }
}

/// `button` as the one its dialog opens on: `focus`, which the caller
/// focuses as it opens the dialog, is its keyboard focus, and it shows that
/// it has it however the dialog was opened. Kit rings a focused button only
/// after a key press, so one opened with the mouse wouldn't say what Enter
/// does.
pub(crate) fn opened_on(
    button: Button,
    focus: &FocusHandle,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let focused = focus.is_focused(window);
    let theme = cx.theme();
    // Around the button, as a button clips its children.
    div()
        .flex()
        .rounded(theme.radius)
        .child(
            button
                .track_focus(focus)
                .focus_ring(false)
                .when(focused, |button| button.border_color(theme.ring)),
        )
        .when(focused, |around| around.focus_ring_style(window, cx))
}
