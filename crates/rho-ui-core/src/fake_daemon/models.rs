//! The fake's provider model lists, as `rho/model/refresh` fetches them
//! again: one list, provider `fake`'s, while a profile is signed in, and
//! the models.dev catalog. Setting a server up adds its models
//! ([`super::provider_setup`]). A test releases models the lists don't have
//! yet ([`FakeDaemon::release_models`]), which a refresh that fetches
//! `fake`'s list adds to every loaded session's models and to
//! `rho/model/list`, or makes a fetch fail
//! ([`FakeDaemon::answer_model_refresh`]). A session that loads after the
//! refresh lists the fake's first models alone. A full refresh also asks
//! agy for Antigravity's models, which `rho/runtime/list` then lists,
//! unless agy fails the probe ([`super::runtimes::Antigravity::ProbeFails`]).

use std::sync::Arc;

use rho_protocol::{
    methods::ModelChoice, ModelListKind, ModelListRefresh, ModelRef, ModelRefreshOutcome,
    ModelRefreshResponse, SessionEvent,
};

use super::{model_choices, runtimes::Antigravity, FakeDaemon, State, KEY_AUTH, LOGIN_AUTH};

/// Where the fake's local Ollama server answers, as rho's default address
/// for it.
pub const OLLAMA_ADDRESS: &str = "http://127.0.0.1:11434/v1";

/// The models the local Ollama server has pulled.
pub(super) const OLLAMA_MODELS: [&str; 3] = ["gpt-oss:20b", "qwen3-coder:30b", "llama3.2"];

/// The provider of every fake model.
const PROVIDER: &str = "fake";

/// How many models the fake's models.dev catalog names, as a refresh of it
/// reports.
const CATALOG_MODELS: u32 = 1204;

/// What `rho/model/refresh` finds and answers, and whether
/// `rho/model/list` answers.
#[derive(Debug, Default)]
pub(super) struct FakeModelRefresh {
    /// Models provider `fake` released that its list doesn't have yet.
    released: Vec<ModelChoice>,
    /// What a refresh answers for the provider lists, in place of what it
    /// finds.
    lists: Option<Vec<ModelListRefresh>>,
    /// How many refreshes the daemon answered.
    answered: usize,
    /// Whether the local Ollama server is stopped.
    pub(super) ollama_stopped: bool,
    /// How many `rho/model/list` requests have yet to fail.
    pub(super) failed_lists: usize,
}

impl State {
    /// Lists `models` as `provider`'s, in place of those it had.
    pub(super) fn list_models_of(&mut self, provider: &str, models: Vec<ModelChoice>) {
        self.models.send_modify(|list| {
            let list = Arc::make_mut(list);
            list.models
                .retain(|choice| choice.model.provider != provider);
            list.models.extend(models);
        });
    }

    /// Fetches the model lists again: when `fake`'s list refreshes, the
    /// models released join it, and every loaded session and model list
    /// reader hears of them.
    pub(super) fn refresh_models(&mut self) -> ModelRefreshResponse {
        self.model_refresh.answered += 1;
        let signed_in = [KEY_AUTH, LOGIN_AUTH]
            .iter()
            .any(|auth| self.auth.is_signed_in(auth));
        let lists = self.model_refresh.lists.clone().unwrap_or_else(|| {
            let found = self.models.borrow().models.len() + self.model_refresh.released.len();
            let found = u32::try_from(found).unwrap_or(u32::MAX);
            signed_in
                .then(|| ModelListRefresh {
                    provider: PROVIDER.to_owned(),
                    list: ModelListKind::Chat,
                    outcome: ModelRefreshOutcome::Refreshed { models: found },
                })
                .into_iter()
                .collect()
        });
        let fetched = lists.iter().any(|list| {
            list.provider == PROVIDER
                && list.list == ModelListKind::Chat
                && matches!(list.outcome, ModelRefreshOutcome::Refreshed { .. })
        });
        if fetched {
            self.add_released();
        }
        // agy's probe answers nothing here: one that fails is only logged.
        if self.antigravity == Antigravity::Unlisted {
            self.antigravity = Antigravity::Installed;
        }
        ModelRefreshResponse {
            lists,
            catalog: Some(ModelRefreshOutcome::Refreshed {
                models: CATALOG_MODELS,
            }),
        }
    }

    /// Adds the models released to the lists.
    fn add_released(&mut self) {
        let released = std::mem::take(&mut self.model_refresh.released);
        self.add(released);
    }

    /// Adds `models` to the lists, telling every loaded session and model
    /// list reader.
    fn add(&mut self, models: Vec<ModelChoice>) {
        if models.is_empty() {
            return;
        }
        for session in self.sessions.values_mut() {
            session.settings.released.extend(models.iter().cloned());
            let options = session.settings.options();
            session.publish(SessionEvent::OptionsChanged {
                options: Box::new(options),
            });
        }
        self.models
            .send_modify(|list| Arc::make_mut(list).models.extend(models));
    }
}

impl FakeDaemon {
    /// Provider `fake` releases `models`, each a `(model, label)`: the
    /// next refresh that fetches its list adds them.
    pub fn release_models(&self, models: &[(&str, &str)]) {
        self.service
            .lock()
            .model_refresh
            .released
            .extend(model_choices(models));
    }

    /// Lists `models` of `provider`, each a `(model, label)`, now, as a
    /// sign-in to it does: every loaded session and model list reader
    /// hears of it.
    pub fn add_models(&self, provider: &str, models: &[(&str, &str)]) {
        let models = models
            .iter()
            .map(|&(model, label)| {
                let model = ModelRef {
                    provider: provider.to_owned(),
                    model: model.to_owned(),
                };
                ModelChoice {
                    reasoning: Some(super::reasoning_levels(&model)),
                    model,
                    label: label.to_owned(),
                }
            })
            .collect();
        self.service.lock().add(models);
    }

    /// From now on `rho/model/refresh` answers `lists` for the provider
    /// lists, as when a provider's fetch fails, or with `None` what it
    /// finds again. It adds the models released only if `lists` has
    /// `fake`'s chat list refreshed.
    pub fn answer_model_refresh(&self, lists: Option<Vec<ModelListRefresh>>) {
        self.service.lock().model_refresh.lists = lists;
    }

    /// Fails the next `count` `rho/model/list` requests. As with rho's
    /// daemon, a client whose request failed hears of no change to the
    /// models until it asks again.
    pub fn fail_model_lists(&self, count: usize) {
        self.service.lock().model_refresh.failed_lists = count;
    }

    /// Stops the local Ollama server, so connecting to it fails.
    pub fn stop_ollama(&self) {
        self.service.lock().model_refresh.ollama_stopped = true;
    }

    /// Starts the local Ollama server again.
    pub fn start_ollama(&self) {
        self.service.lock().model_refresh.ollama_stopped = false;
    }

    /// How many `rho/model/refresh` requests the daemon answered.
    pub fn model_refreshes(&self) -> usize {
        self.service.lock().model_refresh.answered
    }
}
