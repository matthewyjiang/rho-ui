//! The first-run onboarding as one explicit state machine: where a
//! machine's onboarding starts and which steps it goes through ([`start`]),
//! and every move between its steps ([`next`]). It has no GPUI: the
//! onboarding's owner reads [`Facts`] off the app, turns what the user and
//! the daemon do into [`Event`]s, and carries out the [`Effect`] a move asks
//! for. Its views only draw the [`Step`] and send events.
//!
//! ```text
//! Welcome → Install → Provider → SignIn → Model → Ready
//! ```
//!
//! Welcome is this machine's alone; a remote machine starts at Install or
//! Provider. Install is there only while rho is missing. The provider step
//! also lists the agents found on the machine, such as Claude Code:
//! continuing with one ends the onboarding, with no model for rho. One the
//! daemon can install is listed too, and installs from there. One that is
//! signed out is signed in at a step of its own first, or continued with
//! anyway; Antigravity is asked whether it is as the user continues with it.
//! Without any found, choosing a provider is passed over when the daemon
//! already lists models. Signing in is when the provider picked is signed
//! in. A server the user runs, as a local Ollama, signs in by its address:
//! always asked, since its models list only once rho has it.

use std::collections::BTreeSet;

use rho_ui_core::{
    ModelRef, PermissionMode, Runtime, RuntimeSignInState, SetupInput, SetupKind, SetupMethod,
};

use crate::agent_sign_in;
use crate::rho_settings::Model;
use crate::session_settings::Attempt;

/// Which machine an onboarding sets up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// This machine: the onboarding starts with a welcome.
    Local,
    /// A remote one, set up from a session started there.
    Remote,
}

/// Whether the machine has rho, and how far installing it has come. One
/// install runs at a time per machine, whether the onboarding or the
/// sidebar started it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Rho {
    Missing,
    Installing,
    /// The last install failed: the installer's words.
    Failed(String),
    Installed,
    /// Not known while its daemon doesn't answer: a check is under way, or
    /// couldn't tell.
    Unknown,
}

/// What is true of the machine now, which the owner reads off the app each
/// time it moves the machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Facts {
    pub(crate) place: Place,
    /// Whether its daemon answers.
    pub(crate) connected: bool,
    pub(crate) rho: Rho,
    pub(crate) model: Model,
    /// The auth profiles with credentials, by ID.
    pub(crate) signed_in: BTreeSet<String>,
    /// The effective OS store failed its non-writing status check.
    pub(crate) store_failure: Option<StoreFailure>,
    pub(crate) models: Models,
    /// The agents the machine has, in the daemon's order, then those it
    /// lacks that can be listed; `None` while they are being read.
    pub(crate) agents: Option<Vec<Agent>>,
    /// The permission mode new sessions open in there, or the failed draft
    /// this was opened from, once known.
    pub(crate) mode: Option<PermissionMode>,
    /// Whether an earlier onboarding ended with an agent, which new
    /// sessions there run on while rho has no model.
    pub(crate) remembered: bool,
    /// Whether the user opened this onboarding from a draft that failed
    /// ([`reopen`]), so Back at its first step closes it.
    pub(crate) reopened: bool,
}

/// The models the daemon lists, which are read with the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Models {
    Reading,
    /// In its order: each provider's default first among its own. Kept
    /// current as sign-ins change them.
    Listed(Vec<ModelRef>),
    /// It couldn't list them, and says nothing more of them until it is
    /// asked again ([`Effect::ReadModels`]).
    Failed,
}

impl Facts {
    /// The models listed so far.
    fn models(&self) -> &[ModelRef] {
        match &self.models {
            Models::Listed(models) => models,
            Models::Reading | Models::Failed => &[],
        }
    }

    /// Whether what says where to go past the install has been read.
    fn is_read(&self) -> bool {
        self.model != Model::Unread && self.models != Models::Reading && self.agents.is_some()
    }

    /// The agents read so far.
    pub(crate) fn agents(&self) -> &[Agent] {
        self.agents.as_deref().unwrap_or_default()
    }

    /// The agent `runtime`, if it can be picked.
    fn pickable(&self, runtime: Runtime) -> Option<&Agent> {
        self.agents()
            .iter()
            .find(|agent| agent.runtime == runtime && agent.is_pickable(self.mode))
    }

    /// Whether the machine has an agent.
    fn has_agent(&self) -> bool {
        self.agents()
            .iter()
            .any(|agent| agent.presence == Presence::Found)
    }

