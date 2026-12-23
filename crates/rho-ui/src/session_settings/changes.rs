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
//! change the daemon took stays shown. So is a change of the options of
//! the session's agent, which its event says.

use std::collections::{BTreeMap, VecDeque};

use rho_ui_core::{
    Choices, ModelRef, OptionChange, PermissionMode, ReasoningLevel, SessionOptions,
    StartedSessionChange, StartedSessionDefaults,
};

use super::{bypass::ModelSwitch, started::Source, Change};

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

/// The daemon publishes the resolved choice before the source. A successful
/// removal can answer before either event: keep edits off the old choice.
#[derive(Default, PartialEq, Eq)]
enum Override {
    #[default]
    None,
    Set,
    Removing,
}

#[derive(Default)]
pub(super) struct Changes {
    child_override: Override,
    /// The event for the front change can precede its answer, even by
    /// another client's later edit. Never replay it over that newer choice.
    started_observed: bool,
    /// The options as the daemon last sent them.
    synced: Option<SessionOptions>,
    /// What the sessions this one starts open with, as the session last
    /// heard.
    started: Option<StartedSessionDefaults>,
    /// Changes to them the daemon took, until the session's event brings
    /// a choice other than `started`.
    taken: Vec<StartedSessionChange>,
    /// The options of the session's agent, as the session last heard, or
    /// as a change the daemon took since set them.
    runtime: Option<BTreeMap<String, String>>,
    /// The changes the daemon has yet to answer, oldest first: the first is
    /// on its way.
    pending: VecDeque<Change>,
    /// The switch of the model queued for the turn's end, unsent.
    queued: Option<ModelSwitch>,
    /// The reasoning level picked for the model a waiting switch goes to,
    /// with that model, sent once the daemon took the switch to it and no
    /// other switch waits; `None` keeps the level the switch carries over.
    /// It goes once no switch to its model waits ([`Self::prune_effort`]).
    effort: Option<(ModelRef, ReasoningLevel)>,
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

    /// The mode the daemon last said the session is in.
    pub(super) fn mode(&self) -> Option<PermissionMode> {
        let options = self.synced.as_ref()?;
        options.permission_mode().map(Choices::current)
    }

    /// Takes the choice the session heard for the sessions it starts,
    /// which drops the changes taken before it; `false` if it had already.
    pub(super) fn sync_started(
        &mut self,
        defaults: Option<&StartedSessionDefaults>,
        source: Option<&Source>,
    ) -> bool {
        let overridden = matches!(source, Some(Source::Overridden));
        let was_overridden = self.child_override != Override::None;
        if self.started.as_ref() == defaults && was_overridden == overridden {
            return false;
        }
        if was_overridden != overridden {
            self.child_override = if overridden {
                Override::Set
            } else {
                Override::None
            };
        }
        self.started_observed |= match self.on_way() {
            Some(Change::Inherit) => !overridden,
            Some(Change::Started(change)) => defaults.is_some_and(|reported| {
                let mut picked = reported.clone();
                picked.apply_change(change);
                !matches!(source, Some(Source::Inherited { .. })) && picked == *reported
            }),
            _ => false,
        };
        self.started = defaults.cloned();
        self.taken.clear();
        true
    }

    /// Takes the options of the session's agent the session heard;
    /// `false` if it had already.
    pub(super) fn sync_runtime(&mut self, options: Option<&BTreeMap<String, String>>) -> bool {
        if self.runtime.as_ref() == options {
            return false;
        }
        self.runtime = options.cloned();
        true
    }

    /// Queues `change`, unless it would show nothing new.
    pub(super) fn push(&mut self, change: Change) -> Push {
        if matches!(change, Change::Started(_) | Change::Inherit) && self.removing_override() {
            return Push::Nothing;
        }
        let shown = |this: &Self| {
            (
                this.shown(),
                this.started_shown(),
                this.removing_override(),
                this.runtime_shown(),
            )
        };
        let before = shown(self);
        self.pending.push_back(change);
        let push = if shown(self) == before {
            self.pending.pop_back();
            Push::Nothing
        } else if self.pending.len() == 1 {
            Push::Now
        } else {
            Push::Later
        };
        self.prune_effort();
        push
    }

