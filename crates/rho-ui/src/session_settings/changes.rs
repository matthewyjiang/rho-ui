//! The settings changes the daemon has yet to answer, and what the
//! controls show meanwhile: the daemon's values with those changes on top.
//! Changes go one at a time, in order: [`Changes::push`] says when one goes
//! at once, and [`Changes::on_way`] names the one to send after an answer.
//! One that would show nothing new, as a click on the choice in effect,
//! goes nowhere. A switch of the model picked while the session's turn
//! runs is queued here, unsent, until the turn ends ([`Changes::queue`]):
//! the daemon can't take back one it was sent. A reasoning level picked
//! while a switch waits is the new model's: it goes once the daemon took
//! the switch, never to the model before it ([`Changes::choose_effort`]).
//! A change to the sessions a session starts is answered without their
//! choice, which comes later as a session event: until that event, a
//! change the daemon took stays shown.

use std::collections::VecDeque;

use rho_ui_core::{
    ModelChange, ModelRef, OptionChange, ReasoningLevel, SessionOptions, StartedSessionChange,
    StartedSessionDefaults,
};

use super::Change;

/// What [`Changes::push`] made of a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Push {
    /// It goes at once, with none before it.
    Now,
    /// It goes once those before it are answered.
    Later,
    /// It would show nothing new, so it doesn't go.
    Nothing,
}

/// What the daemon said to the change on its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Answer {
    Took,
    Refused,
}

#[derive(Default)]
pub(super) struct Changes {
    /// The options as the daemon last sent them.
    synced: Option<SessionOptions>,
    /// What the sessions this one starts open with, as the session last
    /// heard.
    started: Option<StartedSessionDefaults>,
    /// Changes to them the daemon took, until the session's event brings
    /// a choice other than `started`.
    taken: Vec<StartedSessionChange>,
    /// The changes the daemon has yet to answer, oldest first: the first is
    /// on its way.
    pending: VecDeque<Change>,
    /// The switch of the model queued for the turn's end, unsent.
    queued: Option<ModelChange>,
    /// The reasoning level picked for the model a waiting switch goes to,
    /// sent once the daemon took the switch; `None` keeps the level the
    /// switch carries over.
    effort: Option<ReasoningLevel>,
}

impl Changes {
    /// Takes the options the daemon sent; `false` if it had already.
    pub(super) fn sync(&mut self, options: Option<&SessionOptions>) -> bool {
        if self.synced.as_ref() == options {
            return false;
        }
        self.synced = options.cloned();
        true
    }

    /// Takes the choice the session heard for the sessions it starts,
    /// which drops the changes taken before it; `false` if it had already.
    pub(super) fn sync_started(&mut self, defaults: Option<&StartedSessionDefaults>) -> bool {
        if self.started.as_ref() == defaults {
            return false;
        }
        self.started = defaults.cloned();
        self.taken.clear();
        true
    }

    /// Queues `change`, unless it would show nothing new.
    pub(super) fn push(&mut self, change: Change) -> Push {
        let before = (self.shown(), self.started_shown());
        self.pending.push_back(change);
        if (self.shown(), self.started_shown()) == before {
            self.pending.pop_back();
            Push::Nothing
        } else if self.pending.len() == 1 {
            Push::Now
        } else {
            Push::Later
        }
    }

    /// The change on its way, if any.
    pub(super) fn on_way(&self) -> Option<&Change> {
        self.pending.front()
    }

    /// Ends the change on its way as the daemon answered it. The next, if
    /// any, is then [`Self::on_way`]: after a switch it took, the level
    /// picked for its model.
    pub(super) fn answered(&mut self, answer: Answer) {
        match (self.pending.pop_front(), answer) {
            (Some(Change::Started(change)), Answer::Took) => self.taken.push(change),
            (Some(Change::Model(_)), Answer::Took) => {
                if let Some(level) = self.effort.take() {
                    self.pending
                        .push_front(Change::Own(OptionChange::Reasoning(level)));
                }
            }
            // Nothing goes to the model the session stays on.
            (Some(Change::Model(_)), Answer::Refused) => self.effort = None,
            _ => {}
        }
    }

    /// Whether any change waits for the daemon's answer, or for the
    /// turn's end.
    pub(super) fn waiting(&self) -> bool {
        !self.pending.is_empty() || self.queued.is_some()
    }

