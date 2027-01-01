//! A session's A2UI processor, and which call each surface is drawn under.
//!
//! A view keeps one store beside its [`crate::Session`], and shows it each
//! surface the session places ([`crate::Session::take_placed_surfaces`]).
//! The daemon checked every message before sending it, so the store
//! trusts them; it keeps why the processor refused any anyway. A session
//! followed again from its cursor or a saved entry keeps its store; one the
//! daemon replays whole ([`crate::Continuity::Replaced`] keeping nothing)
//! gets a new store, and the replay shows every call again, in order.
//!
//! It also keeps what the user entered and hasn't sent, for a view that gives
//! it to the next store ([`SurfaceStore::put_back`]); see [`super::unsent`].

use std::{
    collections::{BTreeSet, HashMap},
    time::SystemTime,
};

#[cfg(target_family = "wasm")]
use web_time::web::SystemTimeExt as _;

use a2ui::{
    Action, Catalog, Change, Effect, Functions, Interaction, MessageProcessor, Pointer,
    RendererMessage, UserActivation, Validation,
};
use serde_json::Value;

use super::{
    build,
    tree::{overlap, SurfaceTree, Target},
    unsent::{Agent, Controls, Entered, Unsent},
};

/// Now, as the std `SystemTime` a2ui takes. std's own `now` panics in a
/// browser, so it comes from `web_time`, which is std's elsewhere.
fn now() -> SystemTime {
    let now = web_time::SystemTime::now();
    #[cfg(target_family = "wasm")]
    let now = now.to_std();
    now
}

/// A surface a `ui` call showed: the transcript's entry for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SurfaceRef {
    pub(crate) call: String,
    pub(crate) surface: String,
}

impl SurfaceRef {
    /// The ID of the tool call that showed the surface.
    pub fn call(&self) -> &str {
        &self.call
    }

    /// The surface's ID, unique within its session.
    pub fn surface(&self) -> &str {
        &self.surface
    }
}

/// A surface a session just placed, with the A2UI messages its call
/// carried, for [`SurfaceStore::show`].
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedSurface {
    pub(crate) shown: SurfaceRef,
    pub(crate) messages: Vec<Value>,
    pub(crate) sent: Sent,
}

/// What the messages of a [`PlacedSurface`] are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sent {
    /// The call's own, as far as this client can tell.
    AsCalled,
    /// Maybe others, with which the daemon brings whole a surface that a
    /// replay cut short left out.
    MaybeWhole,
}

impl PlacedSurface {
    /// The transcript's entry for it.
    pub fn shown(&self) -> &SurfaceRef {
        &self.shown
    }
}

/// What the user did on a surface, for the daemon:
/// [`crate::Daemon::surface_action`] sends it.
#[derive(Clone, PartialEq)]
pub struct SurfaceAction {
    /// The surface, and the call it was drawn under when the user acted.
    pub(crate) shown: SurfaceRef,
    pub(crate) action: Value,
    pub(crate) data_model: Option<Value>,
    /// What the user entered that it carries, by place.
    pub(crate) carried: Vec<(Pointer, Value)>,
}

impl std::fmt::Debug for SurfaceAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SurfaceAction").finish_non_exhaustive()
    }
}

impl SurfaceAction {
    /// The surface the user acted on.
    pub fn surface(&self) -> &str {
        &self.shown.surface
    }
}

/// What pressing a button did, besides what it wrote to the data model.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Acted {
    /// The action to send the session, when the button's action is an
    /// event.
    pub send: Option<SurfaceAction>,
    /// Links to open, when the action runs `openUrl`: `http`, `https`,
    /// `mailto` or `tel`, already checked.
    pub open: Vec<String>,
    /// Why the action could not run, if it could not.
    pub error: Option<String>,
}

/// The surfaces of one session.
#[derive(Default)]
pub struct SurfaceStore {
    /// Made for the first surface shown: most sessions show none, and the
    /// first one made compiles the catalogs' schemas on the UI's thread.
    pub(super) processors: Option<Processors>,
    /// The latest call that showed each surface: the one whose entry it is
    /// drawn under.
    drawn_under: HashMap<String, String>,
    /// The surfaces the daemon refused an action on, with what it said:
    /// the session no longer has them as shown here.
    stale: HashMap<String, String>,
    /// Why the processor refused messages of the latest call that showed
    /// each surface, for the surfaces it refused any of.
    refused: HashMap<String, Vec<String>>,
    /// The surfaces that changed since [`Self::take_changed`].
    changed: BTreeSet<String>,
    unsent: Unsent,
    /// The surfaces shown or given values since [`Self::settle`].
    unsettled: BTreeSet<String>,
}

