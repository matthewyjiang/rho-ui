//! The sent message that waits to go: above the composer, where the
//! messages queued behind a turn show, saying what it waits for. Only one
//! can wait, so a send after it stays in the composer, which says so.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, ActiveTheme as _, Icon, IconName, Sizable as _,
};
use gpui_kit::{
    div, AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::Prompt;

use super::{message_summary, subagent::Writer, Link, Outgoing, SessionView, TICK};
use crate::{
    composer::ComposerState,
    design::{space, TOOL},
};

/// What a message waits for that may have gone before its connection was
/// lost: it goes again under its key, and the daemon says whether it had it.
const CONFIRMS: &str = "Confirms once reconnected";

/// Why a send left its message in the composer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SendRefusal {
    /// Another message waits to go.
    OneWaits,
    /// It can't wait for the connection, and there is none now.
    NeedsConnection,
    /// It can't wait for the daemon to answer the prompt before it.
    Unanswered,
    /// It runs this command, which a running turn can't take: steered, it
    /// would reach the agent as text.
    MidTurn(String),
}

impl SendRefusal {
    fn text(&self) -> SharedString {
        match self {
            Self::OneWaits => "Only one message can wait. Send this one after it goes.".into(),
            Self::NeedsConnection => {
                "This can't be sent while reconnecting. Send it once reconnected.".into()
            }
            Self::Unanswered => {
                "This can't wait for the last message. Send it after that goes.".into()
            }
            // Rho binds only a session with no turns to an agent.
            Self::MidTurn(command) if command.starts_with("agent:") => {
                format!("/{command} only works as a new session's first message.").into()
            }
            Self::MidTurn(command) => {
                format!("Wait for the agent to finish, then send /{command}.").into()
            }
        }
    }
}

/// A message that left the composer and hasn't gone.
pub(super) struct Waiting<'a> {
    prompt: &'a Prompt,
    /// What it waits for.
    why: SharedString,
    /// Whether it can still be taken back.
    withdrawable: bool,
}

impl SessionView {
    /// The message that waits to go, if one does. One that was just sent
    /// waits only for the daemon's answer, unless the connection it went on
    /// is down: then it may go again.
    pub(super) fn waiting(&self, cx: &App) -> Option<Waiting<'_>> {
        let connecting = matches!(self.link, Link::Reconnecting | Link::Waiting(_));
        let (prompt, why, withdrawable) = match self.outgoing.as_ref()? {
            Outgoing::Waiting(message) => {
                let why = if connecting && message.unanswered {
                    CONFIRMS
                } else if connecting {
                    "Sends once reconnected"
                } else if self.settings.read(cx).changing() {
                    "Sends after the settings change"
                } else {
                    "Sends once the session loads"
                };
                // A follow-up whose attach is on its way goes with it.
                let withdrawable =
                    self.holds() || self.writer == (Writer::Joining { requested: false });
                (&message.prompt, why.into(), withdrawable)
            }
            Outgoing::Sent(prompt) if connecting => (&**prompt, CONFIRMS.into(), false),
            Outgoing::Sent(_) => return None,
            Outgoing::Fork(prompt) => (&**prompt, "Sends once the side chat opens".into(), false),
            Outgoing::Upload(upload) => {
                let (prompt, why) = self.uploading(upload, cx)?;
                (prompt, why, self.preparing())
            }
        };
        Some(Waiting {
            prompt,
            why,
            withdrawable,
        })
    }

    /// The row of the message that waits to go. One that waits for a
    /// settings change shows from the first second on: most are answered
    /// at once, and the row would only flash.
    pub(super) fn render_waiting(&self, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let Waiting {
            prompt,
            why,
            withdrawable,
        } = self.waiting(cx)?;
        if let Some(Outgoing::Waiting(message)) = &self.outgoing {
            let waited = (cx.background_executor().now()).saturating_duration_since(message.since);
            if self.link == Link::Following && self.settings.read(cx).changing() && waited < TICK {
                return None;
            }
        }
        let text = message_summary(prompt);
        let row = h_flex()
            .id("waiting")
            .test_support()
            .aria_label(format!("{why}: {text}"))
            .gap(space::SIBLING)
            .px_3()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(Icon::new(Lucide::Clock).xsmall().flex_shrink_0())
            .child(div().flex_1().min_w_0().truncate().child(text))
            .child(div().min_w_0().truncate().text_xs().child(why))
            .children(withdrawable.then(|| {
                Button::new("take-back-waiting")
                    .ghost()
                    .with_size(TOOL)
                    .icon(IconName::Close)
                    .accessibility_label("Take it back")
                    .tooltip("Take it back")
                    .on_click(cx.listener(|this, _, window, cx| this.take_back_waiting(window, cx)))
            }));
        Some(row.into_any_element())
    }

    /// Takes back the message that waits to go, into the composer.
    fn take_back_waiting(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.focus_composer(window, cx);
        if self.preparing() {
            self.cancel_upload(window, cx);
            return;
        }
        if matches!(self.outgoing, Some(Outgoing::Waiting(_))) {
            self.stop(window, cx);
        }
    }

    /// Keeps the composer's message there, for `why`, which the menu of a
    /// command's name would cover.
    pub(super) fn refuse_send(&mut self, why: SendRefusal, cx: &mut Context<'_, Self>) {
        self.refused = Some((why, self.composer.read(cx).prompt(cx)));
        self.composer.update(cx, ComposerState::close_menu);
        cx.notify();
    }

    /// The composer's text moved: once it holds another message than the
    /// last send refused, nothing says why that one stayed.
    pub(super) fn message_changed(&mut self, cx: &mut Context<'_, Self>) {
        (self.refused).take_if(|(_, message)| *message != self.composer.read(cx).prompt(cx));
        cx.notify();
    }

    /// Why the composer's message can't go, if that still holds.
    pub(super) fn send_refusal(&self, cx: &App) -> Option<SharedString> {
        let (why, _) = self.refused.as_ref()?;
        let holds = match why {
            SendRefusal::OneWaits => self.waiting(cx).is_some(),
            SendRefusal::NeedsConnection => {
                matches!(self.link, Link::Reconnecting | Link::Waiting(_))
            }
            SendRefusal::Unanswered => matches!(self.outgoing, Some(Outgoing::Sent(_))),
            SendRefusal::MidTurn(_) => self.is_busy(),
        };
        (holds && self.composer.read(cx).can_send(cx)).then(|| why.text())
    }
}
