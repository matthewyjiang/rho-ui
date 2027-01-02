use super::*;
use crate::session_settings::Failure;
use rho_ui_core::{SetupField, SetupKey, SetupKeyInput, SetupKeyScope};

fn method(auth: &str, provider: &str, kind: SetupKind, fields: Vec<SetupField>) -> Method {
    let mut form = SetupMethod::new(format!("{provider}:{auth}"), auth, kind, fields);
    form.provider = Some(provider.to_owned());
    form.auth = Some(auth.to_owned());
    Method::new(form)
}

fn key_field() -> SetupField {
    let key = SetupKeyInput::new("Get a key.", SetupKey::None, SetupKeyScope::Server);
    SetupField::new("key", "API key", SetupInput::Key(key))
}

fn key() -> Method {
    method("openai", "openai", SetupKind::Form, vec![key_field()])
}

/// A login that reaches another rho provider's models than [`key`].
fn login() -> Method {
    method("openai-codex", "openai-codex", SetupKind::Login, Vec::new())
}

/// `openai`, signed in to with [`key`] or [`login`].
fn openai() -> Provider {
    Provider {
        id: "openai".to_owned(),
        name: "OpenAI".to_owned(),
        method: key(),
        others: vec![login()],
    }
}

/// The local `ollama` server at `address`, whose key is optional.
fn ollama_at(address: &str) -> Provider {
    let mut key = key_field();
    key.required = false;
    let address = SetupField::new("address", "Address", SetupInput::address(address));
    Provider {
        id: "ollama".to_owned(),
        name: "Ollama".to_owned(),
        method: method(
            "ollama-api-key",
            "ollama",
            SetupKind::Form,
            vec![address, key],
        ),
        others: Vec::new(),
    }
}

fn ollama() -> Provider {
    ollama_at("http://127.0.0.1:11434/v1")
}

/// At `provider`'s form for `method`.
fn at_form(provider: Provider, method: Method) -> Step {
    sign_in(provider, method, Entry::First)
}

fn model(provider: &str, id: &str) -> ModelRef {
    ModelRef::new(provider, id)
}

/// Every provider's models, each default first.
fn models() -> Vec<ModelRef> {
    vec![
        model("anthropic", "claude-opus"),
        model("openai", "gpt-5.5"),
        model("openai", "gpt-5.5-mini"),
        model("openai-codex", "gpt-5.5-codex"),
    ]
}

/// A machine with rho and no model, nothing signed in, on `place`.
fn fresh(place: Place) -> Facts {
    Facts {
        place,
        connected: true,
        rho: Rho::Installed,
        model: Model::Unchosen,
        signed_in: BTreeSet::new(),
        store_failure: None,
        models: Models::Listed(Vec::new()),
        agents: Some(Vec::new()),
        mode: Some(PermissionMode::Bypass),
        remembered: false,
        reopened: false,
    }
}

/// `runtime`, found on the machine, taking `modes`.
fn found(runtime: Runtime, modes: &[PermissionMode]) -> Agent {
    Agent {
        runtime,
        name: runtime.name().into(),
        company: None,
        defaults: false,
        account: false,
        preview: runtime == Runtime::Devin,
        modes: Some(modes.to_vec()),
        presence: Presence::Found,
        sign_in: KnownSignIn::Said(RuntimeSignInState::Unknown),
    }
}

/// Claude Code as `presence` says, taking the modes it does.
fn claude_code(presence: Presence) -> Agent {
    use PermissionMode::{Bypass, Plan, Supervised};
    Agent {
        presence,
        ..found(Runtime::ClaudeCode, &[Plan, Supervised, Bypass])
    }
}

/// Missing, with its install as `attempt` says.
fn missing_agent(attempt: Option<Attempt>) -> Presence {
    Presence::Missing {
        command: "npm install -g adapter".to_owned(),
        attempt,
    }
}

/// Every agent, as rho 3.27 lists them.
fn agents() -> Vec<Agent> {
    use PermissionMode::{Bypass, Plan, Supervised};
    vec![
        found(Runtime::ClaudeCode, &[Plan, Supervised, Bypass]),
        found(Runtime::Antigravity, &[Plan, Bypass]),
        found(Runtime::Devin, &[Bypass]),
    ]
}

fn agent_picked(runtime: Runtime) -> Step {
    Step::providers(Some(Picked::Agent(runtime)))
}