    /// The agent picked for the user: the first there that isn't a preview
    /// and can run new sessions.
    fn first_agent(&self) -> Option<Picked> {
        self.agents()
            .iter()
            .find(|agent| {
                agent.presence == Presence::Found && !agent.preview && agent.takes(self.mode)
            })
            .map(|agent| Picked::Agent(agent.runtime))
    }
}

/// An agent that runs sessions in rho's place, on its own sign-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Agent {
    pub(crate) runtime: Runtime,
    pub(crate) name: String,
    pub(crate) company: Option<String>,
    pub(crate) defaults: bool,
    pub(crate) account: bool,
    /// Whether rho ships it as a preview.
    pub(crate) preview: bool,
    /// The permission modes a session on it takes; `None` when the daemon
    /// doesn't say.
    pub(crate) modes: Option<Vec<PermissionMode>>,
    pub(crate) presence: Presence,
    pub(crate) sign_in: KnownSignIn,
}

/// What is known of an [`Agent`]'s own sign-in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KnownSignIn {
    /// Its daemon can tell, and is asked as the user continues with it.
    Unasked,
    /// As the daemon said, or unknown.
    Said(RuntimeSignInState),
}

/// Whether the machine has what an [`Agent`]'s sessions run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Presence {
    Found,
    /// It lacks it, and its daemon can install it.
    Missing {
        /// What a person runs to install it by hand.
        command: String,
        /// The install under way, or how the last one failed.
        attempt: Option<Attempt>,
    },
    /// Installed, but it can't run there: the daemon's reason.
    Unusable(String),
}

impl Agent {
    /// Whether it can be picked, to run sessions that open in `mode` now or
    /// once installed.
    pub(crate) fn is_pickable(&self, mode: Option<PermissionMode>) -> bool {
        !matches!(self.presence, Presence::Unusable(_)) && self.takes(mode)
    }

    /// What it needs signing in for, if it does, in short.
    pub(crate) fn needs_sign_in(&self) -> Option<&'static str> {
        match self.sign_in {
            KnownSignIn::Said(state) => agent_sign_in::needs(state),
            KnownSignIn::Unasked => None,
        }
    }

    /// Whether a session on it opens in `mode`, as far as is known.
    pub(crate) fn takes(&self, mode: Option<PermissionMode>) -> bool {
        match (&self.modes, mode) {
            (Some(modes), Some(mode)) => modes.contains(&mode),
            _ => true,
        }
    }
}

/// What is picked at the provider step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Picked {
    Agent(Runtime),
    Provider(Provider),
}

/// A provider the user can pick: one entry of rho's provider list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Provider {
    /// rho's provider ID naming it, which keys its logo.
    pub(crate) id: String,
    /// What a person reads, such as `OpenAI`.
    pub(crate) name: String,
    /// How to sign in to it: rho's first preference, then the rest.
    pub(crate) method: Method,
    pub(crate) others: Vec<Method>,
}

impl Provider {
    /// Every way to sign in to it, in rho's order of preference.
    pub(crate) fn methods(&self) -> impl Iterator<Item = &Method> {
        std::iter::once(&self.method).chain(&self.others)
    }

    /// The way to it that is signed in, if one is. A server's never
    /// counts: its models list only once its address is set.
    fn signed_in(&self, facts: &Facts) -> Option<&Method> {
        self.methods()
            .find(|method| !method.is_server() && facts.signed_in.contains(&method.auth))
    }
}

/// One way to sign in to a [`Provider`]: a form rho describes. It stays the
/// same one when what rho saved for it, and so its form, changes.
#[derive(Clone, Debug)]
pub(crate) struct Method {
    /// The auth profile it signs in to; empty until a new server has one.
    pub(crate) auth: String,
    /// The rho provider whose models the profile reaches, likewise.
    pub(crate) provider: String,
    pub(crate) form: Box<SetupMethod>,
}

impl PartialEq for Method {
    fn eq(&self, other: &Self) -> bool {
        (&self.auth, &self.provider, &self.form.id)
            == (&other.auth, &other.provider, &other.form.id)
    }
}

impl Eq for Method {}

impl Method {
    pub(crate) fn new(form: SetupMethod) -> Self {
        Self {
            auth: form.auth.clone().unwrap_or_default(),
            provider: form.provider.clone().unwrap_or_default(),
            form: Box::new(form),
        }
    }

