//! The settings changes the daemon has yet to answer, and what the
//! controls show meanwhile: the daemon's values with those changes on top.
//! The daemon answers a change of the session's own only once its turn
//! ends, so those go at once, in order, waiting for no answer: one still
//! here then comes too late for the next turn, and quitting drops it. A
//! switch of the model is the exception ([`Queue::send`]). Changes for the
//! sessions it starts go apart from them, one at a time. [`Changes::next`]
//! says what to send. A change that would show nothing new, as a click on
//! the choice in effect, goes nowhere. A switch of the model picked while
//! the session's turn runs is queued here, unsent, until the turn ends
//! ([`Changes::queue`]): the daemon can't take back one it was sent. A
//! reasoning level picked while a switch waits is the new model's: it
//! goes once the daemon took the switch, never to the model before it
//! ([`Changes::choose_effort`]). A change to the sessions a session
//! starts is answered without their choice, which comes later as a
//! session event: until that event, a change the daemon took stays shown.
//! So is a change of the options of the session's agent, which its event
//! says.

use std::collections::{BTreeMap, VecDeque};

use rho_ui_core::{
    Choices, ModelRef, OptionChange, PermissionMode, ReasoningLevel, SessionOptions,
    StartedSessionChange, StartedSessionDefaults,
};

use super::{bypass::ModelSwitch, started::Source, Change};

/// Whose settings a change is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Whose {
    Session,
    Children,
}

impl Whose {
    pub(super) fn of(change: &Change) -> Self {
        match change {
            Change::Own(_) | Change::Model(_) | Change::RuntimeOptions { .. } => Self::Session,
            Change::Started(_) | Change::Inherit => Self::Children,
        }
    }
}

/// The changes the daemon has yet to answer, oldest first.
#[derive(Default)]
struct Queue {
    changes: VecDeque<Change>,
    /// How many of them, from the first, are on their way.
    sent: usize,
}

impl Queue {
    fn on_way(&self) -> impl Iterator<Item = &Change> {
        self.changes.iter().take(self.sent)
    }

    /// The first not on its way, to send now, unless it waits for an answer:
    /// a switch of the model for every one before it, and any change for a
    /// switch that sets the mode too, which puts the mode back if it fails.
    fn send(&mut self) -> Option<Change> {
        let change = self.changes.get(self.sent)?;
        let waits = match change {
            Change::Model(_) | Change::Started(_) | Change::Inherit => self.sent > 0,
            Change::Own(_) | Change::RuntimeOptions { .. } => self
                .on_way()
                .any(|before| matches!(before, Change::Model(switch) if switch.mode().is_some())),
        };
        if waits {
            return None;
        }
        let change = change.clone();
        self.sent += 1;
        Some(change)
    }

