//! The dialog that takes a bot's token on Discord, its first or one in
//! place of that. The token leaves its box as it is sent, and nothing here
//! keeps or logs it.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::{DialogEntrance, DialogFooter, DialogId},
    form::{field, v_form},
    h_flex,
    input::{Input, InputEvent, InputState},
    link::Link,
    v_flex, Disableable as _, WindowExt as _,
};
use gpui_kit::{
    div, App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, Subscription, Window,
};
use rho_ui_core::SecretValue;

use crate::{
    bot::{BotKey, Bots},
    confirm::{open_dialog, titled},
    pull_requests::not_connected,
    settings_view::configured::form::lined,
    sign_in::key_box,
};

/// Where Discord makes a bot and its token.
const PORTAL: &str = "https://discord.com/developers/applications";

/// Said before someone has a bot of theirs on Discord.
const DUTIES: &str = "You run this bot under your own Discord app, so \
    [Discord's developer terms](https://support-dev.discord.com/hc/en-us/articles/8562894815383) \
    are yours to follow.";

/// The dialog's width, in rems.
const WIDTH_REMS: f32 = 28.;

/// Which token is asked for.
pub(super) enum Token {
    /// The first of the bot of this name.
    PutsOnDiscord(String),
    /// Another, for the bot of this name.
    Replaces(String),
}

/// The dialog's content.
struct TokenForm {
    /// Whether it puts a bot on Discord, for which its person has duties.
    adds: bool,
    bots: Entity<Bots>,
    key: BotKey,
    revision: std::rc::Weak<()>,
    input: Entity<InputState>,
    /// Why the last token wasn't taken.
    problem: Option<String>,
    /// Whether one is on its way to Discord.
    checking: bool,
    dialog: Option<DialogId>,
    _enter: Subscription,
}

/// Asks for the token `of` a bot of `machine`.
pub(super) fn open(
    bots: &Entity<Bots>,
    machine: &BotKey,
    of: &Token,
    window: &mut Window,
    cx: &mut App,
) {
    let title = match of {
        Token::PutsOnDiscord(name) => format!("Add {name} to Discord"),
        Token::Replaces(name) => format!("Replace the token of {name}"),
    };
    let token = key_box("", window, cx);
    let view = cx.new(|cx| TokenForm {
        adds: matches!(of, Token::PutsOnDiscord(_)),
        bots: bots.clone(),
        key: machine.clone(),
        revision: bots.read(cx).revision(machine),
        input: token.clone(),
        problem: None,
        checking: false,
        dialog: None,
        _enter: cx.subscribe_in(
            &token,
            window,
            |this: &mut TokenForm, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.send(window, cx);
                }
            },
        ),
    });
    let content = view.clone();
    let id = open_dialog(window, cx, move |dialog, window, _| {
        let dialog = dialog
            .entrance(DialogEntrance::Fade)
            .w(window.rem_size() * WIDTH_REMS);
        titled(dialog, title.clone(), content.clone())
    });
    view.update(cx, |this, _| this.dialog = Some(id));
    token.focus_handle(cx).focus(window, cx);
}

impl TokenForm {
    /// Sends the token and empties its box; closes once Discord took it.
    fn send(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.checking {
            return;
        }
        // Trimmed, as a pasted token often ends in a space.
        let token = SecretValue::new(self.input.read(cx).value().trim());
        if token.expose().is_empty() {
            self.problem = Some("Enter the token.".to_owned());
            cx.notify();
            return;
        }
        self.input
            .update(cx, |token, cx| token.set_value("", window, cx));
        if self.revision.upgrade().is_none() {
            self.problem = Some("This bot changed. Open its settings again.".to_owned());
            cx.notify();
            return;
        }
        let Some(daemon) = self.bots.read(cx).client(&self.key) else {
            self.problem = Some(not_connected(&self.key.machine).to_string());
            cx.notify();
            return;
        };
        self.problem = None;
        self.checking = true;
        cx.spawn_in(window, async move |this, cx| {
            let answer = daemon.add_bot_to_discord(token).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.checking = false;
                match answer {
                    Ok(()) => this.close(window, cx),
                    Err(error) => this.problem = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn close(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(dialog) = self.dialog {
            window.close_dialog_by_id(dialog, cx);
        }
    }
}

impl Render for TokenForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let token = field().label("Discord bot token").child(
            Input::new(&self.input)
                .id("bot-token")
                .aria_label("Discord bot token")
                .disabled(self.checking),
        );
        let token = lined(token, self.problem.clone(), "bot-token-line");
        let create = Link::new("bot-token-create")
            .href(PORTAL)
            .text_sm()
            .child("Create one on Discord");
        v_flex()
            .gap_3()
            .children((self.adds).then(|| {
                let duties = crate::decoded::markdown("bot-duties-text", DUTIES);
                let line = div().id("bot-duties").test_support();
                line.w_full().text_sm().child(duties)
            }))
            .child(v_form().child(token))
            .child(h_flex().child(create))
            .child(
                DialogFooter::new()
                    .child(
                        Button::new("bot-token-cancel")
                            .outline()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    )
                    .child(
                        Button::new("bot-token-save")
                            .primary()
                            .label("Save")
                            .loading(self.checking)
                            .disabled(self.checking)
                            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx))),
                    ),
            )
    }
}