    /// Whether it reaches a server the user runs, at an address.
    pub(crate) fn is_server(&self) -> bool {
        self.form
            .fields
            .iter()
            .any(|field| matches!(field.input, SetupInput::Address { .. }))
    }

    /// Whether it can't do without saving a credential.
    fn needs_store(&self) -> bool {
        self.form.kind == SetupKind::Login
            || self
                .form
                .fields
                .iter()
                .any(|field| field.required && matches!(field.input, SetupInput::Key(_)))
    }
}

/// Where an onboarding is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Welcome,
    Install(Install),
    Provider {
        /// Whether the providers past the popular ones show.
        more: bool,
        picked: Option<Picked>,
        /// Whether the user continued with the agent picked, which goes on
        /// once its daemon said whether it is signed in.
        asked: bool,
    },
    /// Signing an agent in, which its view keeps
    /// ([`crate::agent_sign_in::AgentSignIn`]).
    AgentSignIn(Runtime),
    /// Only the IDs survive a connection takeover, never the old form or endpoint.
    Restoring {
        provider: String,
        auth: String,
    },
    SignIn {
        provider: Provider,
        method: Method,
        state: SignIn,
        entry: Entry,
    },
    Model {
        scope: Scope,
        picked: Option<ModelRef>,
        save: Save,
    },
    Ready {
        model: ModelRef,
    },
}

impl Step {
    /// The agents and providers, with `picked` picked.
    fn providers(picked: Option<Picked>) -> Self {
        Self::Provider {
            more: false,
            picked,
            asked: false,
        }
    }

    pub(crate) fn chooses_store(&self) -> bool {
        matches!(
            self,
            Self::SignIn {
                state: SignIn::Store(_),
                ..
            }
        )
    }

    /// The way to sign in whose form the step shows, or keeps while where
    /// keys are saved is settled.
    pub(crate) fn form(&self) -> Option<&Method> {
        match self {
            Self::SignIn { method, .. } => Some(method),
            _ => None,
        }
    }
}

/// How far installing rho has come, as [`Rho`] says, and once it is
/// there, waiting for Continue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Install {
    Offered,
    Running,
    Installed,
    /// It failed: the installer's words.
    Failed(String),
}

impl Install {
    /// The step `rho` shows; `None` while it isn't known.
    fn of(rho: &Rho) -> Option<Self> {
        match rho {
            Rho::Missing => Some(Self::Offered),
            Rho::Installing => Some(Self::Running),
            Rho::Failed(why) => Some(Self::Failed(why.clone())),
            Rho::Installed => Some(Self::Installed),
            Rho::Unknown => None,
        }
    }
}

/// What the sign-in step shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SignIn {
    /// Waiting for a storage choice or a fresh status, never a login retry.
    Store(StoreFailure),
    /// The method's form, which saves what it holds, or runs its login, and
    /// says how that goes ([`crate::provider_form::ProviderForm`]).
    Form,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StoreFailure {
    Unreachable,
    Refused,
}

/// How the user came to the sign-in step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    /// From the providers: the provider wasn't signed in, so a sign-in to
    /// it elsewhere moves the step on.
    First,
    /// Back from the model step, which listed none: the provider may count
    /// as signed in, and only signing in here again moves the step on.
    Again,
}

/// Which models the model step lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// Every model the daemon lists, when no provider was picked here.
    All,
    /// The models `method` of `provider` reaches, just signed in to.
    SignedIn {
        provider: Box<Provider>,
        method: Method,
    },
}

impl Scope {
    /// Whether the step lists `model`.
    pub(crate) fn holds(&self, model: &ModelRef) -> bool {
        match self {
            Self::All => true,
            Self::SignedIn { method, .. } => model.provider() == method.provider,
        }
    }

    /// The first of `models` the step lists: its provider's default, as rho
    /// lists that first.
    fn first_in(&self, models: &[ModelRef]) -> Option<ModelRef> {
        models.iter().find(|model| self.holds(model)).cloned()
    }
}

/// Writing the chosen model to the machine's rho.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Save {
    Idle,
    Saving,
    /// The daemon refused it, and why.
    Failed(String),
}

