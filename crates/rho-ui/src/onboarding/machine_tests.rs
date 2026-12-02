use super::*;

fn method(auth: &str, provider: &str, kind: MethodKind) -> Method {
    Method {
        auth: auth.to_owned(),
        provider: provider.to_owned(),
        label: auth.to_owned(),
        kind,
    }
}

/// `openai`, signed in to with its key, or with a login that reaches
/// another rho provider's models.
fn openai() -> Provider {
    Provider {
        id: "openai".to_owned(),
        name: "OpenAI".to_owned(),
        methods: vec![
            method("openai", "openai", MethodKind::Key),
            method("openai-codex", "openai-codex", MethodKind::Login),
        ],
    }
}

fn key() -> Method {
    openai().methods[0].clone()
}

fn login() -> Method {
    openai().methods[1].clone()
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
        rho: Rho::Installed,
        model: Some(Model::Unchosen),
        signed_in: BTreeSet::new(),
        models: Vec::new(),
    }
}

fn providers() -> Step {
    Step::Provider {
        more: false,
        picked: None,
    }
}

fn signing(method: Method, state: SignIn) -> Step {
    Step::SignIn {
        provider: openai(),
        method,
        state,
    }
}

fn choosing(scope: Scope, picked: Option<ModelRef>, save: Save) -> Step {
    Step::Model {
        scope,
        picked,
        save,
    }
}

fn openai_models(picked: &str, save: Save) -> Step {
    choosing(
        Scope::Provider("openai".to_owned()),
        Some(model("openai", picked)),
        save,
    )
}

fn prompt() -> Prompt {
    Prompt {
        instruction: "Enter the code".to_owned(),
        url: "https://auth.openai.com/device".to_owned(),
        url_with_code: None,
        code: Some("ABCD-1234".to_owned()),
    }
}