impl std::fmt::Debug for SurfaceStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SurfaceStore").finish_non_exhaustive()
    }
}

/// The surfaces of the session's calls.
#[derive(Debug)]
pub(super) struct Processors {
    /// As they are drawn, with what the user entered.
    drawn: MessageProcessor,
    /// As the agent alone made them.
    agent: MessageProcessor,
}

impl Processors {
    fn new() -> Self {
        let processor = || {
            let mut processor = MessageProcessor::new(Validation::Skip);
            processor
                .add_catalog(Catalog::basic().clone(), Functions::basic())
                .expect("the basic catalog compiles");
            processor
                .add_catalog(Catalog::rho().clone(), Functions::new())
                .expect("the Rho catalog compiles");
            processor
        };
        Self {
            drawn: processor(),
            agent: processor(),
        }
    }
}

impl SurfaceStore {
    /// Surfaces still present in the processor, not deleted calls or error rows.
    pub(crate) fn retained(&self) -> impl Iterator<Item = &str> {
        self.processors
            .iter()
            .flat_map(|p| p.drawn.surfaces())
            .map(a2ui::Surface::id)
    }

    /// Applies the messages of `placed`, whose call draws the surface from
    /// now on, current again if it was stale.
    pub fn show(&mut self, placed: PlacedSurface) {
        let PlacedSurface {
            shown,
            messages,
            sent,
        } = placed;
        self.unsent
            .shown(&shown.surface, &shown.call, &messages, sent);
        self.unsettled.insert(shown.surface.clone());
        let processors = self.processors.get_or_insert_with(Processors::new);
        let messages = Value::Array(messages);
        let _ = processors.agent.process(&messages);
        let processed = processors.drawn.process(&messages);
        for change in &processed.changes {
            let (Change::SurfaceCreated { surface }
            | Change::SurfaceDeleted { surface }
            | Change::ComponentAdded { surface, .. }
            | Change::ComponentUpdated { surface, .. }
            | Change::ComponentRemoved { surface, .. }
            | Change::DataUpdated { surface, .. }) = change;
            self.changed.insert(surface.clone());
        }
        let refused: Vec<String> = processed
            .errors()
            .map(|error| error.message().to_owned())
            .collect();
        if refused.is_empty() {
            self.refused.remove(&shown.surface);
        } else {
            self.refused.insert(shown.surface.clone(), refused);
        }
        self.stale.remove(&shown.surface);
        self.changed.insert(shown.surface.clone());
        self.drawn_under.insert(shown.surface, shown.call);
    }

    /// Why the processor refused messages of the latest call that showed
    /// `surface`, which draws without them: the daemon checked them all,
    /// so one refused here means its A2UI is newer than this one.
    pub fn refused(&self, surface: &str) -> &[String] {
        self.refused.get(surface).map_or(&[], Vec::as_slice)
    }

    /// The call whose entry `surface` is drawn under, while it exists or
    /// says why it can't be shown.
    pub fn drawn_under(&self, surface: &str) -> Option<&str> {
        let exists = (self.processors.as_ref())
            .is_some_and(|processors| processors.drawn.surface(surface).is_some());
        let shows = exists || self.refused.contains_key(surface);
        self.drawn_under
            .get(surface)
            .filter(|_| shows)
            .map(String::as_str)
    }

    /// Whether the entry `shown` draws its surface.
    pub fn draws(&self, shown: &SurfaceRef) -> bool {
        self.drawn_under(&shown.surface) == Some(shown.call.as_str())
    }

    /// `surface` as it stands, or `None` when there is no such surface or
    /// it has no `root` yet.
    pub fn tree(&self, surface: &str) -> Option<SurfaceTree> {
        build::build(&self.processors.as_ref()?.drawn, surface)
    }

    /// What the daemon said when it refused an action on `surface`, which
    /// then takes no more; `None` while the surface is current.
    pub fn stale(&self, surface: &str) -> Option<&str> {
        self.stale.get(surface).map(String::as_str)
    }

    /// Records that the daemon refused `action`, saying `message`: the
    /// session no longer has its surface as shown here. A call that showed
    /// the surface again since the user acted made it current, and it
    /// stays so.
    pub fn mark_stale(&mut self, action: &SurfaceAction, message: String) {
        if self.draws(&action.shown) {
            self.stale.insert(action.shown.surface.clone(), message);
            self.changed.insert(action.shown.surface.clone());
        }
    }

