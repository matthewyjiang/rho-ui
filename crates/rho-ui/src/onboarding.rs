//! First-run onboarding, on this machine or a remote one, while its rho has
//! no model: continuing with an agent found there, such as Claude Code
//! ([`agents`] remembers which), or signing in to a provider, or giving a
//! server's address, and choosing rho's conversation model. [`machine`]
//! says where it goes.
//!
//! [`Onboarding`] owns each machine's journey. It reads the [`Facts`] off
//! the app's entities, turns what the user does and what [`Auths`] and the
//! daemon answer into [`Event`]s, and carries out each [`Effect`]; its
//! views ([`view`]) draw the step and send the user's events here.
//!
//! rho names the providers and how each signs in (`rho/provider/list`),
//! which [`Auths`] reads as the machine connects, and again on Retry
//! when that failed.

pub(crate) mod agents;
pub(crate) mod machine;
mod storage;
pub(crate) mod view;

use std::collections::BTreeSet;

use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, SharedString, Subscription,
    Task, Window,
};
use rho_ui_core::agent_settings::{
    ListedModels, ModelSelection, SettingChange, SettingKey, SettingValue,
};
use rho_ui_core::{
    AuthStatus, Daemon, ModelRef, PermissionMode, Runtime, RuntimeInfo, RuntimeSignInState,
    CONVERSATION_MODEL,
};

use crate::agent_sign_in::{AgentSignIn, Over};
use crate::auths::agents::asks_freely;
use crate::auths::{Auths, AuthsEvent, Profiles, Providers};
use crate::experimental;
use crate::machines::{self, DaemonAction, MachineId, MachineStatus, Machines};
use crate::previews;
use crate::provider_form::{self, FormEvent, ProviderForm};
use crate::rho_install::{last_lines, Change, Installs, Offer};
use crate::rho_settings::{Loaded, Model, RhoSettings};
use crate::session_settings::{Fetched, InstallChanged, RuntimeInstalls};
use crate::settings::Settings;
pub(crate) use agents::{starts_on, SetupAgents};
use machine::{
    Agent, Effect, Event, Facts, Journey, KnownSignIn, Method, Models, Place, Presence, Provider,
    Rho, Scope, Step,
};

/// The agents a draft can start on besides rho's own loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StuckAgents {
    None,
    ClaudeCode,
    Any,
}

/// What the setup opened from a failed draft must suit.
#[derive(Clone, Copy)]
pub(crate) struct Stuck {
    /// The agents it can start on, which alone are offered.
    pub(crate) agents: StuckAgents,
    /// The permission mode it asks for, if not the machine's own.
    pub(crate) mode: Option<PermissionMode>,
}

/// One machine's journey under way, with what it keeps for its steps.
struct Under {
    machine: MachineId,
    journey: Journey,
    /// The failed draft the user opened it from, if one.
    reopened: Option<Stuck>,
    /// The form of the way to sign in picked, until its step is left, which
    /// stops its login.
    form: Option<(Entity<ProviderForm>, Subscription)>,
    /// The sign-in of an agent while its step shows, which going stops.
    agent_sign_in: Option<(Entity<AgentSignIn>, Subscription)>,
    /// What it waits on: its model's write.
    task: Task<()>,
}

/// Asked of [`crate::app::RhoApp`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OnboardingEvent {
    /// The machine's rho has a model now: open what waited for one.
    SetUp(MachineId),
    /// The machine's new sessions run on an agent from now on: open one.
    AgentChosen(MachineId),
    /// This machine is set up, and the user goes on to add another.
    AddMachine,
}

/// The agents of one machine, read as its connection starts and as the
/// user opens its onboarding again.
struct Found {
    machine: MachineId,
    /// `None` while they are being read.
    agents: Option<Vec<Agent>>,
    /// The failed draft whose user waits for them, to open the onboarding
    /// again.
    reopen: Option<Stuck>,
    read: Task<()>,
}

impl EventEmitter<OnboardingEvent> for Onboarding {}

