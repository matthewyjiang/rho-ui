//! First-run onboarding: signing in to a provider and choosing rho's
//! conversation model, on this machine or a remote one, while its rho has
//! none ([`machine`] says where it goes).
//!
//! [`Onboarding`] owns each machine's journey. It reads the [`Facts`] off
//! the app's entities, turns what the user does and what [`Auths`] and the
//! daemon answer into [`Event`]s, and carries out each [`Effect`]; its
//! views ([`view`]) draw the step and send the user's events here.
//!
//! The providers come from the daemon's auth profiles, one entry each,
//! until rho serves `rho/provider/list`.

mod machine;
pub(crate) mod view;

use std::collections::BTreeSet;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{App, Context, Entity, Focusable as _, Subscription, Task, Window};
use rho_ui_core::agent_settings::{
    ListedModels, ModelSelection, SettingChange, SettingKey, SettingValue,
};
use rho_ui_core::{AuthKind, AuthStatus, ModelRef};

use crate::auths::{Auths, AuthsEvent, Profiles};
use crate::machines::MachineId;
use crate::rho_install::Installs;
use crate::rho_settings::{Loaded, RhoSettings};
use crate::sign_in::key_box;
use machine::{
    Effect, Event, Facts, Journey, Method, MethodKind, Model, Place, Provider, Rho, Scope, SignIn,
    Step,
};

/// rho's agent setting for the conversation model, unset until chosen.
// TODO(rho-protocol 1.11): rho_protocol::CONVERSATION_MODEL.
const CONVERSATION_MODEL: &str = "model";

/// One machine's journey under way, with its key box.
struct Under {
    machine: MachineId,
    journey: Journey,
    key: Entity<InputState>,
    _enter: Subscription,
}

/// Every machine's onboarding. A machine is onboarded once its daemon's
/// settings say its rho has no model; the app shows it as [`view`] says.
pub(crate) struct Onboarding {
    rho_settings: Entity<RhoSettings>,
    auths: Entity<Auths>,
    installs: Entity<Installs>,
    journeys: Vec<Under>,
    /// The model being saved, if any.
    save: Task<()>,
    _subscriptions: [Subscription; 3],
}

/// One provider the provider step lists.
pub(crate) struct Choice {
    pub(crate) provider: Provider,
    /// Shown before "More providers".
    pub(crate) popular: bool,
}

impl Onboarding {
    pub(crate) fn new(
        rho_settings: Entity<RhoSettings>,
        auths: Entity<Auths>,
        installs: Entity<Installs>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let subscriptions = [
            cx.observe_in(&rho_settings, window, |this, _, window, cx| {
                this.sync(window, cx);
            }),
            cx.observe_in(&auths, window, |this, _, window, cx| this.sync(window, cx)),
            cx.subscribe_in(&auths, window, |this, _, event, window, cx| {
                this.auths_event(event, window, cx);
            }),
        ];
        Self {
            rho_settings,
            auths,
            installs,
            journeys: Vec::new(),
            save: Task::ready(()),
            _subscriptions: subscriptions,
        }
    }

    /// `machine`'s journey, while it needs one.
    pub(crate) fn journey(&self, machine: &MachineId) -> Option<&Journey> {
        self.under(machine).map(|under| &under.journey)
    }

    /// `machine`'s key box.
    pub(crate) fn key(&self, machine: &MachineId) -> Option<&Entity<InputState>> {
        self.under(machine).map(|under| &under.key)
    }

    fn under(&self, machine: &MachineId) -> Option<&Under> {
        self.journeys.iter().find(|under| under.machine == *machine)
    }

    /// What is true of `machine` now; `None` while it isn't connected.
    fn facts(&self, machine: &MachineId, cx: &App) -> Option<Facts> {
        let loaded = self.rho_settings.read(cx).loaded(machine)?;
        let (model, models) = match loaded {
            Loaded::Reading | Loaded::Failed(_) => (Model::Unread, Vec::new()),
            Loaded::Ready(settings) => {
                let key = SettingKey::new(CONVERSATION_MODEL);
                // A rho before 3.10 always has a model; a file that doesn't
                // load isn't for the onboarding to fix.
                let unchosen = settings.spec(&key).is_some()
                    && settings.value(&key).is_none()
                    && settings.errors().is_empty();
                let models = match settings.models() {
                    ListedModels::Listed(list) => list
                        .models
                        .iter()
                        .map(|choice| ModelRef::new(&choice.model.provider, &choice.model.model))
                        .collect(),
                    ListedModels::Unsupported | ListedModels::Failed(_) => Vec::new(),
                };
                let model = if unchosen {
                    Model::Unchosen
                } else {
                    Model::Chosen
                };
                (model, models)
            }
        };
        let signed_in = match self.auths.read(cx).profiles(machine) {
            Some(Profiles::Ready(profiles)) => profiles
                .iter()
                .filter(|profile| profile.status == AuthStatus::SignedIn)
                .map(|profile| profile.auth.clone())
                .collect(),
            _ => BTreeSet::new(),
        };
        Some(Facts {
            place: if machine.is_local() {
                Place::Local
            } else {
                Place::Remote
            },
            // Its daemon answered, so rho is there.
            rho: Rho::Installed,
            model,
            signed_in,
            models,
        })
    }