fn providers() -> Step {
    Step::providers(None)
}

fn picked() -> Step {
    Step::providers(Some(Picked::Provider(openai())))
}

fn keying() -> Step {
    at_form(openai(), key())
}

fn logging_in() -> Step {
    at_form(openai(), login())
}

fn choosing(scope: Scope, picked: Option<ModelRef>, save: Save) -> Step {
    Step::Model {
        scope,
        picked,
        save,
    }
}

/// The models `method` of `provider` reaches.
fn reached(provider: Provider, method: Method) -> Scope {
    Scope::SignedIn {
        provider: Box::new(provider),
        method,
    }
}

fn openai_models(picked: &str, save: Save) -> Step {
    choosing(
        reached(openai(), key()),
        Some(model("openai", picked)),
        save,
    )
}

fn connected(provider: &str, auth: &str) -> Event {
    Event::Connected {
        provider: provider.to_owned(),
        auth: auth.to_owned(),
    }
}

/// One onboarding, moved by events as the owner would.
#[derive(Clone)]
struct Walk {
    facts: Facts,
    journey: Option<Journey>,
}

impl Walk {
    fn start(facts: Facts) -> Self {
        let journey = start(&facts);
        assert!(journey.is_some(), "{facts:?} needs an onboarding");
        Self { facts, journey }
    }

    /// Sends `event`, then checks the effect asked for and the step it
    /// lands on, `None` once finished.
    fn go(&mut self, event: &Event, effect: Option<&Effect>, step: Option<&Step>) {
        let journey = self.journey.take().expect("the onboarding is under way");
        let (journey, asked) = journey.apply(event.clone(), &self.facts);
        assert_eq!(asked.as_ref(), effect, "the effect of {event:?}");
        assert_eq!(
            journey.as_ref().map(Journey::step),
            step,
            "the step after {event:?}"
        );
        self.journey = journey;
    }
}

/// Where each machine's onboarding starts, if it needs one: none while
/// its settings are unread or once a model is chosen, so a configured
/// machine never sees it.
#[test]
fn start_follows_the_machine() {
    let missing = |place| Facts {
        connected: false,
        rho: Rho::Missing,
        model: Model::Unread,
        ..fresh(place)
    };
    let with_model = |model| Facts {
        model,
        ..fresh(Place::Local)
    };
    let cases = [
        (fresh(Place::Local), Some(Step::Welcome)),
        (missing(Place::Local), Some(Step::Welcome)),
        (with_model(Model::Unread), None),
        (with_model(Model::Chosen), None),
        (
            missing(Place::Remote),
            Some(Step::Install(Install::Offered)),
        ),
        (
            Facts {
                rho: Rho::Installing,
                ..missing(Place::Remote)
            },
            Some(Step::Install(Install::Running)),
        ),
        (
            Facts {
                rho: Rho::Failed("exit 1".to_owned()),
                ..missing(Place::Remote)
            },
            Some(Step::Install(Install::Failed("exit 1".to_owned()))),
        ),
        (
            Facts {
                rho: Rho::Unknown,
                ..missing(Place::Local)
            },
            None,
        ),
        (fresh(Place::Remote), Some(providers())),
        // Its agents come before anything shows, and go before its models.
        (
            Facts {
                agents: None,
                ..fresh(Place::Remote)
            },
            None,
        ),
        (
            Facts {
                agents: Some(agents()),
                models: Models::Listed(models()),
                ..fresh(Place::Remote)
            },
            Some(agent_picked(Runtime::ClaudeCode)),
        ),
        (
            Facts {
                remembered: true,
                ..fresh(Place::Local)
            },
            None,
        ),
        (
            Facts {
                models: Models::Listed(models()),
                ..fresh(Place::Remote)
            },
            Some(choosing(
                Scope::All,
                Some(model("anthropic", "claude-opus")),
                Save::Idle,
            )),
        ),
        (
            Facts {
                model: Model::Chosen,
                ..fresh(Place::Remote)
            },
            None,
        ),
    ];
    for (facts, step) in cases {
        assert_eq!(
            start(&facts).as_ref().map(Journey::step),
            step.as_ref(),
            "{facts:?}"
        );
    }
}