    /// Queues `switch` for the turn's end, in place of the one queued
    /// before; a switch to the model shown clears it. `false` if that
    /// changed nothing.
    pub(super) fn queue(&mut self, switch: ModelChange) -> bool {
        let shown = self.shown();
        let current = shown.as_ref().map(|options| options.model().current());
        let queued = (current != Some(switch.model())).then_some(switch);
        if self.queued == queued {
            return false;
        }
        // A level picked for another model isn't this one's.
        if self.queued.as_ref().map(ModelChange::model) != queued.as_ref().map(ModelChange::model) {
            self.effort = None;
        }
        self.queued = queued;
        true
    }

    /// Clears the queued switch; `false` if there was none.
    pub(super) fn unqueue(&mut self) -> bool {
        self.effort = None;
        self.queued.take().is_some()
    }

    /// The model a waiting switch goes to: the queued one, else the last
    /// on its way.
    pub(super) fn switching_to(&self) -> Option<&ModelRef> {
        self.queued().or_else(|| {
            self.pending.iter().rev().find_map(|change| match change {
                Change::Model(switch) => Some(switch.model()),
                Change::Own(_) | Change::Started(_) => None,
            })
        })
    }

    /// The reasoning level picked for the model a waiting switch goes to,
    /// if any.
    pub(super) fn effort(&self) -> Option<ReasoningLevel> {
        self.effort
    }

    /// Picks `level` for the model a waiting switch goes to, or with
    /// `None`, the level the switch carries over; `false` if that changed
    /// nothing.
    pub(super) fn choose_effort(&mut self, level: Option<ReasoningLevel>) -> bool {
        let changed = self.effort != level;
        self.effort = level;
        changed
    }

    /// The switch queued for the turn's end, if any.
    pub(super) fn queued(&self) -> Option<&ModelRef> {
        self.queued.as_ref().map(ModelChange::model)
    }

    /// Takes the queued switch, as the turn ended, to send as any change.
    pub(super) fn release(&mut self) -> Option<Change> {
        self.queued.take().map(Change::Model)
    }

    /// Whether a switch of the session's model waits, queued or for its
    /// answer, which says what the new model offers.
    pub(super) fn switching_model(&self) -> bool {
        self.queued.is_some()
            || self
                .pending
                .iter()
                .any(|change| matches!(change, Change::Model(_)))
    }

    /// Whether a change to the sessions it starts waits.
    pub(super) fn changing_started(&self) -> bool {
        self.pending
            .iter()
            .any(|change| matches!(change, Change::Started(_)))
    }

    /// The session's options to show: the daemon's, with the changes on
    /// their way on top.
    pub(super) fn shown(&self) -> Option<SessionOptions> {
        self.overlaid(|_| true)
    }

    /// The options the model button names: [`Self::shown`], but on the
    /// model the daemon runs, which a switch changes only once the daemon
    /// answers it, after any handoff it makes.
    pub(super) fn named(&self) -> Option<SessionOptions> {
        self.overlaid(|change| !matches!(change, OptionChange::Model(_)))
    }

    /// The daemon's options with the changes on their way that `over`
    /// takes on top.
    fn overlaid(&self, over: impl Fn(&OptionChange) -> bool) -> Option<SessionOptions> {
        let mut shown = self.synced.clone()?;
        for change in &self.pending {
            let change = match change {
                Change::Own(change) => change.clone(),
                Change::Model(switch) => OptionChange::Model(switch.model().clone()),
                Change::Started(_) => continue,
            };
            if over(&change) {
                shown.apply_change(&change);
            }
        }
        Some(shown)
    }

    /// The choice for the sessions it starts to show: the session's, with
    /// the changes taken and those on their way on top.
    pub(super) fn started_shown(&self) -> Option<StartedSessionDefaults> {
        let mut shown = self.started.clone()?;
        let pending = self.pending.iter().filter_map(|change| match change {
            Change::Started(change) => Some(change),
            Change::Own(_) | Change::Model(_) => None,
        });
        for change in self.taken.iter().chain(pending) {
            shown.apply_change(change);
        }
        Some(shown)
    }
}

#[cfg(test)]
mod tests {
    use rho_ui_core::{ModelRef, PermissionMode, Runtime, Session, SessionId, StartedMode, Switch};