    /// The change on its way, if any.
    pub(super) fn on_way(&self) -> Option<&Change> {
        self.pending.front()
    }

    /// Ends the change on its way as the daemon answered it. The next, if
    /// any, is then [`Self::on_way`]: after a switch it took, the level
    /// picked for its model.
    pub(super) fn answered(&mut self, answer: Answer) {
        let observed = std::mem::take(&mut self.started_observed);
        match (self.pending.pop_front(), answer) {
            (Some(Change::Started(change)), Answer::Took) if !observed => self.taken.push(change),
            (Some(Change::Inherit), Answer::Took) if !observed => {
                self.taken.clear();
                if self.child_override == Override::Set {
                    self.child_override = Override::Removing;
                }
            }
            (Some(Change::RuntimeOptions { options, .. }), Answer::Took) => {
                self.runtime = Some(options);
            }
            (Some(Change::Model(switch)), Answer::Took) if self.switch_target().is_none() => {
                if let Some((_, level)) = self.effort.take_if(|(to, _)| to == switch.model()) {
                    self.pending
                        .push_front(Change::Own(OptionChange::Reasoning(level)));
                }
            }
            // A switch refused, or taken with another after it: nothing
            // goes to the model the session runs on now.
            _ => {}
        }
        self.prune_effort();
    }

    /// Whether any change waits for the daemon's answer, or for the
    /// turn's end.
    pub(super) fn waiting(&self) -> bool {
        !self.pending.is_empty() || self.queued.is_some()
    }

    /// Queues `switch` for the turn's end, in place of the one queued
    /// before; a switch to the model shown clears it. `false` if that
    /// changed nothing.
    pub(super) fn queue(&mut self, switch: ModelSwitch) -> bool {
        let shown = self.shown();
        let current = shown.as_ref().map(|options| options.model().current());
        let queued = (current != Some(switch.model())).then_some(switch);
        if self.queued == queued {
            return false;
        }
        self.queued = queued;
        self.prune_effort();
        true
    }

    /// Clears the queued switch; `false` if there was none.
    pub(super) fn unqueue(&mut self) -> bool {
        let unqueued = self.queued.take().is_some();
        self.prune_effort();
        unqueued
    }

    /// The model a waiting switch goes to: the queued one, else the last
    /// on its way.
    pub(super) fn switch_target(&self) -> Option<&ModelRef> {
        self.queued().or_else(|| {
            self.pending.iter().rev().find_map(|change| match change {
                Change::Model(switch) => Some(switch.model()),
                Change::Own(_)
                | Change::Started(_)
                | Change::Inherit
                | Change::RuntimeOptions { .. } => None,
            })
        })
    }

    /// The reasoning level picked for the model a waiting switch goes to,
    /// if any.
    pub(super) fn effort(&self) -> Option<ReasoningLevel> {
        let to = self.switch_target()?;
        self.effort
            .as_ref()
            .filter(|(model, _)| model == to)
            .map(|(_, level)| *level)
    }

    /// Picks `level` for the model a waiting switch goes to; `false` if
    /// that changed nothing, as while no switch waits.
    pub(super) fn choose_effort(&mut self, level: ReasoningLevel) -> bool {
        let Some(to) = self.switch_target() else {
            return false;
        };
        let effort = Some((to.clone(), level));
        let changed = self.effort != effort;
        self.effort = effort;
        changed
    }

    /// Drops the level picked for a model no waiting switch goes to now:
    /// a switch replaced, cleared, refused or done.
    fn prune_effort(&mut self) {
        let to = self.switch_target().cloned();
        if self
            .effort
            .as_ref()
            .is_some_and(|(model, _)| Some(model) != to.as_ref())
        {
            self.effort = None;
        }
    }