/// The agent picked for the user is the first that takes the mode new
/// sessions open in, never a preview.
#[test]
fn the_first_agent_that_runs_is_picked() {
    let cases = [
        (PermissionMode::Bypass, Some(Runtime::ClaudeCode)),
        (PermissionMode::Supervised, Some(Runtime::ClaudeCode)),
        (PermissionMode::Auto, None),
    ];
    for (mode, runtime) in cases {
        let facts = Facts {
            mode: Some(mode),
            agents: Some(agents()),
            ..fresh(Place::Remote)
        };
        let journey = start(&facts).expect("an onboarding");
        let step = runtime.map_or_else(providers, agent_picked);
        assert_eq!(journey.step(), &step, "{mode:?}");
    }
    let only = |agent| Facts {
        agents: Some(vec![agent]),
        ..fresh(Place::Remote)
    };
    let devin = only(found(Runtime::Devin, &[PermissionMode::Bypass]));
    let journey = start(&devin).expect("an onboarding");
    assert_eq!(
        journey.step(),
        &providers(),
        "a preview is the user's to pick"
    );
}

/// Welcome waits for the machine's agents, so none are put in above the
/// providers, and for its models. Continuing with one ends the onboarding;
/// one that doesn't take the mode new sessions open in can't be picked,
/// nor stays picked as the mode changes.
#[test]
fn an_agent_ends_the_onboarding() {
    let mut walk = Walk::start(Facts {
        agents: None,
        ..fresh(Place::Local)
    });
    walk.go(&Event::Continue, None, Some(&Step::Welcome));
    walk.facts.agents = Some(agents());
    walk.facts.models = Models::Reading;
    walk.go(&Event::Continue, None, Some(&Step::Welcome));
    walk.facts.models = Models::Listed(Vec::new());
    let claude = agent_picked(Runtime::ClaudeCode);
    walk.go(&Event::Continue, None, Some(&claude));
    let antigravity = agent_picked(Runtime::Antigravity);
    let pick = Event::PickAgent(Runtime::Antigravity);
    walk.go(&pick, None, Some(&antigravity));
    walk.facts.mode = Some(PermissionMode::Supervised);
    walk.go(&Event::FactsChanged, None, Some(&providers()));
    walk.go(&pick, None, Some(&providers()));
    walk.go(&Event::PickProvider(openai()), None, Some(&picked()));
    walk.go(&Event::PickAgent(Runtime::ClaudeCode), None, Some(&claude));
    walk.go(
        &Event::Continue,
        Some(&Effect::UseAgent(Runtime::ClaudeCode)),
        None,
    );
}

/// An agent the machine lacks is never picked for the user, nor keeps a
/// machine that lists models from them. Picked, it installs, once at a
/// time and again after a failure, and stays picked once there, for the user
/// to go on with; one that still can't run doesn't.
#[test]
fn a_missing_agent_installs_before_it_ends_the_onboarding() {
    let mut walk = Walk::start(Facts {
        agents: Some(vec![claude_code(missing_agent(None))]),
        ..fresh(Place::Remote)
    });
    let with_models = Facts {
        models: Models::Listed(models()),
        ..walk.facts.clone()
    };
    let journey = start(&with_models).expect("an onboarding");
    assert!(matches!(journey.step(), Step::Model { .. }));
    walk.go(&Event::Continue, None, Some(&providers()));

    let claude = agent_picked(Runtime::ClaudeCode);
    let install = Effect::InstallAgent(Runtime::ClaudeCode);
    walk.go(&Event::PickAgent(Runtime::ClaudeCode), None, Some(&claude));
    walk.go(&Event::Continue, Some(&install), Some(&claude));
    let becomes = |walk: &mut Walk, presence| {
        walk.facts.agents = Some(vec![claude_code(presence)]);
    };
    becomes(&mut walk, missing_agent(Some(Attempt::Running)));
    walk.go(&Event::FactsChanged, None, Some(&claude));
    walk.go(&Event::Continue, None, Some(&claude));
    let failed = Attempt::Failed(Failure::new("npm could not write"));
    becomes(&mut walk, missing_agent(Some(failed)));
    walk.go(&Event::FactsChanged, None, Some(&claude));
    walk.go(&Event::Continue, Some(&install), Some(&claude));

    let mut unusable = walk.clone();
    becomes(&mut unusable, Presence::Unusable("no node".to_owned()));
    unusable.go(&Event::FactsChanged, None, Some(&providers()));
    unusable.go(
        &Event::PickAgent(Runtime::ClaudeCode),
        None,
        Some(&providers()),
    );

    becomes(&mut walk, Presence::Found);
    walk.go(&Event::FactsChanged, None, Some(&claude));
    let done = Effect::UseAgent(Runtime::ClaudeCode);
    walk.go(&Event::Continue, Some(&done), None);
}