/// Every machine's onboarding. A machine is onboarded once its daemon's
/// settings say its rho has no model; the app shows it as [`view`] says.
pub(crate) struct Onboarding {
    rho_settings: Entity<RhoSettings>,
    auths: Entity<Auths>,
    installs: Entity<Installs>,
    /// The installs of the agents' programs, shared with the model pickers.
    agent_installs: Entity<RuntimeInstalls>,
    machines: Entity<Machines>,
    found: Vec<Found>,
    journeys: Vec<Under>,
    _subscriptions: [Subscription; 7],
}

/// One provider the provider step lists.
pub(crate) struct Choice {
    pub(crate) provider: Provider,
    /// Shown before "More providers".
    pub(crate) popular: bool,
}

/// A list a step shows, as its daemon answered.
pub(crate) enum Listing<T> {
    Reading,
    Ready(Vec<T>),
    /// The daemon couldn't list it, in its words.
    Failed(SharedString),
}

impl Onboarding {
    pub(crate) fn new(
        rho_settings: Entity<RhoSettings>,
        auths: Entity<Auths>,
        installs: Entity<Installs>,
        machines: Entity<Machines>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let agent_installs = RuntimeInstalls::shared(cx);
        let subscriptions = [
            cx.subscribe_in(&agent_installs, window, Self::on_agent_install),
            cx.observe_in(&rho_settings, window, |this, _, window, cx| {
                this.sync(window, cx);
            }),
            cx.observe_in(&auths, window, |this, _, window, cx| {
                this.sync(window, cx);
                // Storage checks can finish without changing the step.
                if this
                    .journeys
                    .iter()
                    .any(|u| u.journey.step().chooses_store())
                {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&auths, window, |this, _, event, window, cx| {
                this.auths_event(event, window, cx);
            }),
            cx.observe_in(&installs, window, |this, _, window, cx| {
                this.sync(window, cx);
            }),
            cx.observe(&machines, |_, _, cx| cx.notify()),
            // An experimental agent switched on or off.
            cx.observe_global_in::<Settings>(window, |this, window, cx| {
                this.sync(window, cx);
                cx.notify();
            }),
        ];
        Self {
            rho_settings,
            auths,
            installs,
            agent_installs,
            machines,
            found: Vec::new(),
            journeys: Vec::new(),
            _subscriptions: subscriptions,
        }
    }

    /// `machine` connected to `daemon`: reads its runtimes, for the agents
    /// found there and the preview marks.
    pub(crate) fn connected(
        &mut self,
        machine: &MachineId,
        daemon: Daemon,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.find_agents(machine, daemon, None, window, cx);
    }

    /// Opens `machine`'s onboarding again, as the user asks from the draft
    /// `stuck` there: once its agents are read afresh, as the one
    /// remembered may be gone.
    pub(crate) fn reopen(
        &mut self,
        machine: &MachineId,
        stuck: Stuck,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(daemon) = self.rho_settings.read(cx).daemon(machine) {
            self.find_agents(machine, daemon, Some(stuck), window, cx);
        }
    }

    /// Reads the agents on `machine`, in place of what an earlier read
    /// found, then moves on whatever waited for them, and opens its
    /// onboarding again for the draft `reopen`. A list that fails, or an
    /// older rho's, has none.
    fn find_agents(
        &mut self,
        machine: &MachineId,
        daemon: Daemon,
        reopen: Option<Stuck>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let id = machine.clone();
        let read = cx.spawn_in(window, async move |this, cx| {
            let listed = daemon.list_runtimes().await;
            let runtimes = listed.ok().flatten().unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                this.runtimes_listed(&id, &runtimes, window, cx);
            });
        });
        self.found.retain(|found| found.machine != *machine);
        self.found.push(Found {
            machine: machine.clone(),
            agents: None,
            reopen,
            read,
        });
    }