    use super::*;

    fn mode(mode: PermissionMode) -> StartedSessionChange {
        StartedSessionChange::PermissionMode(Some(mode))
    }

    fn model(name: &str) -> StartedSessionChange {
        StartedSessionChange::Model {
            runtime: Runtime::Rho,
            model: Some(ModelRef::new("fake", name)),
        }
    }

    fn defaults(mode: StartedMode, model: Option<&str>) -> StartedSessionDefaults {
        StartedSessionDefaults::new(mode, model.map(|name| ModelRef::new("fake", name)))
    }

    /// Changes go one at a time, in order, and the next goes once the one
    /// before it is answered, whatever the answer. One that shows nothing
    /// new goes nowhere.
    #[test]
    fn changes_go_one_at_a_time_in_order() {
        let mut changes = Changes::default();
        changes.sync_started(Some(&defaults(StartedMode::Default, None)));
        assert_eq!(
            changes.push(Change::Started(mode(PermissionMode::Plan))),
            Push::Now
        );
        assert_eq!(changes.push(Change::Started(model("large"))), Push::Later);
        assert_eq!(changes.push(Change::Started(model("large"))), Push::Nothing);
        assert!(matches!(
            changes.on_way(),
            Some(Change::Started(StartedSessionChange::PermissionMode(_)))
        ));
        changes.answered(Answer::Refused);
        assert!(matches!(
            changes.on_way(),
            Some(Change::Started(StartedSessionChange::Model { .. }))
        ));
        changes.answered(Answer::Took);
        assert!(changes.on_way().is_none());
        assert!(!changes.waiting());
    }

    /// What the sessions it starts show, as changes go and their answers
    /// and the session's events come: a refused change goes from view, a
    /// taken one stays until the session's event, and the session's event
    /// keeps the changes still on their way on top.
    #[test]
    fn the_started_choice_shows_what_waits_and_what_was_taken() {
        let plan = StartedMode::Chosen(PermissionMode::Plan);
        let mut changes = Changes::default();
        changes.sync_started(Some(&defaults(StartedMode::Default, None)));
        changes.push(Change::Started(mode(PermissionMode::Plan)));
        changes.push(Change::Started(model("large")));
        assert_eq!(changes.started_shown(), Some(defaults(plan, Some("large"))));

        // The mode is refused: the model still shows.
        changes.answered(Answer::Refused);
        assert_eq!(
            changes.started_shown(),
            Some(defaults(StartedMode::Default, Some("large")))
        );

        // The model is taken: it shows until the session's event.
        changes.answered(Answer::Took);
        assert!(!changes.waiting());
        assert_eq!(
            changes.started_shown(),
            Some(defaults(StartedMode::Default, Some("large")))
        );

        // A change on its way stays on top of the event that comes.
        changes.push(Change::Started(mode(PermissionMode::Plan)));
        changes.sync_started(Some(&defaults(StartedMode::Default, Some("large"))));
        assert_eq!(changes.started_shown(), Some(defaults(plan, Some("large"))));
    }

    /// A switch queued for the turn's end waits, unsent: another takes its
    /// place, one cleared leaves nothing waiting, and the one left goes as
    /// any change once released.
    #[test]
    fn a_switch_queued_for_the_turn_waits_unsent() {
        let model = |name: &str| ModelRef::new("claude-code", name);
        // A session with no options yet switches without asking.
        let switch = |name: &str| match Session::new(SessionId::from("s")).switch_to(model(name)) {
            Switch::Go(change) => change,
            Switch::Ask(ask) => ask.confirm(),
        };
        let mut changes = Changes::default();
        assert!(changes.queue(switch("opus")));
        assert!(!changes.queue(switch("opus")), "the same switch again");
        assert!(changes.queue(switch("sonnet")), "another takes its place");
        assert!(changes.waiting());
        assert!(changes.on_way().is_none(), "nothing is sent");
        assert!(changes.unqueue());
        assert!(!changes.waiting());
        assert!(changes.release().is_none());

        changes.queue(switch("sonnet"));
        let released = changes.release();
        assert!(
            matches!(&released, Some(Change::Model(to)) if *to.model() == model("sonnet")),
            "{released:?}"
        );
        assert!(!changes.waiting());
    }
}