/// What happened: the user's moves, and the answers to the [`Effect`]s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    /// The step's primary action: Get started, Install, Continue, Try
    /// again, Done.
    Continue,
    /// Go on with the agent picked, though it says it isn't signed in.
    ContinueAnyway,
    Back,
    ToggleMore,
    PickAgent(Runtime),
    PickProvider(Provider),
    ProviderRead(Option<Provider>),
    PickMethod(Method),
    PickModel(ModelRef),
    /// The form's key couldn't be saved.
    StoreRefused,
    StoreReady,
    /// The form set up `auth`, which reaches `provider`'s models.
    Connected {
        provider: String,
        auth: String,
    },
    /// The agent was signed in at its step.
    AgentSignedIn,
    SaveAnswered(Result<(), String>),
    /// [`Facts`] changed, as when a sign-in elsewhere lands or the model
    /// list arrives.
    FactsChanged,
}

/// What the owner must do for a move.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    /// Run rho's installer, unless one runs; its progress is [`Rho`].
    Install,
    /// Ask the daemon for its models again; [`Facts`] follow.
    ReadModels,
    /// Set rho's conversation model; answer with [`Event::SaveAnswered`].
    /// rho's `rho/config/changed` follows a save that lands, so the model
    /// becomes [`Model::Chosen`] while the daemon stays connected.
    SaveModel(ModelRef),
    /// Have the machine's daemon install the agent, unless it is at it; its
    /// progress is [`Agent::presence`].
    InstallAgent(Runtime),
    /// Ask the machine's daemon whether the agent is signed in;
    /// [`Agent::sign_in`] follows.
    CheckAgent(Runtime),
    /// Remember the agent for the machine's new sessions, and open one: the
    /// onboarding is over.
    UseAgent(Runtime),
}

/// The steps one onboarding goes through, fixed when it starts, for its
/// progress dots: a step passed over still counts, as done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Path {
    welcome: bool,
    install: bool,
}

impl Path {
    /// How many steps the path has, and which of them `step` is.
    pub(crate) fn dots(self, step: &Step) -> (usize, usize) {
        let before = usize::from(self.welcome) + usize::from(self.install);
        let at = match step {
            Step::Welcome => 0,
            Step::Install(_) => usize::from(self.welcome),
            Step::Provider { .. } => before,
            Step::AgentSignIn(_) | Step::SignIn { .. } | Step::Restoring { .. } => before + 1,
            Step::Model { .. } => before + 2,
            Step::Ready { .. } => before + 3,
        };
        (before + 4, at)
    }
}

/// One machine's onboarding under way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Journey {
    step: Step,
    path: Path,
}

impl Journey {
    pub(crate) fn step(&self) -> &Step {
        &self.step
    }

    pub(super) fn replacement(&self) -> Option<Self> {
        let step = match &self.step {
            Step::SignIn {
                provider, method, ..
            } => Step::Restoring {
                provider: provider.id.clone(),
                auth: method.auth.clone(),
            },
            Step::Restoring { .. } => self.step.clone(),
            _ => return None,
        };
        Some(Self {
            step,
            path: self.path,
        })
    }

    pub(crate) fn path(&self) -> Path {
        self.path
    }

    /// Moves the journey on `event`: the journey after it, `None` once the
    /// machine is set up, and the effect to carry out.
    pub(crate) fn apply(self, event: Event, facts: &Facts) -> (Option<Self>, Option<Effect>) {
        let (step, effect) = next(self.step, event, facts);
        let journey = step.map(|step| Self {
            step,
            path: self.path,
        });
        (journey, effect)
    }
}

/// The onboarding a machine needs, from what is true of it: none once its
/// rho has a model or an agent is remembered for it, or while its settings
/// are still being read. A remote one, with no Welcome to wait at, waits
/// for its agents too.
pub(crate) fn start(facts: &Facts) -> Option<Journey> {
    let needed = match facts.rho {
        Rho::Installed => {
            facts.model == Model::Unchosen
                && !facts.remembered
                && (facts.place == Place::Local || facts.is_read())
        }
        Rho::Unknown => false,
        Rho::Missing | Rho::Installing | Rho::Failed(_) => true,
    };
    if !needed {
        return None;
    }
    let step = match facts.place {
        Place::Local => Step::Welcome,
        Place::Remote => to_install(facts)?,
    };
    let path = Path {
        welcome: facts.place == Place::Local,
        install: facts.rho != Rho::Installed,
    };
    Some(Journey { step, path })
}