/// One onboarding, moved by events as the owner would.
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
    let with_models = Facts {
        models: models(),
        ..fresh(Place::Remote)
    };
    let cases = [
        (fresh(Place::Local), Some(Step::Welcome)),
        (
            Facts {
                rho: Rho::Missing,
                model: None,
                ..fresh(Place::Local)
            },
            Some(Step::Welcome),
        ),
        (
            Facts {
                model: None,
                ..fresh(Place::Local)
            },
            None,
        ),
        (
            Facts {
                model: Some(Model::Chosen),
                ..fresh(Place::Local)
            },
            None,
        ),
        (
            Facts {
                rho: Rho::Missing,
                model: None,
                ..fresh(Place::Remote)
            },
            Some(Step::Install(Install::Offered)),
        ),
        (fresh(Place::Remote), Some(providers())),
        (
            with_models,
            Some(choosing(
                Scope::All,
                Some(model("anthropic", "claude-opus")),
                Save::Idle,
            )),
        ),
        (
            Facts {
                model: Some(Model::Chosen),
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

/// A key: the provider picked under More stays picked, a refusal keeps the box with why, a saved one lists the
/// provider's models with its default picked, a refused model stays
/// pickable, and Done waits for rho to say the model is set.
#[test]
fn a_key_signs_in_and_a_model_is_saved() {
    let mut walk = Walk::start(fresh(Place::Local));
    walk.go(&Event::Continue, None, Some(&providers()));
    let more = |picked| Step::Provider { more: true, picked };
    walk.go(&Event::ToggleMore, None, Some(&more(None)));
    walk.go(
        &Event::PickProvider(openai()),
        None,
        Some(&more(Some(openai()))),
    );
    walk.go(
        &Event::Continue,
        None,
        Some(&signing(key(), SignIn::Key { refused: None })),
    );
    let save = Some(Effect::SaveKey {
        auth: "openai".to_owned(),
    });
    walk.go(
        &Event::Continue,
        save.as_ref(),
        Some(&signing(key(), SignIn::Saving)),
    );
    walk.go(
        &Event::KeyAnswered(Err("invalid key".to_owned())),
        None,
        Some(&signing(
            key(),
            SignIn::Key {
                refused: Some("invalid key".to_owned()),
            },
        )),
    );
    walk.go(
        &Event::Continue,
        save.as_ref(),
        Some(&signing(key(), SignIn::Saving)),
    );
    walk.facts.signed_in.insert("openai".to_owned());
    walk.facts.models = models();
    walk.go(
        &Event::KeyAnswered(Ok(())),
        None,
        Some(&openai_models("gpt-5.5", Save::Idle)),
    );
    walk.go(
        &Event::PickModel(model("openai", "gpt-5.5-mini")),
        None,
        Some(&openai_models("gpt-5.5-mini", Save::Idle)),
    );
    let mini = Some(Effect::SaveModel(model("openai", "gpt-5.5-mini")));
    walk.go(
        &Event::Continue,
        mini.as_ref(),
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
        mini.as_ref(),
        Some(&openai_models("gpt-5.5-mini", Save::Saving)),
    );
    let ready = Step::Ready {
        model: model("openai", "gpt-5.5-mini"),
    };
    walk.go(&Event::SaveAnswered(Ok(())), None, Some(&ready));
    walk.go(&Event::Continue, None, Some(&ready));
    walk.facts.model = Some(Model::Chosen);
    walk.go(&Event::FactsChanged, None, Some(&ready));
    walk.go(&Event::Continue, None, None);
}

/// A login starts only on Continue, shows its prompt, and lands on the
/// login's own provider's models; Cancel and Back stop it, and a failure
/// keeps the step with why.
#[test]
fn a_login_signs_in_cancels_and_fails() {
    let mut walk = Walk::start(fresh(Place::Remote));
    walk.go(&Event::PickProvider(openai()), None, Some(&walk_picked()));
    walk.go(
        &Event::Continue,
        None,
        Some(&signing(key(), SignIn::Key { refused: None })),
    );
    let idle = |failed| signing(login(), SignIn::Login(Login::Idle { failed }));
    walk.go(&Event::PickMethod(login()), None, Some(&idle(None)));
    let start = Some(Effect::StartLogin {
        auth: "openai-codex".to_owned(),
    });
    let starting = signing(login(), SignIn::Login(Login::Starting));
    let prompted = signing(login(), SignIn::Login(Login::Prompted(prompt())));

    walk.go(&Event::Continue, start.as_ref(), Some(&starting));
    walk.go(&Event::LoginPrompted(prompt()), None, Some(&prompted));
    walk.go(
        &Event::Cancel,
        Some(&Effect::CancelLogin),
        Some(&idle(None)),
    );

    walk.go(&Event::Continue, start.as_ref(), Some(&starting));
    walk.go(
        &Event::LoginEnded(Err("expired".to_owned())),
        None,
        Some(&idle(Some("expired".to_owned()))),
    );

    walk.go(&Event::Continue, start.as_ref(), Some(&starting));
    walk.go(
        &Event::Back,
        Some(&Effect::CancelLogin),
        Some(&walk_picked()),
    );

    walk.go(
        &Event::Continue,
        None,
        Some(&signing(key(), SignIn::Key { refused: None })),
    );
    walk.go(&Event::PickMethod(login()), None, Some(&idle(None)));
    walk.go(
        &Event::Continue,
        start.as_ref(),
        Some(&signing(login(), SignIn::Login(Login::Starting))),
    );
    walk.go(&Event::LoginPrompted(prompt()), None, Some(&prompted));
    walk.facts.signed_in.insert("openai-codex".to_owned());
    walk.facts.models = models();
    walk.go(
        &Event::LoginEnded(Ok(())),
        None,
        Some(&choosing(
            Scope::Provider("openai-codex".to_owned()),
            Some(model("openai-codex", "gpt-5.5-codex")),
            Save::Idle,
        )),
    );
}

fn walk_picked() -> Step {
    Step::Provider {
        more: false,
        picked: Some(openai()),
    }
}

/// What changes elsewhere does to each step: a model chosen elsewhere
/// ends the onboarding, except over this one's own save; a sign-in
/// elsewhere moves past signing in; the model list arriving picks the
/// first model in scope.
#[test]
fn changes_elsewhere_move_the_step() {
    let chosen = Facts {
        model: Some(Model::Chosen),
        ..fresh(Place::Local)
    };
    let signed_in = Facts {
        signed_in: BTreeSet::from(["openai".to_owned()]),
        models: models(),
        ..fresh(Place::Local)
    };
    let listed = Facts {
        models: models(),
        ..fresh(Place::Local)
    };
    let saving = openai_models("gpt-5.5", Save::Saving);
    let ready = Step::Ready {
        model: model("openai", "gpt-5.5"),
    };
    let cases = [
        (providers(), &chosen, None),
        (signing(key(), SignIn::Key { refused: None }), &chosen, None),
        (saving.clone(), &chosen, Some(saving)),
        (ready.clone(), &chosen, Some(ready)),
        (
            signing(login(), SignIn::Login(Login::Starting)),
            &signed_in,
            Some(signing(login(), SignIn::Login(Login::Starting))),
        ),
        (
            signing(key(), SignIn::Key { refused: None }),
            &signed_in,
            Some(openai_models("gpt-5.5", Save::Idle)),
        ),
        (
            choosing(Scope::Provider("openai".to_owned()), None, Save::Idle),
            &listed,
            Some(openai_models("gpt-5.5", Save::Idle)),
        ),
    ];
    for (step, facts, after) in cases {
        let (next, effect) = next(step.clone(), Event::FactsChanged, facts);
        assert_eq!(effect, None, "{step:?}");
        let after = after.map_or(Next::Finish, Next::To);
        assert_eq!(next, after, "{step:?} with {facts:?}");
    }
}

/// A failed install can be tried again; once rho is there, a provider
/// already signed in skips signing in.
#[test]
fn an_install_retries_then_skips_a_signed_in_provider() {
    let mut walk = Walk::start(Facts {
        rho: Rho::Missing,
        model: None,
        ..fresh(Place::Local)
    });
    walk.go(
        &Event::Continue,
        None,
        Some(&Step::Install(Install::Offered)),
    );
    walk.go(
        &Event::Continue,
        Some(&Effect::Install),
        Some(&Step::Install(Install::Running)),
    );
    walk.go(
        &Event::InstallEnded(Err("curl: no network".to_owned())),
        None,
        Some(&Step::Install(Install::Failed(
            "curl: no network".to_owned(),
        ))),
    );
    walk.go(
        &Event::Continue,
        Some(&Effect::Install),
        Some(&Step::Install(Install::Running)),
    );
    walk.go(
        &Event::InstallEnded(Ok(())),
        None,
        Some(&Step::Install(Install::Installed)),
    );
    walk.facts.rho = Rho::Installed;
    walk.facts.model = Some(Model::Unchosen);
    walk.facts.signed_in.insert("openai".to_owned());
    walk.go(&Event::Continue, None, Some(&providers()));
    walk.go(&Event::PickProvider(openai()), None, Some(&walk_picked()));
    walk.go(
        &Event::Continue,
        None,
        Some(&choosing(
            Scope::Provider("openai".to_owned()),
            None,
            Save::Idle,
        )),
    );
}
