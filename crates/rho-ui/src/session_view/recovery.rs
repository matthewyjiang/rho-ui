//! Why the last turn failed, above the composer, and the way on from it:
//! Retry, which sends its message again, or Continue, once the turn ran
//! tools whose effects its message would repeat. Where the runtime's
//! program is missing, installing it goes first ([`FailedTurn`]).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{alert::Alert, button::Button, v_flex, Sizable as _};
use gpui_kit::{
    div, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, Subscription, Window,
};
use rho_ui_core::{Prompt, Recovery, RunState, TurnId};

use super::{Link, Loading, SessionView};
use crate::design::{space, TOOL};
use crate::session_settings::{way_on, Availability, InstallNotice, Installed};

/// What Continue sends.
const CONTINUE: &str = "Continue";

/// The failed turn whose runtime was checked for an install that helps.
pub(super) struct FailedTurn {
    turn: Option<TurnId>,
    notice: Entity<InstallNotice>,
    _subscriptions: [Subscription; 2],
}

impl SessionView {
    /// Checks whether the last turn failed as its runtime's program is
    /// missing: once per failure and connection.
    pub(super) fn check_failure(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let runtime = self.settings.read(cx).runtime();
        if !matches!(self.session.state(), RunState::Failed(_)) || runtime.external().is_none() {
            self.failed_turn = None;
            return;
        }
        let turn = self.session.ended_turn();
        let checked = self.failed_turn.as_ref().is_some_and(|failed| {
            failed.turn.as_ref() == turn && failed.notice.read(cx).is_about(runtime, &self.daemon)
        });
        if checked || self.link != Link::Following || !matches!(self.loading, Loading::Ready) {
            return;
        }
        let turn = turn.cloned();
        let (machine, daemon) = (self.cwd.machine.clone(), self.daemon.clone());
        let notice = cx.new(|cx| InstallNotice::new("turn", runtime, machine, daemon, window, cx));
        let subscriptions = [
            cx.observe(&notice, |_, _, cx| cx.notify()),
            // The user retries the turn; nothing does by itself.
            cx.subscribe_in(
                &notice,
                window,
                |this, notice, _: &Installed, window, cx| {
                    if notice.read(cx).has_keyboard(window, cx) {
                        window.focus(&this.focus_target(window, cx), cx);
                    }
                },
            ),
        ];
        self.failed_turn = Some(FailedTurn {
            turn,
            notice,
            _subscriptions: subscriptions,
        });
    }

    /// Why the last turn failed, if it did, with the button to go on.
    pub(super) fn render_failure(&self, cx: &mut Context<'_, Self>) -> Option<impl IntoElement> {
        let RunState::Failed(why) = self.session.state() else {
            return None;
        };
        let buttons = self.recovery().map(|recovery| {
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
        let buttons = Vec::from_iter(buttons);
        let alert = Alert::error("turn-error-alert", SharedString::from(why.clone()))
            .title("The turn failed")
            .small();
        let buttons = match &self.failed_turn {
            Some(failed) => {
                let availability = if self.link == Link::Following {
                    Availability::Enabled
                } else {
                    Availability::Disabled
                };
                (failed.notice.read(cx)).render(buttons, availability, cx)
            }
            None => way_on(buttons),
        };
        Some(
            v_flex()
                .gap(space::PART)
                .child(div().id("turn-error").test_support().child(alert))
                .children(buttons),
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