    /// The providers `machine`'s provider step lists: each of its daemon's
    /// auth profiles, in its order.
    // TODO(rho-protocol 1.11): rho/provider/list, falling back to this.
    pub(crate) fn providers(&self, machine: &MachineId, cx: &App) -> Vec<Choice> {
        let Some(Profiles::Ready(profiles)) = self.auths.read(cx).profiles(machine) else {
            return Vec::new();
        };
        profiles
            .iter()
            .filter_map(|profile| {
                let kind = match profile.kind {
                    AuthKind::ApiKey => MethodKind::Key,
                    AuthKind::Login => MethodKind::Login,
                    _ => return None,
                };
                let method = Method {
                    auth: profile.auth.clone(),
                    provider: profile.provider.clone(),
                    label: match kind {
                        MethodKind::Key => "API key".to_owned(),
                        MethodKind::Login => "Account".to_owned(),
                    },
                    kind,
                };
                Some(Choice {
                    provider: Provider {
                        id: profile.provider.clone(),
                        name: profile.label.clone(),
                        method,
                        others: Vec::new(),
                    },
                    popular: true,
                })
            })
            .collect()
    }

    /// Whether `event` would move `machine`'s journey, which the views
    /// enable a control by.
    pub(crate) fn moves(&self, machine: &MachineId, event: &Event, cx: &App) -> bool {
        let (Some(under), Some(facts)) = (self.under(machine), self.facts(machine, cx)) else {
            return false;
        };
        let step = under.journey.step();
        let (after, effect) = machine::next(step.clone(), event.clone(), &facts);
        effect.is_some() || after.as_ref() != Some(step)
    }

    /// The models `machine`'s model step lists for `scope`, each with its
    /// label, in the daemon's order.
    pub(crate) fn models(
        &self,
        machine: &MachineId,
        scope: &Scope,
        cx: &App,
    ) -> Vec<(ModelRef, String)> {
        let Some(Loaded::Ready(settings)) = self.rho_settings.read(cx).loaded(machine) else {
            return Vec::new();
        };
        let ListedModels::Listed(list) = settings.models() else {
            return Vec::new();
        };
        list.models
            .iter()
            .map(|choice| {
                let model = ModelRef::new(&choice.model.provider, &choice.model.model);
                (model, choice.label.clone())
            })
            .filter(|(model, _)| scope.holds(model))
            .collect()
    }

    /// The label `machine`'s daemon gives `model`.
    pub(crate) fn model_label(&self, machine: &MachineId, model: &ModelRef, cx: &App) -> String {
        let listed = match self.rho_settings.read(cx).loaded(machine) {
            Some(Loaded::Ready(settings)) => match settings.models() {
                ListedModels::Listed(list) => list
                    .models
                    .iter()
                    .find(|choice| {
                        choice.model.provider == model.provider()
                            && choice.model.model == model.model()
                    })
                    .map(|choice| choice.label.clone()),
                _ => None,
            },
            _ => None,
        };
        listed.unwrap_or_else(|| model.model().to_owned())
    }