/// `runtime` picked, and continued with: its daemon is being asked whether
/// it is signed in.
fn asked(runtime: Runtime) -> Step {
    Step::Provider {
        more: false,
        picked: Some(Picked::Agent(runtime)),
        asked: true,
    }
}

/// An agent said to be signed out, or whose sign-in may have expired, is
/// signed in before it ends the onboarding, or continued with anyway; one
/// whose daemon can't tell ends it as ever.
#[test]
fn a_signed_out_agent_signs_in_before_it_ends_the_onboarding() {
    use RuntimeSignInState::{Expired, SignedIn, SignedOut, Unknown};
    let claude = agent_picked(Runtime::ClaudeCode);
    let done = Effect::UseAgent(Runtime::ClaudeCode);
    let said = |state| {
        Walk::start(Facts {
            agents: Some(vec![Agent {
                sign_in: KnownSignIn::Said(state),
                ..claude_code(Presence::Found)
            }]),
            ..fresh(Place::Remote)
        })
    };
    for state in [SignedIn, Unknown] {
        said(state).go(&Event::Continue, Some(&done), None);
    }
    for state in [SignedOut, Expired] {
        let mut walk = said(state);
        walk.clone().go(&Event::ContinueAnyway, Some(&done), None);
        let signing_in = Step::AgentSignIn(Runtime::ClaudeCode);
        walk.go(&Event::Continue, None, Some(&signing_in));
        walk.go(&Event::Back, None, Some(&claude));
        walk.go(&Event::Continue, None, Some(&signing_in));
        walk.go(&Event::AgentSignedIn, Some(&done), None);
    }
}

/// Antigravity is asked whether it is signed in once the user continues
/// with it, and ends the onboarding unless it says it isn't: its row then
/// says so, to go on from. Another pick meanwhile stops that.
#[test]
fn antigravity_is_asked_as_the_user_continues() {
    use RuntimeSignInState::{SignedIn, SignedOut, Unknown};
    let runtime = Runtime::Antigravity;
    let becomes = |walk: &mut Walk, sign_in| {
        walk.facts.agents = Some(vec![Agent {
            sign_in,
            ..found(runtime, &[PermissionMode::Bypass])
        }]);
    };
    let mut facts = fresh(Place::Remote);
    facts.agents = Some(vec![Agent {
        sign_in: KnownSignIn::Unasked,
        ..found(runtime, &[PermissionMode::Bypass])
    }]);
    let mut walk = Walk::start(facts);
    let (picked_agent, asked) = (agent_picked(runtime), asked(runtime));
    walk.go(&Event::FactsChanged, None, Some(&picked_agent));
    walk.go(
        &Event::Continue,
        Some(&Effect::CheckAgent(runtime)),
        Some(&asked),
    );
    walk.go(&Event::FactsChanged, None, Some(&asked));
    walk.go(&Event::Continue, None, Some(&asked));

    let mut elsewhere = walk.clone();
    elsewhere.go(&Event::PickProvider(openai()), None, Some(&picked()));
    becomes(&mut elsewhere, KnownSignIn::Said(SignedIn));
    elsewhere.go(&Event::FactsChanged, None, Some(&picked()));

    for state in [SignedIn, Unknown] {
        let mut walk = walk.clone();
        becomes(&mut walk, KnownSignIn::Said(state));
        let done = Effect::UseAgent(runtime);
        walk.go(&Event::FactsChanged, Some(&done), None);
    }
    becomes(&mut walk, KnownSignIn::Said(SignedOut));
    walk.go(&Event::FactsChanged, None, Some(&picked_agent));
    walk.go(&Event::Continue, None, Some(&Step::AgentSignIn(runtime)));
}

