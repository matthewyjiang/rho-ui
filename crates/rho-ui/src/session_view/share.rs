//! The session owns the link. Closing the dialog forgets the form, including
//! permission to prompt, but leaves the link available to copy or revoke.

use std::cell::Cell;

use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    dialog::DialogEntrance,
    h_flex,
    input::{Input, InputState},
    v_flex, ActiveTheme as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, AnyElement, AppContext as _, ClipboardItem, Context, Entity, Focusable as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, WeakEntity, Window,
};

use super::SessionView;
use crate::{
    design::space,
    guest::{Access, Live},
};

pub(super) struct Share {
    pub(super) known_origins: bool,
    pub(super) live: Option<Live>,
}

impl Share {
    pub(super) fn new(info: &rho_ui_core::DaemonInfo) -> Self {
        Self {
            known_origins: info.marks_message_origins(),
            live: None,
        }
    }

    pub(super) fn active(&self) -> Option<&Live> {
        self.live.as_ref().filter(|link| link.active())
    }
}

struct Form {
    view: WeakEntity<SessionView>,
    origin: Entity<InputState>,
    access: Access,
    error: Option<SharedString>,
    copied: bool,
}

impl SessionView {
    pub(super) fn open_share(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let origin =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://guests.example.com"));
        let view = cx.entity().downgrade();
        let content = cx.new(|_| Form {
            view,
            origin: origin.clone(),
            access: Access::View,
            error: None,
            copied: false,
        });
        let focus = Cell::new(self.share.active().is_none());
        window.open_dialog(cx, move |dialog, window, cx| {
            if focus.replace(false) {
                origin.focus_handle(cx).focus(window, cx);
            }
            let content = content.clone();
            dialog
                .entrance(DialogEntrance::Fade)
                .centered()
                .title("Share session")
                .w(window.rem_size() * 34.)
                .content(move |body, _, _| body.child(content.clone()))
        });
    }
}

impl Form {
    fn create(&mut self, cx: &mut Context<'_, Self>) {
        let origin = self.origin.read(cx).value();
        let _ = self.view.update(cx, |view, cx| {
            match view.start_share(origin.trim(), self.access, cx) {
                Ok(link) => {
                    view.share.live = Some(link);
                    self.error = None;
                    self.access = Access::View;
                    self.copied = false;
                    cx.notify();
                }
                Err(error) => self.error = Some(error.into()),
            }
        });
        cx.notify();
    }

    fn setup(&self, cx: &Context<'_, Self>) -> AnyElement {
        let prompt = self.access == Access::Prompt;
        let warning = if prompt {
            "Anyone with the link can read sensitive history and make the agent run commands as you. Share only with trusted guests."
        } else {
            "Anyone with the link can read past and new messages. Check the history for sensitive information."
        };
        let cancel = Button::new("share-cancel")
            .outline()
            .label("Cancel")
            .on_click(|_, window, cx| window.close_dialog(cx));
        let create = Button::new("share-create")
            .primary()
            .label("Create 1-hour link")
            .on_click(cx.listener(|this, _, _, cx| this.create(cx)));
        let hint =
            "Point your tunnel at http://127.0.0.1:8788 or enter that address to test locally.";
        let origin = v_flex()
            .gap(space::PART)
            .child("HTTPS origin")
            .child(
                Input::new(&self.origin)
                    .id("share-origin")
                    .aria_label("HTTPS origin"),
            )
            .child(div().text_color(cx.theme().muted_foreground).child(hint));
        let permission = Checkbox::new("share-prompt")
            .checked(prompt)
            .label("Allow guests to send prompts")
            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                this.access = if *checked {
                    Access::Prompt
                } else {
                    Access::View
                };
                cx.notify();
            }));
        v_flex()
            .gap(space::GROUP)
            .child(origin)
            .child(permission)
            .child(Alert::warning("share-warning", warning).small())
            .children(
                self.error
                    .clone()
                    .map(|error| Alert::error("share-error", error).small()),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap(space::SIBLING)
                    .child(cancel)
                    .child(create),
            )
            .into_any_element()
    }

    fn sharing(&self, link: &Live, cx: &Context<'_, Self>) -> AnyElement {
        let access = match link.access() {
            Access::View => "View only",
            Access::Prompt => "Guests can send prompts",
        };
        let revoke = Button::new("share-revoke")
            .danger()
            .label("Revoke link")
            .on_click(cx.listener(|this, _, window, cx| {
                let _ = this.view.update(cx, |view, cx| {
                    view.share.live = None;
                    cx.notify();
                });
                window.close_dialog(cx);
            }));
        let copy = Button::new("share-copy")
            .primary()
            .label(if self.copied { "Copied" } else { "Copy link" })
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(view) = this.view.upgrade() {
                    if let Some(link) = view.read(cx).share.active() {
                        let url = link.url().to_owned();
                        cx.write_to_clipboard(ClipboardItem::new_string(url));
                        this.copied = true;
                    }
                }
                cx.notify();
            }));
        v_flex()
            .gap(space::GROUP)
            .child(format!(
                "{access} · Expires at {}",
                link.expires().format("%H:%M")
            ))
            .child(h_flex().justify_between().child(revoke).child(copy))
            .into_any_element()
    }
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let Some(view) = self.view.upgrade() else {
            return div().child("Session closed").into_any_element();
        };
        let share = &view.read(cx).share;
        let body = match share.active() {
            Some(link) => self.sharing(link, cx),
            None => self.setup(cx),
        };
        v_flex().text_sm().child(body).into_any_element()
    }
}