    /// Follows what changed: starts the journey of a machine that needs one
    /// and moves the others, dropping those of machines no longer
    /// connected.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let before = self.journeys.len();
        self.journeys
            .retain(|under| self.rho_settings.read(cx).loaded(&under.machine).is_some());
        let machines: Vec<MachineId> = self.journeys.iter().map(|u| u.machine.clone()).collect();
        for machine in &machines {
            self.send(machine, Event::FactsChanged, window, cx);
        }
        let connected: Vec<MachineId> = self.rho_settings.read(cx).machines().cloned().collect();
        for machine in connected {
            if self.under(&machine).is_some() {
                continue;
            }
            let Some(journey) = self.facts(&machine, cx).as_ref().and_then(machine::start) else {
                continue;
            };
            let key = key_box("API key", window, cx);
            let entered = machine.clone();
            let enter = cx.subscribe_in(&key, window, move |this, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.send(&entered, Event::Continue, window, cx);
                }
            });
            self.journeys.push(Under {
                machine,
                journey,
                key,
                _enter: enter,
            });
            cx.notify();
        }
        if self.journeys.len() != before {
            cx.notify();
        }
    }

    /// What [`Auths`] answered, for the journey waiting on it.
    fn auths_event(&mut self, event: &AuthsEvent, window: &mut Window, cx: &mut Context<'_, Self>) {
        let (machine, event) = match event.clone() {
            AuthsEvent::KeyAnswered {
                machine,
                auth,
                answer,
            } => (
                machine,
                Event::KeyAnswered {
                    auth,
                    answer: answer.map_err(String::from),
                },
            ),
            AuthsEvent::LoginPrompted {
                machine,
                auth,
                prompt,
            } => (machine, Event::LoginPrompted { auth, prompt }),
            AuthsEvent::LoginEnded {
                machine,
                auth,
                ended,
            } => (
                machine,
                Event::LoginEnded {
                    auth,
                    ended: ended.map_err(String::from),
                },
            ),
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
        let Some(facts) = self.facts(machine, cx) else {
            return;
        };
        let Some(ix) = self.journeys.iter().position(|u| u.machine == *machine) else {
            return;
        };
        let journey = self.journeys[ix].journey.clone();
        let (journey, effect) = journey.apply(event, &facts);
        if let Some(journey) = journey {
            {
                let under = &mut self.journeys[ix];
                if journey != under.journey {
                    // The key box takes the keys as it shows.
                    let keying = |journey: &Journey| {
                        matches!(
                            journey.step(),
                            Step::SignIn {
                                state: SignIn::Key { .. },
                                ..
                            }
                        )
                    };
                    if keying(&journey) && !keying(&under.journey) {
                        under.key.read(cx).focus_handle(cx).focus(window, cx);
                    }
                    under.journey = journey;
                    cx.notify();
                }
            }
        } else {
            self.journeys.remove(ix);
            cx.notify();
        }
        if let Some(effect) = effect {
            self.carry_out(machine, effect, window, cx);
        }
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
            Effect::SaveKey { auth } => {
                let Some(key) = self.key(machine).cloned() else {
                    return;
                };
                let text = key.read(cx).value().to_string();
                // Saves nothing, so nothing answers: the step says so.
                let refused = if text.trim().is_empty() {
                    Some("Enter a key.")
                } else if self.auths.read(cx).is_busy(machine, &auth) {
                    Some("A sign-in to this provider is under way. Try again.")
                } else {
                    None
                };
                if let Some(why) = refused {
                    let event = Event::KeyAnswered {
                        auth,
                        answer: Err(why.to_owned()),
                    };
                    self.send(machine, event, window, cx);
                    return;
                }
                key.update(cx, |key, cx| key.set_value("", window, cx));
                self.auths
                    .update(cx, |auths, cx| auths.save_key(machine, &auth, text, cx));
            }
            Effect::StartLogin { auth } => {
                self.auths
                    .update(cx, |auths, cx| auths.login_to(machine, &auth, cx));
            }
            Effect::CancelLogin => {
                self.auths
                    .update(cx, |auths, cx| auths.cancel_login(machine, cx));
            }
            Effect::SaveModel(model) => self.save_model(machine, &model, window, cx),
        }
    }

    /// Sets rho's conversation model on `machine` to `model`.
    fn save_model(
        &mut self,
        machine: &MachineId,
        model: &ModelRef,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let settings = self.rho_settings.read(cx);
        let revision = match settings.loaded(machine) {
            Some(Loaded::Ready(settings)) => Some(settings.revision().clone()),
            _ => None,
        };
        let (Some(daemon), Some(revision)) = (settings.daemon(machine), revision) else {
            let event = Event::SaveAnswered(Err("Rho isn't connected.".to_owned()));
            self.send(machine, event, window, cx);
            return;
        };
        let change = SettingChange::Set {
            key: SettingKey::new(CONVERSATION_MODEL),
            value: SettingValue::Model(ModelSelection::Rho {
                provider: model.provider().to_owned(),
                model: model.model().to_owned(),
            }),
        };
        let machine = machine.clone();
        self.save = cx.spawn_in(window, async move |this, cx| {
            let saved = daemon.set_agent_settings(revision, vec![change]).await;
            let event = Event::SaveAnswered(saved.map_err(|error| error.to_string()));
            let _ = this.update_in(cx, |this, window, cx| {
                this.send(&machine, event, window, cx);
            });
        });
    }
}