    /// Takes `runtimes` as `machine`'s daemon lists them now, in place of
    /// what an earlier read found or has yet to: see [`Self::find_agents`].
    fn runtimes_listed(
        &mut self,
        machine: &MachineId,
        runtimes: &[RuntimeInfo],
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        previews::note(runtimes, cx);
        let Some(found) = self.found.iter_mut().find(|f| f.machine == *machine) else {
            return;
        };
        found.agents = Some(agents_in(runtimes, found.agents.as_deref()));
        found.read = Task::ready(());
        let reopen = found.reopen.take();
        if reopen.is_some() && self.under(machine).is_none() {
            if let Some(journey) = machine::reopen(&self.facts_for(machine, reopen, cx)) {
                self.begin(machine.clone(), journey, reopen, cx);
            }
        }
        self.sync(window, cx);
        self.check_sign_ins(machine, cx);
        cx.notify();
    }

    /// Asks whether the agents `machine` has are signed in, while it is
    /// being set up: their rows say so once known.
    fn check_sign_ins(&self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let found = self.found.iter().find(|found| found.machine == *machine);
        let Some(agents) = found.and_then(|found| found.agents.as_ref()) else {
            return;
        };
        if self.under(machine).is_some() {
            let there = (agents.iter())
                .filter(|agent| agent.presence == Presence::Found)
                .map(|agent| agent.runtime);
            self.auths
                .update(cx, |auths, cx| auths.check_listed(machine, there, cx));
        }
    }

    /// An agent's install started or ended, here or in a model picker: once
    /// one worked, takes the runtimes as listed after it.
    fn on_agent_install(
        &mut self,
        _: &Entity<RuntimeInstalls>,
        event: &InstallChanged,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(Fetched::Listed(runtimes, _)) = &event.listed {
            let settings = self.rho_settings.read(cx);
            let on = |machine: &MachineId| {
                settings
                    .daemon(machine)
                    .is_some_and(|daemon| event.on.is_of(&daemon))
            };
            let machine = (self.found.iter().map(|found| &found.machine)).find(|m| on(m));
            if let Some(machine) = machine.cloned() {
                self.runtimes_listed(&machine, runtimes, window, cx);
            }
            return;
        }
        self.sync(window, cx);
        cx.notify();
    }

    /// `machine`'s journey, while it needs one.
    pub(crate) fn journey(&self, machine: &MachineId) -> Option<&Journey> {
        self.under(machine).map(|under| &under.journey)
    }

    /// The form at `machine`'s sign-in step.
    pub(crate) fn form(&self, machine: &MachineId) -> Option<&Entity<ProviderForm>> {
        let (form, _) = self.under(machine)?.form.as_ref()?;
        Some(form)
    }

    /// The sign-in of an agent at `machine`'s step for it.
    pub(crate) fn agent_sign_in(&self, machine: &MachineId) -> Option<&Entity<AgentSignIn>> {
        let (sign_in, _) = self.under(machine)?.agent_sign_in.as_ref()?;
        Some(sign_in)
    }

    /// Why `machine`'s daemon doesn't answer, when rho is there to answer
    /// and the daemon isn't on its way: what stops the step from going on,
    /// and what to ask of it.
    pub(crate) fn unreachable(
        &self,
        machine: &MachineId,
        cx: &App,
    ) -> Option<(String, Option<DaemonAction>)> {
        let facts = self.facts(machine, cx);
        if facts.connected || !matches!(facts.rho, Rho::Installed | Rho::Unknown) {
            return None;
        }
        let machines = self.machines.read(cx);
        let action = match machines.status(machine)? {
            MachineStatus::Ready { .. } | MachineStatus::Connecting => return None,
            MachineStatus::Offline(_)
            | MachineStatus::Failed(_)
            | MachineStatus::Refused(_)
            | MachineStatus::NotBack(_)
            | MachineStatus::Stopped => Some(DaemonAction::Connect(machine.clone())),
            MachineStatus::OlderDaemon { .. } => Some(DaemonAction::Restart(machine.clone())),
            MachineStatus::OlderRho { .. } | MachineStatus::NewerDaemon => None,
        };
        Some((machines::unreachable_note(machines, machine)?, action))
    }