/// The onboarding the user opens again from a draft that failed: at the
/// provider step, while rho has no model.
pub(crate) fn reopen(facts: &Facts) -> Option<Journey> {
    (facts.model == Model::Unchosen).then(|| Journey {
        step: Step::providers(facts.first_agent()),
        path: Path {
            welcome: false,
            install: false,
        },
    })
}

/// Where the journey goes after Welcome: to the install, as far as it has
/// come, while rho is missing; else past it.
fn to_install(facts: &Facts) -> Option<Step> {
    if facts.rho == Rho::Installed {
        past_install(facts)
    } else {
        Install::of(&facts.rho).map(Step::Install)
    }
}

/// Where the journey goes once rho is there: `None`, done, if a model is
/// chosen; to the model if the daemon lists some and no agent was found;
/// else to the agents and providers.
fn past_install(facts: &Facts) -> Option<Step> {
    if facts.model == Model::Chosen {
        None
    } else if facts.models().is_empty() || facts.has_agent() {
        Some(Step::providers(facts.first_agent()))
    } else {
        Some(model_step(Scope::All, facts))
    }
}

/// The model step listing `scope`, with its first model picked.
fn model_step(scope: Scope, facts: &Facts) -> Step {
    Step::Model {
        picked: scope.first_in(facts.models()),
        scope,
        save: Save::Idle,
    }
}

/// The model step for the models `method` of `provider` reaches, once
/// signed in.
fn signed_in(provider: Provider, method: Method, facts: &Facts) -> Step {
    let provider = Box::new(provider);
    model_step(Scope::SignedIn { provider, method }, facts)
}

/// The sign-in step for `method` of `provider`, before anything is sent.
fn sign_in(provider: Provider, method: Method, entry: Entry) -> Step {
    Step::SignIn {
        provider,
        method,
        state: SignIn::Form,
        entry,
    }
}

/// The one place a step changes: where `event` takes `step`, `None` once
/// the machine is set up, and what the owner must do for it. A move that
/// comes to the models after their list failed has it read again, as the
/// sign-in may have mended it.
pub(crate) fn next(step: Step, event: Event, facts: &Facts) -> (Option<Step>, Option<Effect>) {
    let was_model = matches!(step, Step::Model { .. });
    let (mut after, effect) = transition(step, event, facts);
    if let (Some(failure), Some(Step::SignIn { method, state, .. })) =
        (facts.store_failure, &mut after)
    {
        if method.needs_store() && *state == SignIn::Form {
            *state = SignIn::Store(failure);
        }
    }
    if facts.models == Models::Failed && !was_model && matches!(after, Some(Step::Model { .. })) {
        debug_assert_eq!(effect, None, "a move to the models asks nothing else");
        return (after, Some(Effect::ReadModels));
    }
    (after, effect)
}