    /// The switch queued for the turn's end, if any.
    pub(super) fn queued(&self) -> Option<&ModelRef> {
        self.queued.as_ref().map(ModelSwitch::model)
    }

    /// Takes the queued switch, as the turn ended, to send as any change.
    pub(super) fn release(&mut self) -> Option<Change> {
        self.queued.take().map(Change::Model)
    }

    /// Whether a change to the sessions it starts waits.
    pub(super) fn changing_started(&self) -> bool {
        self.pending_started().next().is_some()
    }

    /// A local pick overrides inheritance before the daemon reports it.
    pub(super) fn overriding(&self) -> bool {
        self.changing_started() || !self.taken.is_empty()
    }

    pub(super) fn removing_override(&self) -> bool {
        self.child_override == Override::Removing || self.pending.contains(&Change::Inherit)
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
            let (change, mode) = match change {
                Change::Own(change) => (change.clone(), None),
                Change::Model(switch) => (
                    OptionChange::Model(switch.model().clone()),
                    switch.mode().map(OptionChange::PermissionMode),
                ),
                Change::Started(_) | Change::Inherit | Change::RuntimeOptions { .. } => continue,
            };
            for change in [change].into_iter().chain(mode) {
                if over(&change) {
                    shown.apply_change(&change);
                }
            }
        }
        Some(shown)
    }

    fn pending_started(&self) -> impl Iterator<Item = &StartedSessionChange> {
        self.pending
            .iter()
            .skip(usize::from(self.started_observed))
            .filter_map(|change| match change {
                Change::Started(change) => Some(change),
                _ => None,
            })
    }

    /// The choice for the sessions it starts to show: the session's, with
    /// the changes taken and those on their way on top.
    pub(super) fn started_shown(&self) -> Option<StartedSessionDefaults> {
        let mut shown = self.started.clone()?;
        for change in self.taken.iter().chain(self.pending_started()) {
            shown.apply_change(change);
        }
        Some(shown)
    }

    /// The options of the session's agent to show: the session's, or the
    /// last change of them on its way.
    pub(super) fn runtime_shown(&self) -> Option<BTreeMap<String, String>> {
        let pending = self.pending.iter().rev().find_map(|change| match change {
            Change::RuntimeOptions { options, .. } => Some(options),
            Change::Own(_) | Change::Model(_) | Change::Started(_) | Change::Inherit => None,
        });
        pending.or(self.runtime.as_ref()).cloned()
    }
}