    fn under(&self, machine: &MachineId) -> Option<&Under> {
        self.journeys.iter().find(|under| under.machine == *machine)
    }

    /// The models `machine`'s daemon lists, each with its label, in its
    /// order: each provider's default first among its own.
    fn listed(&self, machine: &MachineId, cx: &App) -> Listing<(ModelRef, String)> {
        let rho_settings = self.rho_settings.read(cx);
        if rho_settings.is_relisting(machine) {
            return Listing::Reading;
        }
        let settings = match rho_settings.loaded(machine) {
            None | Some(Loaded::Reading) => return Listing::Reading,
            Some(Loaded::Failed(why)) => return Listing::Failed(why.clone()),
            Some(Loaded::Ready(settings)) => settings,
        };
        match settings.models() {
            ListedModels::Listed(list) => Listing::Ready(
                list.models
                    .iter()
                    .map(|choice| {
                        let model = ModelRef::new(&choice.model.provider, &choice.model.model);
                        (model, choice.label.clone())
                    })
                    .collect(),
            ),
            ListedModels::Unsupported => Listing::Failed("Rho can't list its models.".into()),
            ListedModels::Failed(why) => Listing::Failed(why.clone().into()),
        }
    }

    /// What is true of `machine` now.
    fn facts(&self, machine: &MachineId, cx: &App) -> Facts {
        let reopened = self.under(machine).and_then(|under| under.reopened);
        self.facts_for(machine, reopened, cx)
    }

    /// [`Self::facts`], for an onboarding opened from the failed draft
    /// `reopened`, if from one: only the agents it can run on, in the mode
    /// it asks for.
    fn facts_for(&self, machine: &MachineId, reopened: Option<Stuck>, cx: &App) -> Facts {
        let loaded = self.rho_settings.read(cx).loaded(machine);
        let rho = match (loaded, self.installs.read(cx).offer(machine, cx)) {
            (_, Some(Offer::Changing(Change::Install))) => Rho::Installing,
            (
                _,
                Some(Offer::Failed {
                    change: Change::Install,
                    why,
                }),
            ) => Rho::Failed(last_lines(&why).to_string()),
            (_, Some(Offer::Install)) => Rho::Missing,
            // Its daemon answers, so rho is there.
            (Some(_), _) => Rho::Installed,
            (None, _) => match self.installs.read(cx).installed(machine) {
                Some(_) => Rho::Installed,
                None => Rho::Unknown,
            },
        };
        let opens_in = match loaded {
            Some(Loaded::Ready(settings)) => settings.permission_mode(),
            None | Some(Loaded::Reading | Loaded::Failed(_)) => None,
        };
        let mode = reopened.and_then(|stuck| stuck.mode).or(opens_in);
        let suits = reopened.map_or(StuckAgents::Any, |stuck| stuck.agents);
        let mut agents = match suits {
            StuckAgents::None => Some(Vec::new()),
            StuckAgents::ClaudeCode | StuckAgents::Any => self.runtime_agents(machine, cx),
        };
        if let (StuckAgents::ClaudeCode, Some(agents)) = (suits, &mut agents) {
            agents.retain(|agent| agent.runtime == Runtime::ClaudeCode);
        }
        let models = match self.listed(machine, cx) {
            Listing::Ready(models) => {
                Models::Listed(models.into_iter().map(|(model, _)| model).collect())
            }
            Listing::Reading => Models::Reading,
            Listing::Failed(_) => Models::Failed,
        };
        let signed_in = match self.auths.read(cx).profiles(machine) {
            Some(Profiles::Ready(profiles)) => profiles
                .iter()
                .filter(|profile| profile.status == AuthStatus::SignedIn)
                .map(|profile| profile.auth.clone())
                .collect(),
            _ => BTreeSet::new(),
        };
        Facts {
            place: if machine.is_local() {
                Place::Local
            } else {
                Place::Remote
            },
            connected: loaded.is_some(),
            rho,
            model: self.rho_settings.read(cx).conversation_model(machine),
            signed_in,
            store_failure: storage::Store::read(self.auths.read(cx), machine)
                .unavailable()
                .then_some(machine::StoreFailure::Unreachable),
            models,
            agents,
            mode,
            remembered: SetupAgents::of(machine, cx).is_some(),
            reopened: reopened.is_some(),
        }
    }

