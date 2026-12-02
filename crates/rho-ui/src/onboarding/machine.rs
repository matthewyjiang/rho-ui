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
//! Provider. Install is there only while rho is missing. Choosing a
//! provider and signing in are passed over when the daemon already lists models, or when the
//! provider picked is signed in.

use std::collections::BTreeSet;

use rho_ui_core::ModelRef;

/// Which machine an onboarding sets up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// This machine: the onboarding starts with a welcome.
    Local,
    /// A remote one, set up from a session started there.
    Remote,
}

/// Whether the machine has rho.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rho {
    Missing,
    Installed,
}

/// Whether the machine's rho has a conversation model, which rho leaves
/// unchosen until someone picks one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Model {
    Chosen,
    Unchosen,
}

/// What is true of the machine now, which the owner reads off the app each
/// time it moves the machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Facts {
    pub(crate) place: Place,
    pub(crate) rho: Rho,
    /// `None` until its daemon's settings are read.
    pub(crate) model: Option<Model>,
    /// The auth profiles with credentials, by ID.
    pub(crate) signed_in: BTreeSet<String>,
    /// The models the daemon lists, in its order: each provider's default
    /// first among its own.
    pub(crate) models: Vec<ModelRef>,
}

/// A provider the user can pick: one entry of rho's provider list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Provider {
    /// rho's provider ID naming it, which keys its logo.
    pub(crate) id: String,
    /// What a person reads, such as `OpenAI`.
    pub(crate) name: String,
    /// How to sign in to it, in rho's order of preference; never empty.
    pub(crate) methods: Vec<Method>,
}

/// One way to sign in to a [`Provider`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Method {
    /// The auth profile it signs in to.
    pub(crate) auth: String,
    /// The rho provider whose models the profile reaches.
    pub(crate) provider: String,
    /// A short label read beside the provider's name, such as `API key`.
    pub(crate) label: String,
    pub(crate) kind: MethodKind,
}

/// How a [`Method`] signs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MethodKind {
    /// With an API key the user pastes.
    Key,
    /// With the provider's login, in a browser.
    Login,
}

/// Where an onboarding is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Welcome,
    Install(Install),
    Provider {
        /// Whether the providers past the popular ones show.
        more: bool,
        picked: Option<Provider>,
    },
    SignIn {
        provider: Provider,
        method: Method,
        state: SignIn,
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

/// How far installing rho has come.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Install {
    Offered,
    Running,
    Installed,
    /// It failed: the installer's last words.
    Failed(String),
}

/// How far signing in has come, by the method's kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SignIn {
    /// The key box, with why the provider refused the last key, if it did.
    Key {
        refused: Option<String>,
    },
    /// A key on its way to the daemon.
    Saving,
    Login(Login),
}

/// A login's progress.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Login {
    /// Not started, or ended without signing in, and why it failed, if it
    /// did.
    Idle { failed: Option<String> },
    /// Started; its prompt hasn't arrived.
    Starting,
    /// What the user must do in the browser.
    Prompted(Prompt),
}

/// What a login asks of the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Prompt {
    pub(crate) instruction: String,
    /// The page to sign in on, as shown.
    pub(crate) url: String,
    /// The page with the code filled in, when the provider gives one.
    pub(crate) url_with_code: Option<String>,
    /// The code to enter on the page, for a device login.
    pub(crate) code: Option<String>,
}

/// Which models the model step lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// Every model the daemon lists, when no provider was picked here.
    All,
    /// The models of the rho provider just signed in to.
    Provider(String),
}

impl Scope {
    /// Whether the step lists `model`.
    pub(crate) fn holds(&self, model: &ModelRef) -> bool {
        match self {
            Self::All => true,
            Self::Provider(provider) => model.provider() == provider,
        }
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
    /// The step's primary action: Get started, Install, Continue, Done.
    Continue,
    Back,
    ToggleMore,
    PickProvider(Provider),
    PickMethod(Method),
    PickModel(ModelRef),
    /// Stops the login under way.
    Cancel,
    InstallEnded(Result<(), String>),
    KeyAnswered(Result<(), String>),
    LoginPrompted(Prompt),
    /// The login ended; a cancelled one sends nothing.
    LoginEnded(Result<(), String>),
    SaveAnswered(Result<(), String>),
    /// [`Facts`] changed, as when a sign-in elsewhere lands or the model
    /// list arrives.
    FactsChanged,
}

/// What the owner must do for a move.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    /// Run rho's installer; answer with [`Event::InstallEnded`].
    Install,
    /// Save the key box's text for `auth`; answer with
    /// [`Event::KeyAnswered`].
    SaveKey {
        auth: String,
    },
    /// Start `auth`'s login; answer with [`Event::LoginPrompted`] and
    /// [`Event::LoginEnded`].
    StartLogin {
        auth: String,
    },
    CancelLogin,
    /// Set rho's conversation model; answer with [`Event::SaveAnswered`].
    SaveModel(ModelRef),
}

/// Where a move leads.
#[expect(
    clippy::large_enum_variant,
    reason = "made and taken apart once per event, never kept"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    To(Step),
    /// The machine is set up: the onboarding closes.
    Finish,
}

