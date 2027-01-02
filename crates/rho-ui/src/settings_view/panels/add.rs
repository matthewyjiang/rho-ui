//! Add…: a dialog over Settings that clones a panel's git repository. It may
//! be closed meanwhile; the clone goes on, and says so if it fails.

use std::cell::Cell;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::{DialogEntrance, DialogFooter},
    h_flex,
    input::{Input, InputEvent, InputState},
    spinner::Spinner,
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window,
};
use rho_ui_core::panel::PanelChange;

use crate::{design::space, failure, panels::Panels};

/// The dialog's width, in rems so it follows the UI scale: Add plugin's.
const WIDTH_REMS: f32 = 34.;

enum Phase {
    /// Being filled in; why the last try failed, if it did.
    Editing(Option<SharedString>),
    Adding,
}

struct AddPanel {
    /// The machine, as a sentence names it.
    on: String,
    url: Entity<InputState>,
    phase: Phase,
    /// Whether the dialog closed, so a late answer doesn't close another.
    closed: bool,
    _edits: Subscription,
}

/// Opens the dialog, its field focused, to add a panel `on` a machine.
pub(super) fn open(on: &str, window: &mut Window, cx: &mut App) {
    let url = cx.new(|cx| InputState::new(window, cx).placeholder("https://github.com/owner/repo"));
    let view = cx.new(|cx| AddPanel {
        on: on.to_owned(),
        url: url.clone(),
        phase: Phase::Editing(None),
        closed: false,
        _edits: cx.subscribe_in(&url, window, |this: &mut AddPanel, _, event, window, cx| {
            match event {
                InputEvent::Change => {
                    this.phase = Phase::Editing(None);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.submit(window, cx),
                _ => {}
            }
        }),
    });
    let title = SharedString::from(format!("Add panel on {on}"));
    let initial_focus = Cell::new(true);
    crate::confirm::open_dialog(window, cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            url.focus_handle(cx).focus(window, cx);
        }
        let closing = view.downgrade();
        let dialog = dialog
            .entrance(DialogEntrance::Fade)
            .w(window.rem_size() * WIDTH_REMS)
            .on_close(move |_, _, cx| {
                let _ = closing.update(cx, |this, _| this.closed = true);
            });
        crate::confirm::titled(dialog, title.clone(), view.clone())
    });
}

impl AddPanel {
    fn submit(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let url = self.url.read(cx).value().trim().to_owned();
        if url.is_empty() || matches!(self.phase, Phase::Adding) {
            return;
        }
        self.phase = Phase::Adding;
        cx.notify();
        let added = Panels::change(PanelChange::Add { url }, cx);
        // Kit drops the dialog's content once it closes; the clone still
        // answers to it, to say if it failed.
        let view = cx.entity();
        cx.spawn_in(window, async move |_, cx| {
            let added = added.await;
            let _ = view.update_in(cx, |this, window, cx| {
                match added {
                    Ok(_) if this.closed => {}
                    Ok(_) => this.close(window, cx),
                    Err(why) if this.closed => {
                        failure::tell("Couldn't add the panel", why, window, cx);
                    }
                    Err(why) => this.phase = Phase::Editing(Some(why.into())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.closed = true;
        window.close_dialog(cx);
    }

    /// The line under the field: that git is at work, or why it failed.
    fn note(&self, cx: &App) -> Option<impl IntoElement> {
        let theme = cx.theme();
        let (text, color, spinner) = match &self.phase {
            Phase::Adding => {
                let text = format!("Fetching with git on {}…", self.on);
                let spinner = Spinner::new().xsmall();
                (text.into(), theme.muted_foreground, Some(spinner))
            }
            Phase::Editing(Some(why)) => (why.clone(), theme.danger, None),
            Phase::Editing(None) => return None,
        };
        Some(
            h_flex()
                .id("panel-add-note")
                .test_support()
                .aria_label(text.clone())
                .gap(space::PART)
                .text_xs()
                .text_color(color)
                .children(spinner)
                .child(div().min_w_0().child(text)),
        )
    }
}

impl Render for AddPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let adding = matches!(self.phase, Phase::Adding);
        let empty = self.url.read(cx).value().trim().is_empty();
        let cancel = Button::new("panel-add-cancel")
            .outline()
            .label("Cancel")
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let submit = Button::new("panel-add-submit")
            .primary()
            .label("Add")
            .loading(adding)
            .disabled(adding || empty)
            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)));
        v_flex()
            .id("panel-add")
            .test_support()
            .gap_3()
            .child(
                v_flex()
                    .gap(space::PART)
                    .child(
                        Input::new(&self.url)
                            .id("panel-url")
                            .aria_label("Git repository")
                            .disabled(adding),
                    )
                    .children(self.note(cx)),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "A panel's program runs as you on {}. Only add panels you trust.",
                        self.on
                    )),
            )
            .child(DialogFooter::new().child(cancel).child(submit))
    }
}
