//! A subagent's session, from its view's side. While the subagent's run
//! writes it, the view observes it and takes no messages. Once a run on
//! rho's own loop ended, the user can follow it up there. Watching holds
//! nothing, so the parent can still follow the subagent up itself; the
//! user's first message attaches the view, and from then on the session's
//! questions come to the user. Refused, as while the parent follows the
//! subagent up, the view observes it again, the message back in its box.

use std::ops::ControlFlow;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{alert::Alert, h_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{Attached, DaemonError, During, Prompt, Runtime};

use super::{runs_as, Outgoing, Role, SessionEvent, SessionView, Unsent};
use crate::{design::space, session_settings::model_summary};

/// What the view knows of a subagent's session.
#[derive(Default)]
pub(super) struct Subagent {
    /// Whether the user's follow-up waits in the box, hidden, for a run
    /// another started to end: the daemon refused it as busy.
    kept: bool,
    /// What runs its turns, as its row in the sidebar says. rho sends an
    /// observer no `engine` event, so the job list is all that says it.
    runtime: Option<Runtime>,
}

/// Who writes a session as its view follows it. A restored desktop
/// session, like an ended subagent's, starts with an observer only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Writer {
    /// Its run: the view observes it.
    Run,
    /// Finish the outstanding observe before honoring a row click. Its
    /// reply cannot stand in for an attach, or race that attach's replay.
    Observing { join: bool },
    /// The view holds nothing. The user may ask it to attach.
    Observer,
    /// The user, whose first message may wait for the view to attach, or the
    /// app; `requested` once the app asked the daemon for that.
    Joining { requested: bool, by: Joins },
    /// The user: the view is attached.
    User,
}

/// Who asked to join.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Joins {
    User,
    /// The app, as a turn runs ([`SessionView::join_running`]).
    App,
}

/// Whether the app may join by itself ([`SessionView::join_running`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum OwnJoin {
    #[default]
    Open,
    /// The daemon refused a join: only the user joins now.
    Refused,
}

impl Subagent {
    /// Whether rho continues the session once its run ended: only its own
    /// loop does. A runtime the sidebar doesn't say yet counts as one that
    /// doesn't.
    fn continuable(&self) -> bool {
        self.runtime == Some(Runtime::Rho)
    }
}

impl SessionView {
    fn as_subagent(&self) -> Option<&Subagent> {
        match &self.role {
            Role::Subagent(_, subagent) => Some(subagent),
            Role::Main | Role::Side(_) => None,
        }
    }

    /// Whether the view holds the session, as one attached to it: it
    /// answers its questions, stops its work, changes its settings, and
    /// reads its servers. It holds a subagent's only once its attach
    /// answered.
    pub(super) fn holds(&self) -> bool {
        self.writer == Writer::User
    }

    /// Whether the view attaches to the session when it follows it, rather
    /// than observes it.
    pub(super) fn attaches(&self) -> bool {
        matches!(self.writer, Writer::Joining { .. } | Writer::User)
    }

    /// Whether the view takes the user's messages: a subagent's session
    /// only once rho can continue it.
    pub(super) fn takes_messages(&self) -> bool {
        self.as_subagent().is_none_or(|subagent| match self.writer {
            Writer::Run | Writer::Observing { .. } => false,
            Writer::Observer => subagent.continuable(),
            Writer::Joining { .. } | Writer::User => true,
        })
    }

    /// Whether the next message follows up a subagent whose run ended,
    /// attaching the view first ([`Self::follow_up`]).
    pub(super) fn follows_up(&self) -> bool {
        self.writer == Writer::Observer && self.takes_messages()
    }

    pub(crate) fn watch(&mut self) {
        self.writer = Writer::Observing { join: false };
    }

    /// Attaches a view that only observes, as a deliberate click on its row
    /// asks, or on a subagent's whose own turn is under way. Returns whether
    /// that needs an attach now. An outstanding first observe defers it
    /// until the response, successful or not.
    pub(crate) fn join(&mut self) -> bool {
        match self.writer {
            Writer::User => return false,
            Writer::Joining { ref mut by, .. } => {
                *by = Joins::User;
                return false;
            }
            Writer::Observing { .. } => {}
            Writer::Run if self.attachments == 0 && !self.failed_to_attach() => {}
            Writer::Run | Writer::Observer => {
                if self.failed_to_attach() {
                    self.loading = super::Loading::Attaching;
                }
                self.writer = Writer::Joining {
                    requested: false,
                    by: Joins::User,
                };
                return true;
            }
        }
        self.writer = Writer::Observing { join: true };
        false
    }