/// [`next`], before what it adds to a move: reading the models again. An event that means nothing at `step` leaves it.
#[expect(
    clippy::too_many_lines,
    reason = "one match over every step and event is the point"
)]
fn transition(step: Step, event: Event, facts: &Facts) -> (Option<Step>, Option<Effect>) {
    let to = |step| (Some(step), None);
    match (step, event) {
        // Its daemon went away: the journey starts again once it is back.
        // Welcome and the install don't need it, and wait for it.
        (step, Event::FactsChanged)
            if !facts.connected && !matches!(step, Step::Welcome | Step::Install(_)) =>
        {
            (None, None)
        }
        // Set up elsewhere, as in the TUI: nothing is left to do, unless the
        // model being saved or shown is this onboarding's own.
        (
            step @ (Step::Ready { .. }
            | Step::Model {
                save: Save::Saving, ..
            }),
            Event::FactsChanged,
        ) => to(step),
        // Set up, here or elsewhere. Done waits for the daemon to say the
        // model is set, so the onboarding can't start again as it closes
        // (see [`Effect::SaveModel`]).
        (_, Event::FactsChanged) | (Step::Ready { .. }, Event::Continue)
            if facts.model == Model::Chosen =>
        {
            (None, None)
        }

        // On once rho's state is known, and once installed, its settings
        // and agents.
        (Step::Welcome, Event::Continue)
            if facts.rho != Rho::Unknown && (facts.rho != Rho::Installed || facts.is_read()) =>
        {
            (to_install(facts), None)
        }

        // The install, wherever it was started, as far as it has come.
        (Step::Install(install), Event::FactsChanged) => {
            to(Step::Install(Install::of(&facts.rho).unwrap_or(install)))
        }
        (Step::Install(Install::Offered | Install::Failed(_)), Event::Continue) => {
            (Some(Step::Install(Install::Running)), Some(Effect::Install))
        }
        // On once the new rho's settings and agents are read, which say
        // where to.
        (Step::Install(Install::Installed), Event::Continue) if facts.is_read() => {
            (past_install(facts), None)
        }
        (Step::Install(Install::Offered | Install::Failed(_)), Event::Back)
            if facts.place == Place::Local =>
        {
            to(Step::Welcome)
        }

        (Step::Provider { more, .. }, Event::PickProvider(provider)) => to(Step::Provider {
            more,
            picked: Some(Picked::Provider(provider)),
            asked: false,
        }),
        (Step::Provider { more, .. }, Event::PickAgent(runtime))
            if facts.pickable(runtime).is_some() =>
        {
            to(Step::Provider {
                more,
                picked: Some(Picked::Agent(runtime)),
                asked: false,
            })
        }
        // The mode new sessions open in may have changed, to one the agent
        // picked doesn't take.
        (
            Step::Provider {
                more,
                picked,
                asked,
            },
            Event::FactsChanged,
        ) => {
            let picked = picked.filter(|picked| match picked {
                Picked::Agent(runtime) => facts.pickable(*runtime).is_some(),
                Picked::Provider(_) => true,
            });
            let agent = match &picked {
                Some(Picked::Agent(runtime)) if asked => facts.pickable(*runtime),
                _ => None,
            };
            let waits = agent.is_some_and(|agent| agent.sign_in == KnownSignIn::Unasked);
            match agent {
                // Signed in, as far as its daemon can tell. Signed out, its
                // row says so, for the user to go on from.
                Some(agent)
                    if !waits
                        && agent.presence == Presence::Found
                        && agent.needs_sign_in().is_none() =>
                {
                    (None, Some(Effect::UseAgent(agent.runtime)))
                }
                _ => to(Step::Provider {
                    more,
                    picked,
                    asked: waits,
                }),
            }
        }
        (
            Step::Provider {
                more,
                picked,
                asked,
            },
            Event::ToggleMore,
        ) => to(Step::Provider {
            more: !more,
            picked,
            asked,
        }),
        (
            Step::Provider {
                picked: Some(Picked::Agent(runtime)),
                ..
            },
            Event::ContinueAnyway,
        ) if facts
            .pickable(runtime)
            .is_some_and(|agent| agent.presence == Presence::Found) =>
        {
            (None, Some(Effect::UseAgent(runtime)))
        }
        (
            Step::Provider {
                more,
                picked: Some(Picked::Agent(runtime)),
                asked: false,
            },
            Event::Continue,
        ) => {
            let step = |asked| Step::Provider {
                more,
                picked: Some(Picked::Agent(runtime)),
                asked,
            };
            match facts.pickable(runtime) {
                Some(agent) if agent.presence == Presence::Found => {
                    if agent.needs_sign_in().is_some() {
                        to(Step::AgentSignIn(runtime))
                    } else if agent.sign_in == KnownSignIn::Unasked {
                        (Some(step(true)), Some(Effect::CheckAgent(runtime)))
                    } else {
                        (None, Some(Effect::UseAgent(runtime)))
                    }
                }
                // The user goes on, once it is there.
                Some(Agent {
                    presence:
                        Presence::Missing {
                            attempt: None | Some(Attempt::Failed(_)),
                            ..
                        },
                    ..
                }) => (Some(step(false)), Some(Effect::InstallAgent(runtime))),
                _ => to(step(false)),
            }
        }
        (
            Step::Provider {
                picked: Some(Picked::Provider(provider)),
                ..
            },
            Event::Continue,
        ) => {
            if let Some(method) = provider.signed_in(facts).cloned() {
                to(signed_in(provider, method, facts))
            } else {
                let method = provider.method.clone();
                to(sign_in(provider, method, Entry::First))
            }
        }
        (Step::Provider { .. }, Event::Back) if facts.reopened => (None, None),
        (Step::Provider { .. }, Event::Back) if facts.place == Place::Local => to(Step::Welcome),

        (Step::Restoring { auth, .. }, Event::ProviderRead(provider)) => {
            let Some(provider) = provider else {
                return to(Step::providers(None));
            };
            let Some(method) = provider.methods().find(|m| m.auth == auth).cloned() else {
                return to(Step::providers(None));
            };
            if let Some(landed) = provider.signed_in(facts).cloned() {
                to(signed_in(provider, landed, facts))
            } else {
                to(sign_in(provider, method, Entry::First))
            }
        }
        (Step::AgentSignIn(runtime), Event::AgentSignedIn) => {
            (None, Some(Effect::UseAgent(runtime)))
        }
        (Step::AgentSignIn(runtime), Event::Back) => {
            to(Step::providers(Some(Picked::Agent(runtime))))
        }

        (
            Step::SignIn {
                provider,
                method,
                state,
                entry,
            },
            event,
        ) => sign_in_next(provider, method, state, entry, event, facts),

        (
            Step::Model {
                scope,
                save: Save::Idle | Save::Failed(_),
                ..
            },
            Event::PickModel(model),
        ) => to(Step::Model {
            scope,
            picked: Some(model),
            save: Save::Idle,
        }),
        // Retry.
        (step @ Step::Model { .. }, Event::Continue) if facts.models == Models::Failed => {
            (Some(step), Some(Effect::ReadModels))
        }
        (
            Step::Model {
                scope,
                picked: Some(model),
                save: Save::Idle | Save::Failed(_),
            },
            Event::Continue,
        ) => (
            Some(Step::Model {
                scope,
                picked: Some(model.clone()),
                save: Save::Saving,
            }),
            Some(Effect::SaveModel(model)),
        ),
        (
            Step::Model {
                scope,
                picked: Some(model),
                save: Save::Saving,
            },
            Event::SaveAnswered(answer),
        ) => match answer {
            Ok(()) => to(Step::Ready { model }),
            Err(why) => to(Step::Model {
                scope,
                picked: Some(model),
                save: Save::Failed(why),
            }),
        },
        // The list arrives after the sign-in that grew it, or changes, as
        // a server's at another address: a pick it no longer lists goes.
        (
            Step::Model {
                scope,
                picked,
                save,
            },
            Event::FactsChanged,
        ) => to(Step::Model {
            picked: picked
                .filter(|model| facts.models().contains(model))
                .or_else(|| scope.first_in(facts.models())),
            scope,
            save,
        }),
        // None listed: back to what may be wrong, the key or the address.
        (
            Step::Model {
                scope: Scope::SignedIn { provider, method },
                picked: None,
                ..
            },
            Event::Back,
        ) => to(sign_in(*provider, method, Entry::Again)),
        // Signed in already, so back to the providers, none picked.
        (
            Step::Model {
                save: Save::Idle | Save::Failed(_),
                ..
            },
            Event::Back,
        ) => to(Step::providers(None)),

        (step, _) => to(step),
    }
}