/// An agent to install that doesn't take the mode new sessions open in
/// can't be picked: it couldn't run them once there.
#[test]
fn an_agent_the_mode_rules_out_is_not_installed() {
    let mut walk = Walk::start(Facts {
        agents: Some(vec![claude_code(missing_agent(None))]),
        mode: Some(PermissionMode::Auto),
        ..fresh(Place::Remote)
    });
    walk.go(
        &Event::PickAgent(Runtime::ClaudeCode),
        None,
        Some(&providers()),
    );
    walk.go(&Event::Continue, None, Some(&providers()));
}

/// The user can open it again on a machine with an agent remembered, while
/// its rho has no model; Back at its first step then closes it, on this
/// machine too, but goes back to it from a sign-in.
#[test]
fn a_reopened_onboarding_closes_with_back() {
    let facts = Facts {
        remembered: true,
        reopened: true,
        ..fresh(Place::Local)
    };
    let mut walk = Walk {
        journey: reopen(&facts),
        facts,
    };
    walk.go(&Event::PickProvider(openai()), None, Some(&picked()));
    walk.go(&Event::Continue, None, Some(&keying()));
    walk.go(&Event::Back, None, Some(&picked()));
    walk.go(&Event::Back, None, None);
    let chosen = Facts {
        model: Model::Chosen,
        ..walk.facts
    };
    assert_eq!(reopen(&chosen), None);
}

/// The dots count the steps the onboarding started with, and a step
/// passed over still counts.
#[test]
fn dots_count_the_path_taken() {
    let missing = Facts {
        rho: Rho::Missing,
        ..fresh(Place::Local)
    };
    let cases = [
        (&missing, Step::Welcome, (6, 0)),
        (&missing, Step::Install(Install::Running), (6, 1)),
        (&missing, providers(), (6, 2)),
        (&missing, openai_models("gpt-5.5", Save::Idle), (6, 4)),
        (&fresh(Place::Local), providers(), (5, 1)),
        (&fresh(Place::Remote), providers(), (4, 0)),
        (
            &fresh(Place::Remote),
            Step::Ready {
                model: model("openai", "gpt-5.5"),
            },
            (4, 3),
        ),
    ];
    for (facts, step, dots) in cases {
        let path = start(facts).expect("an onboarding").path();
        assert_eq!(path.dots(&step), dots, "{facts:?} at {step:?}");
    }
}

/// A connection that replaces the one under a form opens the same form as
/// the new one offers it, or goes back to the providers.
#[test]
fn a_replacement_uses_the_new_form_or_returns_to_providers() {
    let mut facts = fresh(Place::Local);
    let mut journey = start(&facts).expect("local onboarding");
    journey.step = at_form(ollama(), ollama().method);
    let restoring = journey.replacement().expect("restoring").step;
    let read = |provider| next(restoring.clone(), Event::ProviderRead(provider), &facts);
    assert_eq!(read(Some(openai())), (Some(providers()), None));
    let moved = ollama_at("http://new.example");
    let form = at_form(moved.clone(), moved.method.clone());
    assert_eq!(read(Some(moved)), (Some(form), None));
    facts.connected = false;
    assert_eq!(next(restoring, Event::FactsChanged, &facts), (None, None));
}

/// A key: the provider picked under More stays picked, its form set up
/// lists the provider's models with its default picked, a refused model
/// stays pickable, and Done waits for rho to say the model is set.
#[test]
fn a_key_signs_in_and_a_model_is_saved() {
    let mut walk = Walk::start(fresh(Place::Local));
    walk.go(&Event::Continue, None, Some(&providers()));
    let more = |picked| Step::Provider {
        more: true,
        picked,
        asked: false,
    };
    walk.go(&Event::ToggleMore, None, Some(&more(None)));
    walk.go(
        &Event::PickProvider(openai()),
        None,
        Some(&more(Some(Picked::Provider(openai())))),
    );
    walk.go(&Event::Continue, None, Some(&keying()));
    walk.facts.models = Models::Listed(models());
    walk.go(
        &connected("openai", "openai"),
        None,
        Some(&openai_models("gpt-5.5", Save::Idle)),
    );
    walk.go(
        &Event::PickModel(model("openai", "gpt-5.5-mini")),
        None,
        Some(&openai_models("gpt-5.5-mini", Save::Idle)),
    );
    let mini = Effect::SaveModel(model("openai", "gpt-5.5-mini"));
    walk.go(
        &Event::Continue,
        Some(&mini),
        Some(&openai_models("gpt-5.5-mini", Save::Saving)),
    );
    walk.go(
        &Event::SaveAnswered(Err("conflict".to_owned())),
        None,
        Some(&openai_models(
            "gpt-5.5-mini",
            Save::Failed("conflict".to_owned()),
        )),
    );
    walk.go(
        &Event::Continue,
        Some(&mini),
        Some(&openai_models("gpt-5.5-mini", Save::Saving)),
    );
    let ready = Step::Ready {
        model: model("openai", "gpt-5.5-mini"),
    };
    walk.go(&Event::SaveAnswered(Ok(())), None, Some(&ready));
    walk.go(&Event::Continue, None, Some(&ready));
    walk.facts.model = Model::Chosen;
    walk.go(&Event::FactsChanged, None, Some(&ready));
    walk.go(&Event::Continue, None, None);
}

