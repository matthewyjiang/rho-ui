//! Why the last turn failed, above the composer, and the way on from it:
//! Retry, which sends its message again, or Continue, once the turn ran
//! tools whose effects its message would repeat. Where the runtime's
//! program is missing, installing it goes first ([`FailedTurn`]), and where
//! its agent is signed out, Sign in… does ([`crate::agent_sign_in`]).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{alert::Alert, button::Button, v_flex, Sizable as _};
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, Subscription, Window,
};
use rho_ui_core::{CutShort, Prompt, Recovery, RunState, Runtime, TurnId};

use super::{Link, Loading, SessionView};
use crate::agent_sign_in;
use crate::auths::AwsSignIns;
use crate::design::{space, TOOL};
use crate::session_settings::{way_on, Availability, InstallNotice};
use crate::sign_in::SignInSlot;

/// What Continue sends.
const CONTINUE: &str = "Continue";

/// How the sign-in stands that a failed turn's agent needed.
#[derive(Clone, Copy)]
enum SignIn {
    /// The agent is signed out, as far as is known.
    Needed,
    /// It was signed in after the turn failed.
    Done,
    /// It was signed in, perhaps before a turn that failed elsewhere.
    Unclear,
}

/// The last turn, which failed for want of a sign-in.
pub(super) struct Unauthenticated {
    turn: Option<TurnId>,
    /// The auth profile it ran on, which the session may switch from.
    auth: Option<String>,
    /// The AWS sign-ins there had been when it was first heard of.
    aws_sign_ins: AwsSignIns,
}

/// The failed turn whose runtime was checked for an install that helps.
pub(super) struct FailedTurn {
    turn: Option<TurnId>,
    notice: Entity<InstallNotice>,
    _redraw: Subscription,
}

impl SessionView {
    /// Checks whether the last turn failed as its runtime's program is
    /// missing: once per failure and connection. Notes one whose agent is
    /// signed out.
    pub(super) fn check_failure(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some((_, SignIn::Needed)) = self.failed_agent(cx) {
            self.signed_out_turn = self.session.ended_turn().cloned();
        }
        self.note_unauthenticated(cx);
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
        self.failed_turn = Some(FailedTurn {
            turn,
            // The user retries the turn once it is installed.
            _redraw: cx.observe(&notice, |_, _, cx| cx.notify()),
            notice,
        });
    }

    /// Notes the AWS sign-ins of when the last turn is first seen to have
    /// failed for want of a sign-in, however it was heard of.
    fn note_unauthenticated(&mut self, cx: &App) {
        if !matches!(self.session.state(), RunState::Unauthenticated(_)) {
            self.unauthenticated = None;
            return;
        }
        let turn = self.session.ended_turn();
        let noted = self.unauthenticated.as_ref();
        if noted.is_some_and(|noted| noted.turn.as_ref() == turn) {
            return;
        }
        if let Some((auths, machine)) = self.sign_in.as_ref().map(SignInSlot::auths) {
            self.unauthenticated = Some(Unauthenticated {
                turn: turn.cloned(),
                auth: self.session.auth().map(str::to_owned),
                aws_sign_ins: auths.read(cx).aws_sign_ins(machine),
            });
        }
    }

    /// The sign-in the session's model needs, while it needs one.
    pub(super) fn sign_in_card(&self, cx: &App) -> Option<AnyElement> {
        let auth = self.session.auth();
        let failed = self.unauthenticated.as_ref();
        let failed = failed.filter(|failed| failed.auth.as_deref() == auth);
        let sign_ins = failed.map(|failed| failed.aws_sign_ins);
        self.sign_in.as_ref()?.card(auth, sign_ins, cx)
    }

    /// Why the last turn failed, if it did, with the button to go on.
    pub(super) fn render_failure(&self, cx: &mut Context<'_, Self>) -> Option<impl IntoElement> {
        let (RunState::Failed(why) | RunState::Unauthenticated(why)) = self.session.state() else {
            return None;
        };
        // A bot's chat says so itself, where the answer would be.
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        if matches!(self.session.state(), RunState::Failed(_))
            && !self.session.never_began()
            && self.transcript.says_cut(entries)
        {
            return None;
        }
        let agent = self.failed_agent(cx);
        let sign_in = matches!(agent, Some((_, SignIn::Needed))).then(|| {
            Button::new("turn-sign-in")
                .outline()
                .with_size(TOOL)
                .label("Sign in…")
                .on_click(cx.listener(|this, _, window, cx| this.sign_in_agent(window, cx)))
        });
        let recover = self.recovery().map(|recovery| {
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
        let buttons = Vec::from_iter(sign_in.into_iter().chain(recover));
        let id = "turn-error-alert";
        // A refusal or a limit is no fault.
        let (title, alert): (_, fn(_, SharedString) -> Alert) = match self.session.cut_short() {
            None | Some(CutShort::Failed { .. }) => ("The turn failed", Alert::error),
            Some(_) => ("The turn stopped early", Alert::warning),
        };
        let (shown, alert) = match agent {
            Some((runtime, SignIn::Done)) => {
                let agent = runtime.name();
                let now = format!("{agent} was signed out. It is signed in now.");
                ("turn-signed-in", Alert::info(id, SharedString::from(now)))
            }
            _ => ("turn-error", alert(id, why.clone().into())),
        };
        let alert = alert.title(title).small();
        let buttons = match &self.failed_turn {
            Some(failed) => {
                // After a reconnect, not until it is checked again.
                let runtime = self.settings.read(cx).runtime();
                let current = failed.notice.read(cx).is_about(runtime, &self.daemon);
                let availability = if self.link == Link::Following && current {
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
                .child(div().id(shown).test_support().child(alert))
                .children(buttons),
        )
    }

    /// The agent whose sign-in the last turn failed for, where its machine's
    /// daemon can sign it in, and how that stands.
    fn failed_agent(&self, cx: &App) -> Option<(Runtime, SignIn)> {
        if !matches!(self.session.state(), RunState::Unauthenticated(_)) {
            return None;
        }
        let runtime = self.session.engine().external()?;
        let (auths, machine) = self.sign_in.as_ref()?.auths();
        let auths = auths.read(cx);
        if !auths.signs_in(machine, runtime) {
            return None;
        }
        let seen = self.signed_out_turn.as_ref();
        let sign_in = if !auths.agent_signed_in_since(machine, runtime) {
            SignIn::Needed
        } else if seen.is_some_and(|turn| Some(turn) == self.session.ended_turn()) {
            SignIn::Done
        } else {
            SignIn::Unclear
        };
        Some((runtime, sign_in))
    }

    /// Signs that agent in, in a dialog. The turn is then the user's to
    /// send again.
    fn sign_in_agent(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let (Some((runtime, SignIn::Needed)), Some(slot)) =
            (self.failed_agent(cx), &self.sign_in)
        {
            let (auths, machine) = slot.auths();
            agent_sign_in::open(auths, machine, runtime, window, cx);
        }
    }

    /// The last turn failed: reads the sign-ins again, as a sign-out
    /// elsewhere may be why, and marks its agent signed out where the
    /// daemon says that is why.
    pub(super) fn refresh_sign_ins(&self, cx: &mut Context<'_, Self>) {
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
        let ready = !self.in_channel()
            && self.holds()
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
        self.transcript.jump_to_end(cx);
        self.submit(prompt, window, cx);
    }
}