/// [`transition`] at the sign-in step.
fn sign_in_next(
    provider: Provider,
    method: Method,
    state: SignIn,
    entry: Entry,
    event: Event,
    facts: &Facts,
) -> (Option<Step>, Option<Effect>) {
    let with = |provider, method, state| {
        Some(Step::SignIn {
            provider,
            method,
            state,
            entry,
        })
    };
    match (state, event) {
        // A sign-in to the provider landed elsewhere, as in Settings.
        (state, Event::FactsChanged) if entry == Entry::First => {
            match provider.signed_in(facts).cloned() {
                Some(landed) => (Some(signed_in(provider, landed, facts)), None),
                None => (with(provider, method, state), None),
            }
        }
        (
            SignIn::Form,
            Event::Connected {
                provider: reached,
                auth,
            },
        ) => {
            let method = Method {
                provider: reached,
                auth,
                ..method
            };
            (Some(signed_in(provider, method, facts)), None)
        }
        (SignIn::Form, Event::StoreRefused) => (
            with(provider, method, SignIn::Store(StoreFailure::Refused)),
            None,
        ),
        (SignIn::Store(StoreFailure::Refused), Event::Back) if facts.store_failure.is_none() => {
            (with(provider, method, SignIn::Form), None)
        }
        (SignIn::Store(_), Event::StoreReady) => (with(provider, method, SignIn::Form), None),
        (SignIn::Form, Event::PickMethod(picked)) => (with(provider, picked, SignIn::Form), None),
        (_, Event::Back) => (
            Some(Step::providers(Some(Picked::Provider(provider)))),
            None,
        ),
        (state, _) => (with(provider, method, state), None),
    }
}

#[cfg(test)]
#[path = "machine_tests.rs"]
mod tests;