    /// A form was answered or closed. Drop edits, including values that
    /// never entered the unsent set, without deleting the agent's surface.
    pub fn discard_edits(&mut self, surface: &str) {
        self.unsent.forget_all(surface);
        if let Some(p) = &mut self.processors {
            if let Some((shown, original)) =
                p.drawn.surface_mut(surface).zip(p.agent.surface(surface))
            {
                shown.clone_from(original);
            }
        }
        self.changed.insert(surface.to_owned());
    }

    /// Restore one binding to what the agent supplied, leaving other edits alone.
    /// A password may have been edited through a field that is no longer drawn.
    pub fn discard_edit(&mut self, surface: &str, binding: &Pointer) {
        let Some(p) = &mut self.processors else {
            return;
        };
        if let Some((shown, original)) = p.drawn.surface_mut(surface).zip(p.agent.surface(surface))
        {
            let value = original.data().get(binding).cloned().unwrap_or_default();
            if shown.set_data(binding, value).is_ok() {
                self.unsent.forget_at(surface, binding);
                self.changed.insert(surface.to_owned());
            }
        }
    }

    /// Writes what the user entered at `binding`, as a two-way binding
    /// does, and keeps it as unsent, unless it is a password
    /// ([`Self::keeps`]). A write the data model refuses, as one through a
    /// value that is not a container, changes nothing.
    pub fn write(&mut self, surface: &str, binding: &Pointer, value: Value) {
        let Some(processors) = &mut self.processors else {
            return;
        };
        let before = build::build(&processors.drawn, surface);
        let Some(model) = processors.drawn.surface_mut(surface) else {
            return;
        };
        if model.set_data(binding, value.clone()).is_err() {
            return;
        }
        self.changed.insert(surface.to_owned());
        let tree = build::build(&processors.drawn, surface);
        let agents = build::build(&processors.agent, surface);
        if let Some(agent) = Agent::of(&processors.agent, surface, agents.as_ref()) {
            self.unsent.enter(
                surface,
                binding,
                value,
                &agent,
                [before.as_ref(), tree.as_ref()],
            );
        }
        // Amid a replay, the surface may lack what the other values need.
        if !self.unsettled.contains(surface) {
            self.settle_surface(surface, tree, agents.as_ref());
        }
    }

    /// All of `surface`'s data.
    #[cfg(test)]
    pub(super) fn data(&self, surface: &str) -> Option<&Value> {
        let drawn = &self.processors.as_ref()?.drawn;
        drawn.surface(surface)?.data().get(&Pointer::root())
    }

    /// Whether what the user entered at `place` of `surface` is kept as
    /// unsent.
    pub fn keeps(&self, surface: &str, place: &Pointer) -> bool {
        self.unsent.keeps(surface, place)
    }

    /// What the user entered and hasn't sent, for the app to save, and what
    /// the session took ([`Entered::is_taken`]).
    pub fn entered(&self) -> impl Iterator<Item = &Entered> {
        self.unsent.all()
    }

    /// Takes what the store before this one kept, for [`Self::settle`] to
    /// write into the surfaces once they are there. Anything entered here
    /// since stands.
    pub fn put_back(&mut self, entered: impl IntoIterator<Item = Entered>) {
        for entered in entered {
            self.unsettled.insert(self.unsent.put_back(entered));
        }
    }

    /// The surfaces shown so far are complete: no replay is under way. Puts
    /// back what the user entered before they were built, and drops what is
    /// out of date. Call it once a replay, a page of older history or a live
    /// call is in, not amid it. A surface that isn't shown yet keeps its
    /// values for when it is.
    ///
    /// An app that never calls it gets no value back into a surface, and
    /// [`Self::entered`] can hold values that are out of date. The surfaces
    /// are the same as with no values kept.
    pub fn settle(&mut self) {
        for surface in std::mem::take(&mut self.unsettled) {
            let Some(processors) =
                (self.processors.as_ref()).filter(|_| self.unsent.can_settle(&surface))
            else {
                continue;
            };
            let tree = build::build(&processors.drawn, &surface);
            let agents = build::build(&processors.agent, &surface);
            self.settle_surface(&surface, tree, agents.as_ref());
        }
    }