/// What changes elsewhere do to each step: a model chosen elsewhere ends
/// the onboarding, except over this one's own save; a daemon gone ends it,
/// except at the install, which waits for the connection it brings; a
/// sign-in to the provider elsewhere moves past signing in; the install
/// step follows the install, wherever it started, and rho installed by
/// hand ends it; and the model list arriving picks
/// the first model in scope.
#[test]
fn changes_elsewhere_move_the_step() {
    let chosen = Facts {
        model: Model::Chosen,
        ..fresh(Place::Local)
    };
    let signed_in = Facts {
        signed_in: BTreeSet::from(["openai".to_owned()]),
        models: Models::Listed(models()),
        ..fresh(Place::Local)
    };
    let listed = Facts {
        models: Models::Listed(models()),
        ..fresh(Place::Local)
    };
    let installed = fresh(Place::Local);
    let unconnected = |rho| Facts {
        connected: false,
        rho,
        model: Model::Unread,
        ..fresh(Place::Local)
    };
    let installing = unconnected(Rho::Installing);
    let failed = unconnected(Rho::Failed("exit 1".to_owned()));
    let gone = unconnected(Rho::Installed);
    let saving = openai_models("gpt-5.5", Save::Saving);
    let ready = Step::Ready {
        model: model("openai", "gpt-5.5"),
    };
    let to_openai = openai_models("gpt-5.5", Save::Idle);
    let running = Step::Install(Install::Running);
    let cases = [
        (running.clone(), &chosen, None, None),
        (providers(), &gone, None, None),
        (logging_in(), &gone, None, None),
        (
            running.clone(),
            &gone,
            Some(Step::Install(Install::Installed)),
            None,
        ),
        (
            running.clone(),
            &unconnected(Rho::Unknown),
            Some(running.clone()),
            None,
        ),
        (
            running,
            &failed,
            Some(Step::Install(Install::Failed("exit 1".to_owned()))),
            None,
        ),
        (providers(), &chosen, None, None),
        (keying(), &chosen, None, None),
        (saving.clone(), &chosen, Some(saving), None),
        (ready.clone(), &chosen, Some(ready), None),
        (keying(), &signed_in, Some(to_openai.clone()), None),
        (logging_in(), &signed_in, Some(to_openai), None),
        (
            choosing(reached(openai(), key()), None, Save::Idle),
            &listed,
            Some(openai_models("gpt-5.5", Save::Idle)),
            None,
        ),
        (
            Step::Install(Install::Failed("exit 1".to_owned())),
            &installed,
            Some(Step::Install(Install::Installed)),
            None,
        ),
        (
            Step::Install(Install::Offered),
            &installing,
            Some(Step::Install(Install::Running)),
            None,
        ),
    ];
    for (step, facts, after, effect) in cases {
        let moved = next(step.clone(), Event::FactsChanged, facts);
        assert_eq!(moved, (after, effect), "{step:?} with {facts:?}");
    }
}

/// A second Continue while a step's request is on its way sends nothing:
/// a double click never installs or saves twice. A form has its own Save.
#[test]
fn continue_waits_for_the_request_under_way() {
    let facts = fresh(Place::Local);
    let steps = [
        Step::Install(Install::Running),
        keying(),
        openai_models("gpt-5.5", Save::Saving),
    ];
    for step in steps {
        let moved = next(step.clone(), Event::Continue, &facts);
        assert_eq!(moved, (Some(step.clone()), None), "{step:?}");
    }
}