    /// The same connection’s discovery, installs and sign-ins for Settings and setup.
    pub(crate) fn runtime_agents(&self, machine: &MachineId, cx: &App) -> Option<Vec<Agent>> {
        let mut agents = self
            .found
            .iter()
            .find(|found| found.machine == *machine)?
            .agents
            .clone()?;
        let remembered = SetupAgents::of(machine, cx);
        agents.retain(|agent| {
            experimental::offers(agent.runtime, cx) || remembered == Some(agent.runtime)
        });
        let agents = self.with_attempts(agents, machine, cx);
        Some(self.with_sign_ins(agents, machine, cx))
    }

    /// `agents` of `machine`, those missing with how installing each goes.
    fn with_attempts(&self, mut agents: Vec<Agent>, machine: &MachineId, cx: &App) -> Vec<Agent> {
        let Some(daemon) = self.rho_settings.read(cx).daemon(machine) else {
            return agents;
        };
        for (runtime, under_way) in self.agent_installs.read(cx).attempts(&daemon) {
            for agent in agents.iter_mut().filter(|agent| agent.runtime == runtime) {
                if let Presence::Missing { attempt, .. } = &mut agent.presence {
                    *attempt = Some(under_way.clone());
                }
            }
        }
        agents
    }

    /// `agents` of `machine`, with what is known of their sign-ins.
    fn with_sign_ins(&self, mut agents: Vec<Agent>, machine: &MachineId, cx: &App) -> Vec<Agent> {
        let auths = self.auths.read(cx);
        for agent in &mut agents {
            let asked = auths.agent_state(machine, agent.runtime);
            let waits = auths.signs_in(machine, agent.runtime) && !asks_freely(agent.runtime);
            agent.sign_in = match asked {
                None if waits => KnownSignIn::Unasked,
                state => KnownSignIn::Said(state.unwrap_or(RuntimeSignInState::Unknown)),
            };
        }
        agents
    }

    /// The providers `machine`'s provider step lists, as rho offers them:
    /// popular first, each with the forms this version can draw. A provider
    /// with none is left out.
    pub(crate) fn providers(&self, machine: &MachineId, cx: &App) -> Listing<Choice> {
        let entries = match self.auths.read(cx).providers(machine) {
            None | Some(Providers::Reading) => return Listing::Reading,
            Some(Providers::Failed(why)) => return Listing::Failed(why.clone()),
            Some(Providers::Ready(entries)) => entries,
        };
        let choices = entries.iter().filter_map(|entry| {
            let mut methods = entry
                .setup
                .methods
                .iter()
                .filter(|method| provider_form::draws(method))
                .cloned()
                .map(Method::new);
            let method = methods.next()?;
            Some(Choice {
                provider: Provider {
                    id: entry.id.clone(),
                    name: entry.name.clone(),
                    method,
                    others: methods.collect(),
                },
                popular: entry.popular,
            })
        });
        Listing::Ready(choices.collect())
    }

    /// Whether `event` would move `machine`'s journey, which the views
    /// enable a control by.
    pub(crate) fn moves(&self, machine: &MachineId, event: &Event, cx: &App) -> bool {
        let Some(under) = self.under(machine) else {
            return false;
        };
        let facts = self.facts(machine, cx);
        let step = under.journey.step();
        let (after, effect) = machine::next(step.clone(), event.clone(), &facts);
        effect.is_some() || after.as_ref() != Some(step)
    }

    /// The models `machine`'s model step lists for `scope`, each with its
    /// label.
    pub(crate) fn models(
        &self,
        machine: &MachineId,
        scope: &Scope,
        cx: &App,
    ) -> Listing<(ModelRef, String)> {
        match self.listed(machine, cx) {
            Listing::Ready(models) => Listing::Ready(
                models
                    .into_iter()
                    .filter(|(model, _)| scope.holds(model))
                    .collect(),
            ),
            other => other,
        }
    }