    /// Ends `change`, which was on its way: a refusal can come before the
    /// answer to one sent earlier.
    fn answered(&mut self, change: &Change) {
        let place = self.on_way().position(|sent| sent == change);
        if let Some(place) = place {
            self.changes.remove(place);
            self.sent -= 1;
        }
    }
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
    /// The event for the change on its way to the sessions it starts can
    /// precede its answer, even by another client's later edit. Never replay
    /// it over that newer choice.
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
    /// The changes of the session's own settings.
    pending: Queue,
    /// Those for the sessions it starts.
    pending_children: Queue,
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
        self.started_observed |= match self.pending_children.on_way().next() {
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

    /// Queues `change`; `false` if it would show nothing new, so doesn't go.
    pub(super) fn push(&mut self, change: Change) -> bool {
        let whose = Whose::of(&change);
        if whose == Whose::Children && self.removing_override() {
            return false;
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
        self.queue_of(whose).changes.push_back(change);
        let goes = shown(self) != before;
        if !goes {
            self.queue_of(whose).changes.pop_back();
        }
        self.prune_effort();
        goes
    }

    fn queue_of(&mut self, whose: Whose) -> &mut Queue {
        match whose {
            Whose::Session => &mut self.pending,
            Whose::Children => &mut self.pending_children,
        }
    }

    /// A change to send now, which is then on its way. A switch of the
    /// session's model goes after the changes for the sessions it starts:
    /// one to another runtime has the daemon refuse them.
    pub(super) fn next(&mut self) -> Option<Change> {
        self.pending_children.send().or_else(|| {
            let next = self.pending.changes.get(self.pending.sent);
            let switch = matches!(next, Some(Change::Model(_)));
            if switch && !self.pending_children.changes.is_empty() {
                return None;
            }
            self.pending.send()
        })
    }

    /// The model a switch on its way goes to.
    pub(super) fn switching_to(&self) -> Option<&ModelRef> {
        self.pending.on_way().find_map(|change| match change {
            Change::Model(switch) => Some(switch.model()),
            _ => None,
        })
    }

    /// Ends `change`, on its way, as the daemon answered it.
    /// After a switch it took, the level picked for its model is
    /// [`Self::next`].
    pub(super) fn answered(&mut self, change: Change, answer: Answer) {
        let whose = Whose::of(&change);
        let observed = whose == Whose::Children && std::mem::take(&mut self.started_observed);
        self.queue_of(whose).answered(&change);
        match (change, answer) {
            (Change::Started(change), Answer::Took) if !observed => self.taken.push(change),
            (Change::Inherit, Answer::Took) if !observed => {
                self.taken.clear();
                if self.child_override == Override::Set {
                    self.child_override = Override::Removing;
                }
            }
            (Change::RuntimeOptions { options, .. }, Answer::Took) => {
                self.runtime = Some(options);
            }
            (Change::Model(switch), Answer::Took) if self.switch_target().is_none() => {
                if let Some((_, level)) = self.effort.take_if(|(to, _)| to == switch.model()) {
                    let next = self.pending.sent;
                    let level = Change::Own(OptionChange::Reasoning(level));
                    self.pending.changes.insert(next, level);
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
        !self.pending.changes.is_empty()
            || !self.pending_children.changes.is_empty()
            || self.queued.is_some()
    }

    /// Whether a change is still here, unsent: a switch queued for the
    /// turn's end, or one behind another the daemon has yet to answer.
    pub(super) fn unsent(&self) -> bool {
        let waits = |queue: &Queue| queue.changes.len() > queue.sent;
        self.queued.is_some()
            || self.effort.is_some()
            || waits(&self.pending)
            || waits(&self.pending_children)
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
            self.pending
                .changes
                .iter()
                .rev()
                .find_map(|change| match change {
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
        self.child_override == Override::Removing
            || self.pending_children.changes.contains(&Change::Inherit)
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
        for change in &self.pending.changes {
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
        self.pending_children
            .changes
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
        let pending = self
            .pending
            .changes
            .iter()
            .rev()
            .find_map(|change| match change {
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

    /// Changes for the sessions it starts go one at a time, in order, and the
    /// next goes once the one before it is answered, whatever the answer. One
    /// that shows nothing new goes nowhere.
    #[test]
    fn changes_for_child_sessions_go_one_at_a_time_in_order() {
        let mut changes = Changes::default();
        changes.sync_started(Some(&defaults(StartedMode::Default, None)), None);
        let plan = Change::Started(mode(PermissionMode::Plan));
        let large = Change::Started(model("large"));
        assert!(changes.push(plan.clone()));
        assert!(changes.push(large.clone()));
        assert!(!changes.push(large.clone()), "nothing new");
        assert_eq!(changes.next().as_ref(), Some(&plan));
        assert_eq!(changes.next(), None, "one at a time");
        changes.answered(plan, Answer::Refused);
        assert_eq!(changes.next().as_ref(), Some(&large));
        changes.answered(large, Answer::Took);
        assert_eq!(changes.next(), None);
        assert!(!changes.waiting());
    }

    /// The daemon answers a change of the session's own only once its turn
    /// ends: one for the sessions the turn starts goes without waiting for
    /// that, and each answer ends its own, whichever comes first. A switch
    /// waits for it instead.
    #[test]
    fn a_change_for_child_sessions_passes_the_sessions_own() {
        let options = BTreeMap::from([("platform".to_owned(), "macos".to_owned())]);
        let own = Change::RuntimeOptions {
            options: options.clone(),
            name: "platform".to_owned(),
        };
        let plan = Change::Started(mode(PermissionMode::Plan));
        let orders = [
            [Whose::Session, Whose::Children],
            [Whose::Children, Whose::Session],
        ];
        for (order, refused) in orders
            .into_iter()
            .flat_map(|order| order.map(|refused| (order, refused)))
        {
            let mut changes = Changes::default();
            changes.sync_started(Some(&StartedSessionDefaults::default()), None);
            changes.push(own.clone());
            assert_eq!(changes.next().as_ref(), Some(&own));
            changes.push(plan.clone());
            assert_eq!(changes.next().as_ref(), Some(&plan), "sent at once");
            for whose in order {
                let answer = if whose == refused {
                    Answer::Refused
                } else {
                    Answer::Took
                };
                let change = match whose {
                    Whose::Session => own.clone(),
                    Whose::Children => plan.clone(),
                };
                changes.answered(change, answer);
            }
            let (kept, chosen) = match refused {
                Whose::Session => (None, StartedMode::Chosen(PermissionMode::Plan)),
                Whose::Children => (Some(options.clone()), StartedMode::Default),
            };
            assert_eq!(changes.runtime_shown(), kept, "{refused:?} refused");
            assert_eq!(changes.started_shown(), Some(defaults(chosen, None)));
        }

        let mut changes = Changes::default();
        changes.sync_started(Some(&StartedSessionDefaults::default()), None);
        let switch = Session::new(SessionId::from("s")).switch_to(ModelRef::new("fake", "five"));
        let switch = Change::Model(ModelSwitch::from(switch.agreed()));
        changes.push(plan.clone());
        assert_eq!(changes.next().as_ref(), Some(&plan));
        changes.pending.changes.push_back(switch.clone());
        assert_eq!(changes.next(), None, "the switch waits");
        changes.answered(plan, Answer::Took);
        assert_eq!(changes.next(), Some(switch));
        changes.push(Change::Started(model("large")));
        assert!(changes.next().is_some(), "one on its way holds nothing");
    }

    /// The session's own changes go without waiting for an answer, which
    /// comes only as its turn ends, and a refusal of a later one, which can
    /// come first, ends that one. None passes a switch that sets the mode
    /// too: it would put back the mode from before, over the one picked.
    #[test]
    fn the_sessions_own_changes_wait_for_no_answer() {
        let own = |mode| Change::Own(OptionChange::PermissionMode(mode));
        let bypass = own(PermissionMode::Bypass);
        let supervised = own(PermissionMode::Supervised);
        let to = || {
            let switch =
                Session::new(SessionId::from("s")).switch_to(ModelRef::new("fake", "five"));
            switch.agreed()
        };
        for (first, passes) in [
            (bypass, true),
            (Change::Model(ModelSwitch::from(to())), true),
            (Change::Model(ModelSwitch::in_bypass(to())), false),
        ] {
            let mut changes = Changes::default();
            changes
                .pending
                .changes
                .extend([first.clone(), supervised.clone()]);
            assert_eq!(changes.next().as_ref(), Some(&first));
            let next = changes.next();
            assert_eq!(next.as_ref(), passes.then_some(&supervised), "{first:?}");
            assert_eq!(changes.unsent(), !passes, "{first:?}");
            if passes {
                changes.answered(supervised.clone(), Answer::Refused);
                assert_eq!(changes.pending.changes, [first], "the refused one ends");
            }
        }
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
        let sent = changes.next().expect("the mode goes");
        assert_eq!(changes.started_shown(), Some(defaults(plan, Some("large"))));

        // The mode is refused: the model still shows.
        changes.answered(sent, Answer::Refused);
        assert_eq!(
            changes.started_shown(),
            Some(defaults(StartedMode::Default, Some("large")))
        );

        // The model is taken: it shows until the session's event.
        let sent = changes.next().expect("the model goes");
        changes.answered(sent, Answer::Took);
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
        let sent = changes.next().expect("it goes");
        changes.sync_started(Some(&chosen), Some(&Source::Overridden));
        changes.answered(sent, Answer::Took);
        changes.sync_started(Some(&chosen), None);
        assert!(!changes.overriding());

        changes.sync_started(Some(&chosen), Some(&Source::Overridden));
        changes.push(Change::Inherit);
        let sent = changes.next().expect("it goes");
        changes.answered(sent, Answer::Took);
        assert!(!changes.push(Change::Started(model("large"))));
        changes.sync_started(Some(&chosen), None);
        assert!(changes.push(Change::Started(model("large"))));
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
        let sent = changes.next().expect("it goes");
        changes.sync_started(Some(&chosen), Some(&Source::Overridden));
        changes.sync_started(Some(&original), None);
        changes.answered(sent, Answer::Took);
        assert!(!changes.overriding());
        assert_eq!(changes.started_shown(), Some(original.clone()));

        changes.sync_started(Some(&chosen), Some(&Source::Overridden));
        changes.push(Change::Inherit);
        let sent = changes.next().expect("it goes");
        changes.sync_started(Some(&original), None);
        changes.sync_started(Some(&chosen), Some(&Source::Overridden));
        changes.answered(sent, Answer::Took);
        assert!(changes.push(Change::Started(model("large"))));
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
            changes
                .pending
                .changes
                .push_back(Change::Model(switch("five")));
            assert!(changes.choose_effort(ReasoningLevel::Max));
            assert_eq!(changes.effort(), Some(ReasoningLevel::Max));
            let sent = changes.next().expect("the switch goes");
            // What goes behind it stays apart from the level.
            let plan = Change::Own(OptionChange::PermissionMode(PermissionMode::Plan));
            changes.pending.changes.push_back(plan.clone());
            assert_eq!(changes.next().as_ref(), Some(&plan));
            changes.answered(sent, answer);
            assert_eq!(changes.next().as_ref(), after, "{answer:?}");
        }

        // Picked for the second of two switches: it goes after that one.
        let mut changes = Changes::default();
        changes
            .pending
            .changes
            .push_back(Change::Model(switch("large")));
        changes
            .pending
            .changes
            .push_back(Change::Model(switch("five")));
        changes.choose_effort(ReasoningLevel::Max);
        let sent = changes.next().expect("the first switch goes");
        changes.answered(sent, Answer::Took);
        let sent = changes.next().expect("the second switch goes");
        assert!(
            matches!(&sent, Change::Model(next) if *next.model() == to("five")),
            "nothing goes to Large"
        );
        changes.answered(sent, Answer::Took);
        assert_eq!(changes.next(), Some(max));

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
        assert!(changes.next().is_none(), "nothing is sent");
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