/// Welcome and the installed step go on only once rho's state is known,
/// and once it is there, its settings, which say whether it has a model
/// and so where to go.
#[test]
fn continue_waits_until_rho_is_known() {
    let installed = Step::Install(Install::Installed);
    let unconnected = |rho| Facts {
        connected: false,
        rho,
        model: Model::Unread,
        ..fresh(Place::Local)
    };
    let cases = [
        (Step::Welcome, unconnected(Rho::Unknown), Step::Welcome),
        (Step::Welcome, unconnected(Rho::Installed), Step::Welcome),
        (
            Step::Welcome,
            unconnected(Rho::Missing),
            Step::Install(Install::Offered),
        ),
        (
            installed.clone(),
            unconnected(Rho::Installed),
            installed.clone(),
        ),
        (installed, fresh(Place::Local), providers()),
    ];
    for (step, facts, after) in cases {
        let moved = next(step.clone(), Event::Continue, &facts);
        assert_eq!(moved, (Some(after), None), "{step:?} with {facts:?}");
    }
}

/// Back leads to the step before, never to Welcome on a remote machine,
/// and never away from a model being saved.
#[test]
fn back_leads_to_the_step_before() {
    let saving = openai_models("gpt-5.5", Save::Saving);
    let ready = Step::Ready {
        model: model("openai", "gpt-5.5"),
    };
    let offered = Step::Install(Install::Offered);
    let cases = [
        (offered.clone(), Place::Local, Step::Welcome),
        (offered.clone(), Place::Remote, offered),
        (providers(), Place::Local, Step::Welcome),
        (providers(), Place::Remote, providers()),
        (keying(), Place::Remote, picked()),
        (logging_in(), Place::Remote, picked()),
        (
            openai_models("gpt-5.5", Save::Idle),
            Place::Remote,
            providers(),
        ),
        (saving.clone(), Place::Remote, saving),
        (ready.clone(), Place::Remote, ready),
    ];
    for (step, place, after) in cases {
        let moved = next(step.clone(), Event::Back, &fresh(place));
        assert_eq!(moved, (Some(after), None), "{step:?} on {place:?}");
    }
}

/// A model list that failed is read again on coming to it, however the user
/// comes, and on Retry. Back from it leads to the key, which stays
/// through other changes though the provider is signed in, on either way to
/// sign in; only setting it up again goes on.
#[test]
fn a_failed_model_list_leads_back_to_the_key() {
    let mut walk = Walk::start(Facts {
        models: Models::Failed,
        signed_in: BTreeSet::from(["openai".to_owned()]),
        ..fresh(Place::Remote)
    });
    let again = |method| sign_in(openai(), method, Entry::Again);
    let keying = again(key());
    let unlisted = choosing(reached(openai(), key()), None, Save::Idle);
    walk.go(&Event::PickProvider(openai()), None, Some(&picked()));
    walk.go(&Event::Continue, Some(&Effect::ReadModels), Some(&unlisted));
    walk.go(&Event::FactsChanged, None, Some(&unlisted));
    walk.go(&Event::Continue, Some(&Effect::ReadModels), Some(&unlisted));
    walk.go(&Event::Back, None, Some(&keying));
    walk.go(&Event::FactsChanged, None, Some(&keying));
    let account = again(login());
    walk.go(&Event::PickMethod(login()), None, Some(&account));
    walk.go(&Event::FactsChanged, None, Some(&account));
    walk.go(&Event::PickMethod(key()), None, Some(&keying));
    walk.go(
        &connected("openai", "openai"),
        Some(&Effect::ReadModels),
        Some(&unlisted),
    );
    walk.facts.models = Models::Listed(models());
    let listed = openai_models("gpt-5.5", Save::Idle);
    walk.go(&Event::FactsChanged, None, Some(&listed));
    walk.go(&Event::Back, None, Some(&providers()));
}

