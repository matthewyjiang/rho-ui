//! The confirmation every question before a loss asks through, and the
//! button a dialog opens on.
//!
//! In any dialog Enter presses the button that has the keyboard: `init`
//! unbinds Kit's Enter, which would confirm the dialog from any of them,
//! Cancel too.

use std::{cell::Cell, rc::Rc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::{DialogEntrance, DialogFooter},
    ActiveTheme as _, FocusableExt as _, Icon, ThemeStyled as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, FocusHandle, IntoElement, ParentElement as _, SharedString, Styled as _, Window,
};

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
    pub(crate) fn ask(
        self,
        window: &mut Window,
        cx: &mut App,
        confirmed: impl FnOnce(&mut Window, &mut App) + 'static,
    ) {
        let cancel = cx.focus_handle();
        let opens_on = cancel.clone();
        let confirmed = Rc::new(Cell::new(Some(confirmed)));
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
                .entrance(DialogEntrance::Fade)
                .icon(Icon::new(self.icon).text_color(color))
                .title(self.title.clone())
                .description(self.consequence.clone())
                .footer(
                    DialogFooter::new()
                        .child(opened_on(cancel, &opens_on, window, cx))
                        .child(ok),
                )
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
