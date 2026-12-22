//! Why the last turn failed, above the composer, and the way on from it:
//! Retry, which sends its message again, or Continue, once the turn ran
//! tools whose effects its message would repeat.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{alert::Alert, button::Button, h_flex, v_flex, Sizable as _};
use gpui_kit::{
    div, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window,
};
use rho_ui_core::{Prompt, Recovery, RunState};

use super::{Link, Loading, SessionView};
use crate::design::{space, TOOL};

/// What Continue sends.
const CONTINUE: &str = "Continue";

impl SessionView {
    /// Why the last turn failed, if it did, with the button to go on.
    pub(super) fn render_failure(&self, cx: &mut Context<'_, Self>) -> Option<impl IntoElement> {
        let RunState::Failed(why) = self.session.state() else {
            return None;
        };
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
                .children(button.map(|button| h_flex().justify_end().child(button))),
        )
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