    /// The label `machine`'s daemon gives `model`.
    pub(crate) fn model_label(&self, machine: &MachineId, model: &ModelRef, cx: &App) -> String {
        let listed = match self.listed(machine, cx) {
            Listing::Ready(models) => models
                .into_iter()
                .find(|(listed, _)| listed == model)
                .map(|(_, label)| label),
            Listing::Reading | Listing::Failed(_) => None,
        };
        listed.unwrap_or_else(|| model.model().to_owned())
    }

    /// Follows what changed: moves every journey, which ends those of
    /// machines set up or gone, and starts the journey of a machine that
    /// needs one: connected, or offered rho.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let before = self.journeys.len();
        let machines: Vec<MachineId> = self.journeys.iter().map(|u| u.machine.clone()).collect();
        for machine in &machines {
            self.send(machine, Event::FactsChanged, window, cx);
            if let Some(Step::Restoring { provider, .. }) = self.journey(machine).map(Journey::step)
            {
                let fresh = match self.auths.read(cx).profiles(machine) {
                    None | Some(Profiles::Reading) => continue,
                    Some(Profiles::Failed(_)) => None,
                    Some(Profiles::Ready(_)) => match self.providers(machine, cx) {
                        Listing::Reading => continue,
                        Listing::Failed(_) => None,
                        Listing::Ready(choices) => choices
                            .into_iter()
                            .map(|c| c.provider)
                            .find(|p| p.id == *provider),
                    },
                };
                self.send(machine, Event::ProviderRead(fresh), window, cx);
            }
        }
        let mut known: Vec<MachineId> = self.rho_settings.read(cx).machines().cloned().collect();
        known.extend(self.installs.read(cx).offered_installs(cx));
        for machine in known {
            if self.under(&machine).is_some() {
                continue;
            }
            let Some(journey) = machine::start(&self.facts(&machine, cx)) else {
                continue;
            };
            self.begin(machine, journey, None, cx);
        }
        if self.journeys.len() != before {
            cx.notify();
        }
    }

    /// Puts `machine` on `journey`, opened from the failed draft
    /// `reopened`, if from one.
    fn begin(
        &mut self,
        machine: MachineId,
        journey: Journey,
        reopened: Option<Stuck>,
        cx: &mut Context<'_, Self>,
    ) {
        let begun = machine.clone();
        self.journeys.push(Under {
            machine,
            journey,
            reopened,
            form: None,
            agent_sign_in: None,
            task: Task::ready(()),
        });
        self.check_sign_ins(&begun, cx);
    }

    /// What [`Auths`] answered, for the journey waiting on it.
    fn auths_event(&mut self, event: &AuthsEvent, window: &mut Window, cx: &mut Context<'_, Self>) {
        let (machine, event) = match event.clone() {
            AuthsEvent::StoreReady { machine } => (machine, Event::StoreReady),
            // The form, or an agent's view, says how its sign-in goes.
            AuthsEvent::LoginEnded { .. } => return,
            AuthsEvent::Disconnected { machine } => {
                if let Some((journey, reopened)) = self.under(&machine).and_then(|under| {
                    under
                        .journey
                        .replacement()
                        .map(|journey| (journey, under.reopened))
                }) {
                    self.journeys.retain(|under| under.machine != machine);
                    // A takeover installs the new connection in the same update as forget.
                    if self.auths.read(cx).daemon(&machine).is_some() {
                        self.begin(machine, journey, reopened, cx);
                    }
                    cx.notify();
                }
                return;
            }
        };
        self.send(&machine, event, window, cx);
    }

    /// Moves `machine`'s journey on `event`, and carries out what the move
    /// asks.
    pub(crate) fn send(
        &mut self,
        machine: &MachineId,
        event: Event,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let facts = self.facts(machine, cx);
        let Some(ix) = self.journeys.iter().position(|u| u.machine == *machine) else {
            return;
        };
        let under = &mut self.journeys[ix];
        // An arrow picks each way to sign in it passes, and goes on from it.
        let arrowed = matches!(event, Event::PickMethod(_)) && window.last_input_was_keyboard();
        let (journey, effect) = under.journey.clone().apply(event, &facts);
        if let Some(journey) = journey {
            if journey != under.journey {
                under.journey = journey;
                let first = self.show_form(ix, window, cx);
                if let Some(first) = first.filter(|_| !arrowed) {
                    first.focus(window, cx);
                }
                self.show_agent_sign_in(ix, window, cx);
                cx.notify();
            }
        } else {
            self.journeys.remove(ix);
            if facts.model == Model::Chosen {
                cx.emit(OnboardingEvent::SetUp(machine.clone()));
            }
            cx.notify();
        }
        if let Some(effect) = effect {
            self.carry_out(machine, effect, window, cx);
        }
    }

    /// Ends `machine`'s setup, then goes on to add another machine.
    pub(crate) fn finish_and_add_machine(
        &mut self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.send(machine, Event::Continue, window, cx);
        cx.emit(OnboardingEvent::AddMachine);
    }

    /// Makes the form of the way to sign in journey `ix` has picked, as rho
    /// offers it now, and drops it as the step is left. It takes the keyboard
    /// unless an arrow is going through the ways.
    fn show_form(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<FocusHandle> {
        let under = &mut self.journeys[ix];
        let Some(method) = under.journey.step().form().cloned() else {
            under.form = None;
            return None;
        };
        // A new server's form turns into its Edit once it has its name.
        let adds = method.form.provider.is_none();
        let shown = under.form.as_ref().is_some_and(|(form, _)| {
            let shown = form.read(cx).method();
            shown.id == method.form.id || (adds && shown.edit)
        });
        if shown {
            return None;
        }
        // Its login, if one runs, stops before another starts.
        under.form = None;
        let machine = under.machine.clone();
        let Some(Providers::Ready(entries)) = self.auths.read(cx).providers(&machine) else {
            return None;
        };
        // A server just added is changed now, not added again.
        let all = || {
            entries
                .iter()
                .flat_map(|entry| entry.setup.methods.iter().map(move |it| (entry, it)))
        };
        let found = all()
            .find(|(_, it)| adds && it.edit && it.provider.as_ref() == Some(&method.provider))
            .or_else(|| all().find(|(_, it)| it.id == method.form.id));
        let (entry, now) = found.map(|(entry, now)| (entry.clone(), now.clone()))?;
        let form = ProviderForm::new(&self.auths, &machine, &entry, &now, window, cx)?;
        let first = form.read(cx).first_focus(cx);
        let on = machine.clone();
        let said = cx.subscribe_in(
            &form,
            window,
            move |this, _, event: &FormEvent, window, cx| {
                let event = match event {
                    FormEvent::Connected(connected) => Event::Connected {
                        provider: connected.provider.clone(),
                        auth: connected.auth.clone(),
                    },
                    FormEvent::StoreUnavailable => Event::StoreRefused,
                };
                this.send(&on, event, window, cx);
            },
        );
        self.journeys[ix].form = Some((form, said));
        first
    }

    /// Makes the agent's sign-in as journey `ix` comes to its step, and
    /// drops it as the step is left.
    fn show_agent_sign_in(&mut self, ix: usize, window: &mut Window, cx: &mut Context<'_, Self>) {
        let under = &mut self.journeys[ix];
        let Step::AgentSignIn(runtime) = *under.journey.step() else {
            under.agent_sign_in = None;
            return;
        };
        if under.agent_sign_in.is_some() {
            return;
        }
        let machine = under.machine.clone();
        let auths = &self.auths;
        let sign_in = cx.new(|cx| AgentSignIn::new(auths, &machine, runtime, window, cx));
        let focus = sign_in.read(cx).first_focus(window, cx);
        focus.focus(window, cx);
        let done =
            cx.subscribe_in(
                &sign_in,
                window,
                move |this, _, over: &Over, window, cx| match over {
                    Over::SignedIn => this.send(&machine, Event::AgentSignedIn, window, cx),
                    // The journey ends too, unless another connection took its
                    // place, where the step's Retry works.
                    Over::Disconnected => {}
                },
            );
        under.agent_sign_in = Some((sign_in, done));
    }

    fn carry_out(
        &mut self,
        machine: &MachineId,
        effect: Effect,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match effect {
            Effect::Install => {
                self.installs
                    .update(cx, |installs, cx| installs.install(machine, cx));
            }
            Effect::ReadModels => {
                self.rho_settings
                    .update(cx, |settings, cx| settings.list_models_again(machine, cx));
            }
            Effect::SaveModel(model) => self.save_model(machine, &model, window, cx),
            Effect::InstallAgent(agent) => {
                if let Some(daemon) = self.rho_settings.read(cx).daemon(machine) {
                    self.agent_installs
                        .update(cx, |installs, cx| installs.start(agent, daemon, cx));
                }
            }
            Effect::CheckAgent(agent) => {
                self.auths
                    .update(cx, |auths, cx| auths.check_agent(machine, agent, cx));
            }
            Effect::UseAgent(agent) => {
                SetupAgents::set(machine, Some(agent), cx);
                cx.emit(OnboardingEvent::AgentChosen(machine.clone()));
            }
        }
    }

    /// Sets rho's conversation model on `machine` to `model`, through the
    /// one writer of its settings.
    fn save_model(
        &mut self,
        machine: &MachineId,
        model: &ModelRef,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let change = SettingChange::Set {
            key: SettingKey::new(CONVERSATION_MODEL),
            value: SettingValue::Model(ModelSelection::Rho {
                provider: model.provider().to_owned(),
                model: model.model().to_owned(),
            }),
        };
        let answered = self.rho_settings.update(cx, |settings, cx| {
            settings.change_answered(machine, change, cx)
        });
        let Some(answered) = answered else {
            let event = Event::SaveAnswered(Err("Rho isn't connected.".to_owned()));
            self.send(machine, event, window, cx);
            return;
        };
        let id = machine.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let answer = answered
                .await
                .unwrap_or_else(|_| Err("Rho isn't connected.".into()));
            let event = Event::SaveAnswered(answer.map_err(String::from));
            let _ = this.update_in(cx, |this, window, cx| this.send(&id, event, window, cx));
        });
        if let Some(under) = self.journeys.iter_mut().find(|u| u.machine == *machine) {
            under.task = task;
        }
    }
}