#[cfg(test)]
mod tests {
    use rho_ui_core::{
        ModelRef, PermissionMode, ReasoningLevel, Runtime, Session, SessionId, StartedMode,
    };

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
        changes.sync_started(Some(&defaults(StartedMode::Default, None)), None);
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
        changes.sync_started(Some(&defaults(StartedMode::Default, None)), None);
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
        changes.sync_started(Some(&defaults(StartedMode::Default, Some("large"))), None);
        assert_eq!(changes.started_shown(), Some(defaults(plan, Some("large"))));
    }

    /// The event can come before the answer. Another client dropping the
    /// override then changes only the source if the choices now match.
    #[test]
    fn the_source_changes_even_when_the_choice_stays() {
        let mut changes = Changes::default();
        let chosen = defaults(StartedMode::Chosen(PermissionMode::Plan), None);
        changes.sync_started(Some(&StartedSessionDefaults::default()), None);
        changes.push(Change::Started(mode(PermissionMode::Plan)));
        changes.sync_started(Some(&chosen), Some(&Source::Overridden));
        changes.answered(Answer::Took);
        changes.sync_started(Some(&chosen), None);
        assert!(!changes.overriding());

        changes.sync_started(Some(&chosen), Some(&Source::Overridden));
        changes.push(Change::Inherit);
        changes.answered(Answer::Took);
        assert_eq!(changes.push(Change::Started(model("large"))), Push::Nothing);
        changes.sync_started(Some(&chosen), None);
        assert_eq!(changes.push(Change::Started(model("large"))), Push::Now);
    }

    /// A second client reverses an edit after its event but before its
    /// answer. Neither the optimistic pick nor the removal may come back.
    #[test]
    fn a_late_answer_preserves_the_newer_choice() {
        let mut changes = Changes::default();
        let chosen = defaults(StartedMode::Chosen(PermissionMode::Plan), None);
        let original = StartedSessionDefaults::default();
        changes.sync_started(Some(&original), None);
        changes.push(Change::Started(mode(PermissionMode::Plan)));
        changes.sync_started(Some(&chosen), Some(&Source::Overridden));
        changes.sync_started(Some(&original), None);
        changes.answered(Answer::Took);
        assert!(!changes.overriding());
        assert_eq!(changes.started_shown(), Some(original.clone()));

        changes.sync_started(Some(&chosen), Some(&Source::Overridden));
        changes.push(Change::Inherit);
        changes.sync_started(Some(&original), None);
        changes.sync_started(Some(&chosen), Some(&Source::Overridden));
        changes.answered(Answer::Took);
        assert_eq!(changes.push(Change::Started(model("large"))), Push::Now);
    }

    /// A level picked while a switch waits goes only once the daemon took
    /// the switch to the model it was picked for, with no other waiting
    /// after it; a switch refused, replaced or cleared drops it.
    #[test]
    fn a_level_picked_for_a_switch_goes_after_it_alone() {
        let to = |name: &str| ModelRef::new("fake", name);
        let switch = |name: &str| {
            let switch = Session::new(SessionId::from("s")).switch_to(to(name));
            ModelSwitch::from(switch.agreed())
        };
        let max = Change::Own(OptionChange::Reasoning(ReasoningLevel::Max));

        // On its way, taken or refused.
        for (answer, after) in [(Answer::Took, Some(&max)), (Answer::Refused, None)] {
            let mut changes = Changes::default();
            changes.pending.push_back(Change::Model(switch("five")));
            assert!(changes.choose_effort(ReasoningLevel::Max));
            assert_eq!(changes.effort(), Some(ReasoningLevel::Max));
            changes.answered(answer);
            assert_eq!(changes.on_way(), after, "{answer:?}");
        }

        // Picked for the second of two switches: it goes after that one.
        let mut changes = Changes::default();
        changes.pending.push_back(Change::Model(switch("large")));
        changes.pending.push_back(Change::Model(switch("five")));
        changes.choose_effort(ReasoningLevel::Max);
        changes.answered(Answer::Took);
        assert!(
            matches!(changes.on_way(), Some(Change::Model(next)) if *next.model() == to("five")),
            "nothing goes to Large"
        );
        changes.answered(Answer::Took);
        assert_eq!(changes.on_way(), Some(&max));

        // Queued, then replaced or cleared.
        let mut changes = Changes::default();
        changes.queue(switch("five"));
        changes.choose_effort(ReasoningLevel::Max);
        changes.queue(switch("large"));
        assert_eq!(changes.effort(), None, "replaced");
        changes.choose_effort(ReasoningLevel::Max);
        changes.unqueue();
        changes.queue(switch("large"));
        assert_eq!(changes.effort(), None, "cleared");
    }

    /// A switch queued for the turn's end waits, unsent: another takes its
    /// place, one cleared leaves nothing waiting, and the one left goes as
    /// any change once released.
    #[test]
    fn a_switch_queued_for_the_turn_waits_unsent() {
        let model = |name: &str| ModelRef::new("claude-code", name);
        let switch = |name: &str| {
            let switch = Session::new(SessionId::from("s")).switch_to(model(name));
            ModelSwitch::from(switch.agreed())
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
