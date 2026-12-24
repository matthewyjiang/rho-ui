//! The shared session has its own root. No owner globals, command handlers,
//! or Markdown (even an image in a message must not make a request).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::TextareaState,
    v_flex, ActiveTheme as _, Disableable as _,
};
use gpui_kit::{
    div, rems, App, AppContext as _, Autocapitalize, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};

use super::{Role, Snapshot, MAX_PROMPT};
use crate::typed::{textarea, OnRestart};

#[cfg(test)]
mod tests;

pub(super) fn init(cx: &mut App) {
    gpui_kit::init(cx);
    crate::web_keys::init(cx);
    crate::keys::leave_paste_to_browser(cx);
    crate::themes::install(cx);
    crate::settings::Settings::default().apply(cx);
}

#[derive(Default)]
enum SendState {
    #[default]
    Ready,
    Queued(String),
    Sending,
    Rejected(String),
}

pub(super) struct Guest {
    snapshot: Option<Snapshot>,
    notice: &'static str,
    scroll: ScrollHandle,
    input: Entity<TextareaState>,
    send: SendState,
}

impl Guest {
    pub(super) fn new(window: &mut Window, cx: &mut App) -> Entity<Self> {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 4)
                .placeholder("Message Rho")
                .autocorrect(true)
                .autocapitalize(Autocapitalize::Sentences)
        });
        cx.new(|_| Self {
            snapshot: None,
            notice: "Connecting…",
            scroll: ScrollHandle::default(),
            input,
            send: SendState::Ready,
        })
    }

    pub(super) fn close(&mut self, notice: &'static str, cx: &mut Context<'_, Self>) {
        self.snapshot = None;
        self.notice = notice;
        self.send = SendState::Ready;
        cx.notify();
    }

    pub(super) fn show(
        &mut self,
        snapshot: Snapshot,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // A poll already in flight when the guest clicked Send is not an
        // acknowledgement. Only a successful prompt response clears the draft.
        if matches!(self.send, SendState::Sending) {
            self.input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.send = SendState::Ready;
            self.scroll.scroll_to_bottom();
        } else if self.snapshot.as_ref() == Some(&snapshot) {
            return;
        } else if self.scroll.offset().y <= -self.scroll.max_offset().y {
            self.scroll.scroll_to_bottom();
        }
        if !snapshot.writable {
            self.send = SendState::Ready;
        }
        self.snapshot = Some(snapshot);
        cx.notify();
    }

    pub(super) fn reject(&mut self, reason: &str, cx: &mut Context<'_, Self>) {
        self.send = SendState::Rejected(reason.to_owned());
        cx.notify();
    }

    pub(super) fn take_prompt(&mut self) -> Option<String> {
        let SendState::Queued(prompt) = &mut self.send else {
            return None;
        };
        let prompt = std::mem::take(prompt);
        self.send = SendState::Sending;
        Some(prompt)
    }

    fn queue(&mut self, cx: &mut Context<'_, Self>) {
        if !matches!(self.send, SendState::Ready | SendState::Rejected(_)) {
            return;
        }
        let text = self.input.read(cx).value();
        if text.trim().is_empty() {
            self.reject("Enter a message first.", cx);
        } else if text.len() > MAX_PROMPT {
            self.reject(
                &format!("Prompt is {} bytes. Limit: {MAX_PROMPT} bytes.", text.len()),
                cx,
            );
        } else {
            self.send = SendState::Queued(text.to_string());
            cx.notify();
        }
    }

    fn composer(&self, cx: &Context<'_, Self>) -> impl IntoElement {
        let busy = matches!(self.send, SendState::Queued(_) | SendState::Sending);
        let mut footer = v_flex()
            .flex_none()
            .gap_2()
            .p_3()
            .border_t_1()
            .border_color(cx.theme().border);
        if let SendState::Rejected(reason) = &self.send {
            footer = footer.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(reason.clone()),
            );
        }
        footer.child(
            h_flex()
                .gap_2()
                .child(
                    div().flex_1().min_w_0().child(
                        textarea(&self.input, OnRestart::Keeps)
                            .disabled(busy)
                            .aria_label("Guest prompt"),
                    ),
                )
                .child(
                    Button::new("guest-send")
                        .primary()
                        .label(if busy { "Sending…" } else { "Send" })
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.queue(cx);
                        })),
                ),
        )
    }
}

impl Render for Guest {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = cx.theme();
        let root = v_flex()
            .size_full()
            .items_center()
            .bg(theme.background)
            .text_color(theme.foreground);
        let mut page = v_flex().size_full().max_w(rems(48.));
        let Some(snapshot) = &self.snapshot else {
            return root.child(page.justify_center().p_4().child(self.notice));
        };
        page = page.child(
            h_flex()
                .flex_none()
                .justify_between()
                .p_4()
                .border_b_1()
                .border_color(theme.border)
                .child(div().font_weight(FontWeight::BOLD).child("Shared session"))
                .child(div().text_sm().text_color(theme.muted_foreground).child(
                    if snapshot.writable {
                        "Guest"
                    } else {
                        "View only"
                    },
                )),
        );
        let mut feed = v_flex()
            .id("guest-messages")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p_4()
            .gap_5();
        if snapshot.truncated {
            feed = feed.child(
                div()
                    .flex_none()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("Earlier text omitted"),
            );
        }
        if snapshot.messages.is_empty() {
            feed = feed.child(
                div()
                    .text_color(theme.muted_foreground)
                    .child("No messages yet"),
            );
        }
        for (index, line) in snapshot.messages.iter().enumerate() {
            let text = SharedString::from(line.text.clone());
            let role = match line.role {
                Role::User => "User",
                Role::Assistant => "Rho",
            };
            feed = feed.child(
                v_flex()
                    .flex_none()
                    .w_full()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme.muted_foreground)
                            .child(role),
                    )
                    .child(
                        div()
                            .id(("guest-line", index))
                            .test_support()
                            .aria_label(text.clone())
                            .child(text),
                    ),
            );
        }
        page = page.child(feed);
        if snapshot.writable {
            page = page.child(self.composer(cx));
        }
        root.child(page)
    }
}