    /// Joins a restored session while its turn runs, as a click on its row
    /// does, so that the user can answer and stop it at once. That starts
    /// nothing: the daemon has the session loaded as long as this connection
    /// follows it, and it replays one it hasn't loaded with no turn running.
    /// On another connection the view observes it again
    /// ([`Self::leave_own_join`]): attaching there could load the session, and
    /// carry on a turn that a restart cut short.
    pub(super) fn join_running(&mut self, cx: &mut Context<'_, Self>) {
        let runs = self.link == super::Link::Following
            && !self.unloaded
            && !self.session.is_replaying()
            && self.session.state().is_busy();
        if runs
            && self.is_listed()
            && self.writer == Writer::Observer
            && self.own_join == OwnJoin::Open
        {
            self.writer = Writer::Joining {
                requested: false,
                by: Joins::App,
            };
            cx.emit(SessionEvent::FollowAgain);
        }
    }

    /// Does what an answer that came during a stall called for, now the link
    /// moves again: the app asked the daemon for nothing meanwhile.
    pub(super) fn catch_up_joins(&mut self, cx: &mut Context<'_, Self>) {
        let refused = self.writer == Writer::Observer && self.session.is_attaching();
        if refused && self.is_listed() {
            cx.emit(SessionEvent::FollowAgain);
        }
        self.join_running(cx);
    }

    /// Gives up a join of the app's own, as another connection takes over from
    /// the one it was asked on. A stalled one may still answer. Returns
    /// whether there was one.
    pub(crate) fn leave_own_join(&mut self) -> bool {
        let own = matches!(self.writer, Writer::Joining { by: Joins::App, .. });
        if own {
            self.writer = Writer::Observer;
        }
        own
    }

    /// Reads a subagent's runtime from its row in the sidebar, redrawing
    /// once it changed: what the view takes depends on it.
    pub(super) fn sync_runtime(&mut self, cx: &mut Context<'_, Self>) {
        let (Some((sidebar, _)), Some(_)) = (&self.session_list, self.as_subagent()) else {
            return;
        };
        let runtime = sidebar
            .read(cx)
            .row(&self.key())
            .and_then(|row| row.runtime);
        if let Role::Subagent(_, subagent) = &mut self.role {
            if subagent.runtime != runtime {
                subagent.runtime = runtime;
                cx.notify();
            }
        }
    }

    /// The daemon unloaded this observed subagent's session, so its run
    /// ended: only observers hear that, and only once nothing writes it.
    pub(super) fn run_ended(&mut self, cx: &mut Context<'_, Self>) {
        if let Role::Subagent(_, subagent) = &mut self.role {
            if self.writer == Writer::Run {
                self.writer = Writer::Observer;
                subagent.kept = false;
                cx.notify();
            }
        }
    }

    /// Follows up the subagent whose run ended with `prompt`, which goes
    /// once the app attached the view to its session ([`Self::joined`]).
    pub(super) fn follow_up(
        &mut self,
        prompt: Prompt,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.writer = Writer::Joining {
            requested: false,
            by: Joins::User,
        };
        self.error = None;
        self.outgoing = Some(Outgoing::Waiting(Unsent::new(prompt, During::Wait, cx)));
        cx.emit(SessionEvent::FollowAgain);
        self.after_change(window, cx);
    }

    /// The app asks the daemon to follow the session again
    /// ([`Self::reattach`]): a follow-up's attach is on its way.
    pub(super) fn follow_asked(&mut self) {
        if self.is_listed() && self.writer == Writer::Observer {
            self.watch();
        }
        if let Writer::Joining { requested, .. } = &mut self.writer {
            *requested = true;
        }
    }

    /// Whether the waiting prompt follows up a subagent the view hasn't
    /// attached to yet, so it waits for the attach: never sent to a
    /// session nothing here follows, whose questions would reach no one.
    /// The app is asked for the attach if it couldn't ask the daemon yet,
    /// as while the link stalled.
    pub(super) fn joins_first(&self, cx: &mut Context<'_, Self>) -> bool {
        let Writer::Joining { requested, by } = self.writer else {
            return false;
        };
        // The app asked for its own as it began.
        if !requested && by == Joins::User {
            cx.emit(SessionEvent::FollowAgain);
        }
        true
    }

    /// Whether the view joins, and the app has yet to ask the daemon.
    pub(super) fn joins_unasked(&self) -> bool {
        matches!(
            self.writer,
            Writer::Joining {
                requested: false,
                ..
            }
        )
    }

    /// Takes back a follow-up the app hasn't asked the daemon to attach
    /// for yet, as while the link stalls: the view watches the ended run
    /// again, the message back in its box. One requested is on its way.
    /// Returns whether it took one back.
    pub(super) fn withdraw_follow_up(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if !self.joins_unasked() {
            return false;
        }
        self.give_back_waiting(window, cx);
        true
    }

    /// A follow-up's message went back in its box unsent: the view holds
    /// nothing, nor attaches when it follows the session again, until the
    /// user sends it.
    pub(super) fn unjoin(&mut self) {
        if matches!(self.writer, Writer::Joining { .. }) {
            self.writer = Writer::Observer;
            self.unloaded = self.is_subagent();
        }
    }

    /// The app lets the session go while it is off screen. Watching holds
    /// nothing, so a subagent's the user wrote is observed once shown
    /// again: its parent may have followed it up meanwhile, and the user's
    /// next message attaches again.
    pub(crate) fn let_go(&mut self, _cx: &mut Context<'_, Self>) {
        self.pace = super::Pace::LetGo;
        if self.is_subagent() && self.writer == Writer::User {
            self.writer = Writer::Run;
        }
    }