/// The agents `runtimes` list: those the machine has, then those it lacks
/// that its daemon can install. One that `before` offered to install and that
/// still can't run, as without Node.js, stays, to say why; any other the
/// machine can't run is left out.
fn agents_in(runtimes: &[RuntimeInfo], before: Option<&[Agent]>) -> Vec<Agent> {
    let was_offered = |runtime| {
        before
            .unwrap_or_default()
            .iter()
            .any(|agent| agent.runtime == runtime && agent.presence != Presence::Found)
    };
    let mut agents: Vec<Agent> = runtimes
        .iter()
        .filter_map(|info| {
            let runtime = info.runtime().external()?;
            let presence = match (info.unavailable(), info.install()) {
                (None, _) => Presence::Found,
                (Some(_), Some(command)) => Presence::Missing {
                    command: command.to_owned(),
                    attempt: None,
                },
                (Some(why), None) if was_offered(runtime) => Presence::Unusable(why.to_owned()),
                (Some(_), None) => return None,
            };
            Some(Agent {
                runtime,
                name: info
                    .name
                    .clone()
                    .unwrap_or_else(|| runtime.name().to_owned()),
                company: info.company.clone(),
                defaults: info.defaults,
                account: info.account,
                preview: info.preview(),
                modes: info.permission_modes().map(<[_]>::to_vec),
                presence,
                sign_in: KnownSignIn::Said(RuntimeSignInState::Unknown),
            })
        })
        .collect();
    agents.sort_by_key(|agent| agent.presence != Presence::Found);
    agents
}
