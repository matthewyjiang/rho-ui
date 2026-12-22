//! Why the last turn failed, above the composer, and the way on from it:
//! Retry, which sends its message again, or Continue, once the turn ran
//! tools whose effects its message would repeat. Where its agent is signed
//! out, Sign in… goes first ([`crate::agent_sign_in`]).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{alert::Alert, button::Button, h_flex, v_flex, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window,
};
use rho_ui_core::{Prompt, Recovery, RunState, Runtime};

use super::{Link, Loading, SessionView};
use crate::agent_sign_in;
use crate::design::{space, TOOL};

/// What Continue sends.
const CONTINUE: &str = "Continue";

impl SessionView {
    /// Why the last turn failed, if it did, with the button to go on.
    pub(super) fn render_failure(&self, cx: &mut Context<'_, Self>) -> Option<impl IntoElement> {
        let (RunState::Failed(why) | RunState::Unauthenticated(why)) = self.session.state() else {
            return None;
        };
        let sign_in = self.signed_out_agent(cx).map(|_| {
            Button::new("turn-sign-in")
                .outline()
                .with_size(TOOL)
                .label("Sign in…")
                .on_click(cx.listener(|this, _, window, cx| this.sign_in_agent(window, cx)))
        });
        let button = self.recovery().map(|recovery| {
            let button = match recovery {
                Recovery::Retry(_) => Button::new("turn-retry")
                    .icon(Lucide::RotateCw)
                    .label("Retry"),
                Recovery::Continue => Button::new("turn-continue").label(CONTINUE),
            };
            button
                .outline()
                .with_size(TOOL)
                .on_click(cx.listener(|this, _, window, cx| this.recover(window, cx)))
        });
        let alert = Alert::error("turn-error-alert", SharedString::from(why.clone()))
            .title("The turn failed")
            .small();
        Some(
            v_flex()
                .gap(space::PART)
                .child(div().id("turn-error").test_support().child(alert))
                .when(sign_in.is_some() || button.is_some(), |this| {
                    this.child(
                        h_flex()
                            .justify_end()
                            .gap(space::SIBLING)
                            .children(sign_in)
                            .children(button),
                    )
                }),
        )
    }

    /// The agent whose sign-in the last turn failed for, where its machine's
    /// daemon can sign it in, until it is.
    fn signed_out_agent(&self, cx: &App) -> Option<Runtime> {
        let failed = matches!(self.session.state(), RunState::Unauthenticated(_));
        let runtime = self.session.engine().external()?;
        let (auths, machine) = self.sign_in.as_ref()?.auths();
        (failed && !self.agent_signed_in && auths.read(cx).signs_in(machine, runtime))
            .then_some(runtime)
    }

    /// Signs that agent in, in a dialog. The turn is then the user's to
    /// send again.
    fn sign_in_agent(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let (Some(runtime), Some(slot)) = (self.signed_out_agent(cx), &self.sign_in) else {
            return;
        };
        let (auths, machine) = slot.auths();
        let view = cx.entity().downgrade();
        let after = move |_: &mut Window, cx: &mut App| {
            let _ = view.update(cx, |this, cx| {
                this.agent_signed_in = true;
                cx.notify();
            });
        };
        agent_sign_in::open(&auths.clone(), &machine.clone(), runtime, after, window, cx);
    }

    /// A turn failed as what runs it isn't signed in: reads the sign-ins
    /// again, as one signed out elsewhere fails the next turn, and says so
    /// of an agent.
    pub(super) fn failed_sign_in(&mut self, cx: &mut Context<'_, Self>) {
        self.agent_signed_in = false;
        let Some(slot) = &self.sign_in else {
            return;
        };
        slot.refresh(cx);
        if let (RunState::Unauthenticated(_), Some(runtime)) =
            (self.session.state(), self.session.engine().external())
        {
            let (auths, machine) = slot.auths();
            auths.update(cx, |auths, cx| {
                auths.agent_signed_out(machine, runtime, cx);
            });
        }
    }

    /// How to go on from the failed turn, while the session could take a
    /// message for it.
    fn recovery(&self) -> Option<Recovery<'_>> {
        let ready = self.holds()
            && self.link == Link::Following
            && matches!(self.loading, Loading::Ready)
            && !self.is_busy();
        self.session.recovery().filter(|_| ready)
    }

    /// Goes on from the failed turn, leaving what is in the composer there.
    fn recover(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let prompt = match self.recovery() {
            Some(Recovery::Retry(prompt)) => prompt.clone(),
            Some(Recovery::Continue) => Prompt::from(CONTINUE),
            None => return,
        };
        self.submit(prompt, window, cx);
    }
}