/// The steps one onboarding goes through, fixed when it starts, for its
/// progress dots: a step passed over still counts, as done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Path {
    welcome: bool,
    install: bool,
}

impl Path {
    /// The path an onboarding starting from `facts` takes.
    pub(crate) fn of(facts: &Facts) -> Self {
        Self {
            welcome: facts.place == Place::Local,
            install: facts.rho == Rho::Missing,
        }
    }

    /// How many steps the path has, and which of them `step` is.
    pub(crate) fn dots(self, step: &Step) -> (usize, usize) {
        let before = usize::from(self.welcome) + usize::from(self.install);
        let at = match step {
            Step::Welcome => 0,
            Step::Install(_) => usize::from(self.welcome),
            Step::Provider { .. } => before,
            Step::SignIn { .. } => before + 1,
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

    pub(crate) fn path(&self) -> Path {
        self.path
    }

    /// Moves the journey on `event`: the journey after it, `None` once the
    /// machine is set up, and the effect to carry out.
    pub(crate) fn apply(self, event: Event, facts: &Facts) -> (Option<Self>, Option<Effect>) {
        let (next, effect) = next(self.step, event, facts);
        let journey = match next {
            Next::To(step) => Some(Self {
                step,
                path: self.path,
            }),
            Next::Finish => None,
        };
        (journey, effect)
    }
}

/// The onboarding a machine needs, from what is true of it: none once its
/// rho has a model, or while its settings are still being read.
pub(crate) fn start(facts: &Facts) -> Option<Journey> {
    let step = match (facts.rho, facts.model, facts.place) {
        (Rho::Missing, _, Place::Local) | (Rho::Installed, Some(Model::Unchosen), Place::Local) => {
            Step::Welcome
        }
        (Rho::Missing, _, Place::Remote) => Step::Install(Install::Offered),
        (Rho::Installed, Some(Model::Unchosen), Place::Remote) => match past_install(facts) {
            Next::To(step) => step,
            Next::Finish => return None,
        },
        (Rho::Installed, Some(Model::Chosen) | None, _) => return None,
    };
    Some(Journey {
        step,
        path: Path::of(facts),
    })
}

/// Where the journey goes once rho is there: done if a model is chosen,
/// to the model if the daemon lists some, else to the providers.
fn past_install(facts: &Facts) -> Next {
    if facts.model == Some(Model::Chosen) {
        Next::Finish
    } else if facts.models.is_empty() {
        Next::To(Step::Provider {
            more: false,
            picked: None,
        })
    } else {
        Next::To(model_step(Scope::All, facts))
    }
}

/// The model step listing `scope`, with its first model picked: the
/// provider's default, as rho lists it first.
fn model_step(scope: Scope, facts: &Facts) -> Step {
    let picked = facts
        .models
        .iter()
        .find(|model| scope.holds(model))
        .cloned();
    Step::Model {
        scope,
        picked,
        save: Save::Idle,
    }
}

/// The sign-in step for `method` of `provider`, before anything is sent.
fn sign_in(provider: Provider, method: Method) -> Step {
    let state = match method.kind {
        MethodKind::Key => SignIn::Key { refused: None },
        MethodKind::Login => SignIn::Login(Login::Idle { failed: None }),
    };
    Step::SignIn {
        provider,
        method,
        state,
    }
}

/// The one place a step changes: where `event` takes `step`, and what the
/// owner must do for it. An event that means nothing at `step` leaves it.
#[expect(
    clippy::too_many_lines,
    reason = "one exhaustive match over every step and event is the point"
)]
pub(crate) fn next(step: Step, event: Event, facts: &Facts) -> (Next, Option<Effect>) {
    let to = |step| (Next::To(step), None);
    match (step, event) {
        // Set up elsewhere, as in the TUI: nothing is left to do, unless the
        // model being saved or shown is this onboarding's own.
        (
            step @ (Step::Ready { .. }
            | Step::Model {
                save: Save::Saving, ..
            }),
            Event::FactsChanged,
        ) => to(step),
        (_, Event::FactsChanged) if facts.model == Some(Model::Chosen) => (Next::Finish, None),

        (Step::Welcome, Event::Continue) => match facts.rho {
            Rho::Missing => to(Step::Install(Install::Offered)),
            Rho::Installed => (past_install(facts), None),
        },

        (Step::Install(Install::Offered | Install::Failed(_)), Event::Continue) => (
            Next::To(Step::Install(Install::Running)),
            Some(Effect::Install),
        ),
        (Step::Install(Install::Running), Event::InstallEnded(ended)) => to(Step::Install(
            ended.map_or_else(Install::Failed, |()| Install::Installed),
        )),
        (Step::Install(Install::Offered), Event::FactsChanged) if facts.rho == Rho::Installed => {
            to(Step::Install(Install::Installed))
        }
        (Step::Install(Install::Installed), Event::Continue) => (past_install(facts), None),
        (Step::Install(Install::Offered | Install::Failed(_)), Event::Back)
            if facts.place == Place::Local =>
        {
            to(Step::Welcome)
        }

        (Step::Provider { more, .. }, Event::PickProvider(provider)) => to(Step::Provider {
            more,
            picked: Some(provider),
        }),
        (Step::Provider { more, picked }, Event::ToggleMore) => to(Step::Provider {
            more: !more,
            picked,
        }),
        (
            Step::Provider {
                picked: Some(provider),
                ..
            },
            Event::Continue,
        ) => {
            let signed_in = provider
                .methods
                .iter()
                .find(|method| facts.signed_in.contains(&method.auth));
            match signed_in {
                Some(method) => to(model_step(Scope::Provider(method.provider.clone()), facts)),
                None => match provider.methods.first().cloned() {
                    Some(method) => to(sign_in(provider, method)),
                    None => to(Step::Provider {
                        more: false,
                        picked: None,
                    }),
                },
            }
        }
        (Step::Provider { .. }, Event::Back) if facts.place == Place::Local => to(Step::Welcome),

        (
            Step::SignIn {
                provider,
                method,
                state,
            },
            event,
        ) => sign_in_next(provider, method, state, event, facts),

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
        (
            Step::Model {
                scope,
                picked: Some(model),
                save: Save::Idle | Save::Failed(_),
            },
            Event::Continue,
        ) => (
            Next::To(Step::Model {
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
        // The list arrives after the sign-in that grew it.
        (
            Step::Model {
                scope,
                picked: None,
                save,
            },
            Event::FactsChanged,
        ) => to(Step::Model {
            picked: facts
                .models
                .iter()
                .find(|model| scope.holds(model))
                .cloned(),
            scope,
            save,
        }),
        (
            Step::Model {
                save: Save::Idle | Save::Failed(_),
                ..
            },
            Event::Back,
        ) => to(Step::Provider {
            more: false,
            picked: None,
        }),

        // Done waits for the daemon to say the model is set, so the
        // onboarding can't start again as it closes.
        (Step::Ready { .. }, Event::Continue) if facts.model == Some(Model::Chosen) => {
            (Next::Finish, None)
        }
        // Anything else means nothing at this step.
        (step, _) => to(step),
    }
}

/// [`next`] at the sign-in step.
fn sign_in_next(
    provider: Provider,
    method: Method,
    state: SignIn,
    event: Event,
    facts: &Facts,
) -> (Next, Option<Effect>) {
    let signed_in = |method: &Method| model_step(Scope::Provider(method.provider.clone()), facts);
    let with = |provider, method, state| {
        Next::To(Step::SignIn {
            provider,
            method,
            state,
        })
    };
    match (state, event) {
        // A sign-in landed elsewhere, as in Settings.
        (_, Event::FactsChanged) if facts.signed_in.contains(&method.auth) => {
            (Next::To(signed_in(&method)), None)
        }
        (SignIn::Saving, Event::KeyAnswered(Ok(())))
        | (SignIn::Login(_), Event::LoginEnded(Ok(()))) => (Next::To(signed_in(&method)), None),

        (SignIn::Key { .. } | SignIn::Login(Login::Idle { .. }), Event::PickMethod(picked)) => {
            (Next::To(sign_in(provider, picked)), None)
        }
        (SignIn::Key { .. } | SignIn::Login(Login::Idle { .. }), Event::Back) => (
            Next::To(Step::Provider {
                more: false,
                picked: Some(provider),
            }),
            None,
        ),
        (SignIn::Login(Login::Starting | Login::Prompted(_)), Event::Back) => (
            Next::To(Step::Provider {
                more: false,
                picked: Some(provider),
            }),
            Some(Effect::CancelLogin),
        ),

        (SignIn::Key { .. }, Event::Continue) => {
            let auth = method.auth.clone();
            (
                with(provider, method, SignIn::Saving),
                Some(Effect::SaveKey { auth }),
            )
        }
        (SignIn::Saving, Event::KeyAnswered(Err(why))) => (
            with(provider, method, SignIn::Key { refused: Some(why) }),
            None,
        ),

        (SignIn::Login(Login::Idle { .. }), Event::Continue) => {
            let auth = method.auth.clone();
            (
                with(provider, method, SignIn::Login(Login::Starting)),
                Some(Effect::StartLogin { auth }),
            )
        }
        (SignIn::Login(Login::Starting | Login::Prompted(_)), Event::LoginPrompted(prompt)) => (
            with(provider, method, SignIn::Login(Login::Prompted(prompt))),
            None,
        ),
        (SignIn::Login(Login::Starting | Login::Prompted(_)), Event::Cancel) => (
            with(
                provider,
                method,
                SignIn::Login(Login::Idle { failed: None }),
            ),
            Some(Effect::CancelLogin),
        ),
        (SignIn::Login(Login::Starting | Login::Prompted(_)), Event::LoginEnded(Err(why))) => (
            with(
                provider,
                method,
                SignIn::Login(Login::Idle { failed: Some(why) }),
            ),
            None,
        ),

        (state, _) => (with(provider, method, state), None),
    }
}

#[cfg(test)]
#[path = "machine_tests.rs"]
mod tests;