/// A failed install can be tried again; once rho is there, a provider
/// already signed in skips signing in.
#[test]
fn an_install_retries_then_skips_a_signed_in_provider() {
    let mut walk = Walk::start(Facts {
        connected: false,
        rho: Rho::Missing,
        model: Model::Unread,
        ..fresh(Place::Local)
    });
    walk.go(
        &Event::Continue,
        None,
        Some(&Step::Install(Install::Offered)),
    );
    let running = Step::Install(Install::Running);
    walk.go(&Event::Continue, Some(&Effect::Install), Some(&running));
    walk.facts.rho = Rho::Installing;
    walk.go(&Event::FactsChanged, None, Some(&running));
    walk.facts.rho = Rho::Failed("curl: no network".to_owned());
    walk.go(
        &Event::FactsChanged,
        None,
        Some(&Step::Install(Install::Failed(
            "curl: no network".to_owned(),
        ))),
    );
    walk.go(&Event::Continue, Some(&Effect::Install), Some(&running));
    walk.facts.rho = Rho::Installed;
    let installed = Step::Install(Install::Installed);
    walk.go(&Event::FactsChanged, None, Some(&installed));
    walk.facts.connected = true;
    walk.facts.model = Model::Unchosen;
    walk.facts.signed_in.insert("openai".to_owned());
    walk.go(&Event::Continue, None, Some(&providers()));
    walk.go(&Event::PickProvider(openai()), None, Some(&picked()));
    walk.go(
        &Event::Continue,
        None,
        Some(&choosing(reached(openai(), key()), None, Save::Idle)),
    );
}

/// A server is asked its address even with its key's profile signed in: its
/// models list only once the address is set. Set up, the step lists what
/// the form says it reaches, as a new server has no name before; Back from
/// the form returns to the providers.
#[test]
fn a_server_lists_the_models_its_form_reached() {
    let mut walk = Walk::start(fresh(Place::Local));
    walk.facts.signed_in.insert("ollama-api-key".to_owned());
    walk.go(&Event::Continue, None, Some(&providers()));
    let picked = Step::providers(Some(Picked::Provider(ollama())));
    walk.go(&Event::PickProvider(ollama()), None, Some(&picked));
    let form = at_form(ollama(), ollama().method);
    walk.go(&Event::Continue, None, Some(&form));
    walk.go(&Event::Back, None, Some(&picked));
    walk.go(&Event::Continue, None, Some(&form));
    walk.facts.models = Models::Listed(vec![model("openai", "gpt-5.5"), model("mine", "llama3.2")]);
    let mine = Method {
        provider: "mine".to_owned(),
        auth: "none".to_owned(),
        ..ollama().method
    };
    walk.go(
        &connected("mine", "none"),
        None,
        Some(&choosing(
            reached(ollama(), mine),
            Some(model("mine", "llama3.2")),
            Save::Idle,
        )),
    );
}

/// A store that can't keep a key stops a form that needs one, not a
/// server's whose key is optional, unless it refused one.
#[test]
fn a_missing_store_stops_only_a_form_that_needs_it() {
    let facts = Facts {
        store_failure: Some(StoreFailure::Unreachable),
        ..fresh(Place::Local)
    };
    let server = at_form(ollama(), ollama().method);
    let state = |step: Step, event: Event, facts: &Facts| match next(step, event, facts).0 {
        Some(Step::SignIn { state, .. }) => state,
        other => panic!("left the sign-in for {other:?}"),
    };
    let unreachable = SignIn::Store(StoreFailure::Unreachable);
    assert_eq!(state(keying(), Event::FactsChanged, &facts), unreachable);
    assert_eq!(
        state(logging_in(), Event::FactsChanged, &facts),
        unreachable
    );
    assert_eq!(
        state(server.clone(), Event::FactsChanged, &facts),
        SignIn::Form
    );
    assert_eq!(
        state(server, Event::StoreRefused, &facts),
        SignIn::Store(StoreFailure::Refused)
    );
}

/// A pick the model list no longer holds, as after a server at another
/// address answered, gives way to the list's first.
#[test]
fn a_pick_the_list_dropped_goes() {
    let mut walk = Walk::start(Facts {
        models: Models::Listed(models()),
        ..fresh(Place::Local)
    });
    walk.go(
        &Event::Continue,
        None,
        Some(&choosing(
            Scope::All,
            Some(model("anthropic", "claude-opus")),
            Save::Idle,
        )),
    );
    walk.go(
        &Event::PickModel(model("openai", "gpt-5.5")),
        None,
        Some(&choosing(
            Scope::All,
            Some(model("openai", "gpt-5.5")),
            Save::Idle,
        )),
    );
    walk.facts.models = Models::Listed(vec![model("anthropic", "claude-opus")]);
    walk.go(
        &Event::FactsChanged,
        None,
        Some(&choosing(
            Scope::All,
            Some(model("anthropic", "claude-opus")),
            Save::Idle,
        )),
    );
}