    /// Rho wouldn't attach the session while it is off screen: showing it
    /// attaches again, so whoever wrote it goes on.
    pub(crate) fn put_off(&mut self) {
        self.pace = super::Pace::PutOff;
    }

    /// The empty box's text in a subagent's session: who the message goes
    /// to.
    pub(super) fn follow_up_hint(&self) -> Option<SharedString> {
        self.as_subagent()?;
        let to = self.session.agent().unwrap_or("this agent");
        Some(format!("Message {to}").into())
    }

    /// Why the view doesn't change a subagent's session's settings, if it
    /// doesn't hold it.
    pub(super) fn unheld_why(&self) -> Option<SharedString> {
        let why = match self.writer {
            Writer::User => return None,
            Writer::Joining { .. } => "It's being attached.",
            Writer::Run | Writer::Observer | Writer::Observing { .. } => "Send it a message first.",
        };
        Some(why.into())
    }

    /// Whether opening the session again reads it afresh, rather than
    /// showing this view: one observed whose events ended, unless it
    /// takes a follow-up, whose box may hold one.
    pub(crate) fn opens_afresh(&self) -> bool {
        !self.follows_again() && !self.follows_up()
    }

    /// Settles a follow-up's attach by its `result`. Answered, the user
    /// writes the session. Refused, as while the parent follows the
    /// subagent up itself, the view observes it again, to show that run,
    /// and the message goes back in its box, for once the run ended.
    /// Breaks when that settled the attach whole.
    pub(super) fn joined(
        &mut self,
        result: &Result<Attached, DaemonError>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> ControlFlow<()> {
        let Writer::Joining { requested, by } = &mut self.writer else {
            return ControlFlow::Continue(());
        };
        match result {
            Ok(_) => {
                self.writer = Writer::User;
                if self.is_listed() {
                    self.connect_composer(cx);
                }
            }
            // The connection ends next; the next one attaches again, unless
            // the join was the app's own ([`Self::leave_own_join`]).
            Err(DaemonError::Closed | DaemonError::Stopping(_)) => *requested = false,
            Err(error) => {
                let own = *by == Joins::App;
                self.own_join = OwnJoin::Refused;
                self.command_refresh.cancel_send();
                self.writer = if self.is_subagent() {
                    Writer::Run
                } else {
                    Writer::Observer
                };
                // A row click before any replay succeeded is an ordinary
                // explicit open. Keep its failure and the retry affordance.
                if self.is_listed() && self.attachments == 0 {
                    return ControlFlow::Continue(());
                }
                // A run writes it: one its parent started, as the user's
                // own ended. Watched, the view says so while it runs.
                if let (Role::Subagent(_, subagent), DaemonError::Busy(_)) = (&mut self.role, error)
                {
                    subagent.kept = matches!(self.outgoing, Some(Outgoing::Waiting(_)));
                } else if !own {
                    self.error = Some(format!("Couldn't follow it up: {error}"));
                }
                self.give_back_waiting(window, cx);
                cx.emit(SessionEvent::FollowAgain);
                cx.notify();
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    }

    /// What became of the user's follow-up the daemon refused, while the
    /// run its parent started runs: the box holds it, hidden until the run
    /// ends.
    pub(super) fn render_kept(&self) -> Option<impl IntoElement> {
        let kept = self.as_subagent().is_some_and(|subagent| subagent.kept);
        (kept && self.session.state().is_busy()).then(|| {
            div().id("subagent-kept").test_support().child(
                Alert::info(
                    "subagent-kept-alert",
                    "Its parent is following it up. Your message is kept; send it once that run ends.",
                )
                .small(),
            )
        })
    }

    /// Where a subagent's session that takes no messages would have its
    /// composer: the agent and model it runs as, whether it will take
    /// them once its run ends, and how full its context is.
    pub(super) fn render_subagent_status(&self, cx: &Context<'_, Self>) -> impl IntoElement {
        let label = runs_as(
            self.session.agent(),
            self.session
                .options()
                .and_then(|options| model_summary(options, self.session.engine())),
        );
        let later = self.as_subagent().is_some_and(|subagent| {
            self.writer == Writer::Run && subagent.continuable() && !subagent.kept
        });
        h_flex()
            .id("subagent-status")
            .test_support()
            .gap(space::SIBLING)
            .px_3()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(Icon::new(Lucide::Bot).xsmall().flex_shrink_0())
            .child(
                div()
                    .id("subagent-runs-as")
                    .test_support()
                    .aria_label(label.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(label),
            )
            .when(later, |this| {
                this.child(
                    div()
                        .id("subagent-takes-messages")
                        .test_support()
                        .flex_shrink_0()
                        .text_xs()
                        .child("Message it once its run ends"),
                )
            })
            .child(self.usage_ring(cx))
    }
}
