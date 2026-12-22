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

/// Why a send is refused while another message waits.
const ONE_WAITS: &str = "Only one message can wait. Send this one after it goes.";
/// Why a send that can't wait for the connection is refused without one.
const NEEDS_CONNECTION: &str = "This can't be sent while reconnecting. Send it once reconnected.";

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
    fn waiting(&self, cx: &App) -> Option<Waiting<'_>> {
        let connecting = matches!(self.link, Link::Reconnecting | Link::Waiting(_));
        let (prompt, why, withdrawable) = match self.outgoing.as_ref()? {
            Outgoing::Waiting { prompt, .. } => {
                let why = if connecting {
                    "Sends once reconnected"
                } else if self.settings.read(cx).changing() {
                    "Sends after the settings change"
                } else {
                    "Sends once the session loads"
                };
                // A follow-up whose attach is on its way goes with it.
                let withdrawable =
                    self.holds() || self.writer == (Writer::Joining { requested: false });
                (prompt, why.into(), withdrawable)
            }
            Outgoing::Sent(prompt) if connecting && !self.session.state().is_busy() => {
                (&**prompt, "Sends once reconnected".into(), false)
            }
            Outgoing::Sent(_) => return None,
            #[cfg(not(target_family = "wasm"))]
            Outgoing::Fork(prompt) => (&**prompt, "Sends once the side chat opens".into(), false),
            #[cfg(not(target_family = "wasm"))]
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
        if let Some(Outgoing::Waiting { since, .. }) = &self.outgoing {
            let waited = (cx.background_executor().now()).saturating_duration_since(*since);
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
        #[cfg(not(target_family = "wasm"))]
        if self.preparing() {
            self.cancel_upload(window, cx);
            return;
        }
        if matches!(self.outgoing, Some(Outgoing::Waiting { .. })) {
            self.stop(window, cx);
        }
    }

    /// Whether the composer's message must stay there because another
    /// waits to go; the composer then says so.
    pub(super) fn refused_behind_waiting(&self, cx: &mut Context<'_, Self>) -> bool {
        let refused = self.waiting(cx).is_some();
        if refused {
            self.refuse_send(ONE_WAITS, cx);
        }
        refused
    }

    /// Says why the composer's message, which can't wait for a connection,
    /// stays there, if it is that one that it lacks.
    pub(super) fn refuse_unconnected(&self, cx: &mut Context<'_, Self>) {
        if self.link != Link::Following {
            self.refuse_send(NEEDS_CONNECTION, cx);
        }
    }

    fn refuse_send(&self, why: &str, cx: &mut Context<'_, Self>) {
        self.composer
            .update(cx, |composer, cx| composer.refuse(why.to_owned(), cx));
    }

    /// Drops what the composer says of a refused send once it is no longer
    /// so.
    pub(super) fn drop_stale_refusals(&self, cx: &mut Context<'_, Self>) {
        let stale = [
            (ONE_WAITS, self.waiting(cx).is_none()),
            (NEEDS_CONNECTION, self.link == Link::Following),
        ];
        for (why, _) in stale.into_iter().filter(|(_, stale)| *stale) {
            if self.composer.read(cx).refuses_with(why) {
                self.composer.update(cx, ComposerState::drop_refusal);
            }
        }
    }
}