    /// `tree` is `surface` as it stands, `agents` as the agent alone made it.
    fn settle_surface(
        &mut self,
        surface: &str,
        mut tree: Option<SurfaceTree>,
        agents: Option<&SurfaceTree>,
    ) {
        let Some(processors) =
            (self.processors.as_mut()).filter(|_| self.unsent.can_settle(surface))
        else {
            return;
        };
        let (Some(shown), Some(agent)) = (
            processors.drawn.surface(surface),
            Agent::of(&processors.agent, surface, agents),
        ) else {
            self.unsent.forget_all(surface);
            return;
        };
        self.unsent.forget_rewritten(surface, &agent, shown.data());
        // One value can bring up the control of another, or more of its
        // choices, so this goes on until none is missing. Each round writes
        // one, or drops one that can't stay: the data refuses it, or its writes
        // never settle, as with two whose places overlap. Else only the first
        // write of each value changes which controls there are, so none is
        // written more than once after each of those and once before.
        let most = self.unsent.all().count() + 1;
        let mut writes: HashMap<Pointer, usize> = HashMap::new();
        loop {
            let controls = tree.as_ref().and_then(Controls::read);
            let (Some(controls), Some(shown)) = (controls, processors.drawn.surface_mut(surface))
            else {
                self.unsent.forget_all(surface);
                return;
            };
            let missing = (self.unsent).missing(surface, &controls, &agent, shown.data());
            let Some((place, value)) = missing else {
                self.unsent.settle(surface, &controls, &agent);
                return;
            };
            let before = writes.entry(place.clone()).or_default();
            if *before == most || shown.set_data(&place, value).is_err() {
                self.unsent.forget_at(surface, &place);
                continue;
            }
            *before += 1;
            self.changed.insert(surface.to_owned());
            tree = build::build(&processors.drawn, surface);
        }
    }

    /// The session took `action`, so what it carried isn't unsent any more,
    /// unless the user entered something else there meanwhile.
    pub fn taken(&mut self, action: &SurfaceAction) {
        self.unsent.taken(action.surface(), &action.carried);
    }

    /// Forgets what the session took, but where `held` says that its control
    /// still shows it as sent, by surface and place. The surfaces keep it
    /// until they are built again.
    pub fn forget_taken(&mut self, held: impl Fn(&str, &Pointer) -> bool) {
        self.unsent.forget_taken(held);
    }

    /// Runs `action` of `target`, which the user just activated. An event
    /// becomes the message to send the session; a function runs here, and
    /// what it wrote is in the data model when this returns.
    pub fn act(&mut self, surface: &str, target: &Target, action: &Action) -> Acted {
        let interaction = Interaction {
            surface_id: surface,
            source_component_id: target.component(),
            scope: target.scope.clone(),
            activation: UserActivation::Present,
            metadata: None,
            at: now(),
        };
        let Some(dispatched) = self
            .processors
            .as_mut()
            .and_then(|processors| processors.drawn.dispatch_action(&interaction, action))
        else {
            return Acted::default();
        };
        self.changed.insert(surface.to_owned());
        let shown = SurfaceRef {
            call: self.drawn_under(surface).unwrap_or_default().to_owned(),
            surface: surface.to_owned(),
        };
        let whole = dispatched.data_model.is_some();
        let mut sends = Vec::new();
        build::sends(action, &target.scope, &mut sends);
        let mut acted = Acted::default();
        for message in &dispatched.outbound {
            match message {
                RendererMessage::Action(_) => {
                    acted.send = Some(SurfaceAction {
                        shown: shown.clone(),
                        action: message.to_json(),
                        data_model: dispatched.data_model.clone(),
                        carried: self.unsent.carried(surface, |place| {
                            whole || sends.iter().any(|sent| overlap(sent, place))
                        }),
                    });
                }
                RendererMessage::Error(error) => acted.error = Some(error.message().to_owned()),
                // Only an agent's function call is answered with one.
                RendererMessage::FunctionResponse(_) => {}
            }
        }
        for effect in dispatched.effects {
            match effect {
                Effect::OpenUrl(url) => acted.open.push(url),
                // The processor applied it to the data model.
                Effect::SetData { .. } => {}
            }
        }
        acted
    }

    /// The surfaces that changed since the last call, by ID: messages,
    /// edits and actions may change what any control of them shows, which
    /// checks pass, and whether and where they are drawn.
    pub fn take_changed(&mut self) -> Vec<String> {
        std::mem::take(&mut self.changed).into_iter().collect()
    }
}
