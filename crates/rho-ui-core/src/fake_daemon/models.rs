//! The fake's provider model lists, as `rho/model/refresh` fetches them
//! again: one list, provider `fake`'s, while a profile is signed in, and
//! the models.dev catalog. A test releases models the lists don't have
//! yet ([`FakeDaemon::release_models`]), which a refresh that fetches
//! `fake`'s list adds to every loaded session's models and to
//! `rho/model/list`, or makes a fetch fail
//! ([`FakeDaemon::answer_model_refresh`]). A session that loads after the
//! refresh lists the fake's first models alone.

use std::sync::Arc;

use rho_protocol::{
    methods::ModelChoice, ModelListKind, ModelListRefresh, ModelRefreshOutcome,
    ModelRefreshResponse, SessionEvent,
};

use super::{model_choices, FakeDaemon, State, KEY_AUTH, LOGIN_AUTH};

/// The provider of every fake model.
const PROVIDER: &str = "fake";

/// How many models the fake's models.dev catalog names, as a refresh of it
/// reports.
const CATALOG_MODELS: u32 = 1204;

/// What `rho/model/refresh` finds and answers.
#[derive(Debug, Default)]
pub(super) struct FakeModelRefresh {
    /// Models provider `fake` released that its list doesn't have yet.
    released: Vec<ModelChoice>,
    /// What a refresh answers for the provider lists, in place of what it
    /// finds.
    lists: Option<Vec<ModelListRefresh>>,
    /// How many refreshes the daemon answered.
    answered: usize,
}

impl State {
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
        ModelRefreshResponse {
            lists,
            catalog: Some(ModelRefreshOutcome::Refreshed {
                models: CATALOG_MODELS,
            }),
        }
    }

    /// Adds the models released to the lists, telling every loaded
    /// session and model list reader.
    fn add_released(&mut self) {
        let released = std::mem::take(&mut self.model_refresh.released);
        if released.is_empty() {
            return;
        }
        for session in self.sessions.values_mut() {
            session.settings.released.extend(released.iter().cloned());
            let options = session.settings.options();
            session.publish(SessionEvent::OptionsChanged {
                options: Box::new(options),
            });
        }
        self.models
            .send_modify(|list| Arc::make_mut(list).models.extend(released));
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

    /// From now on `rho/model/refresh` answers `lists` for the provider
    /// lists, as when a provider's fetch fails, or with `None` what it
    /// finds again. It adds the models released only if `lists` has
    /// `fake`'s chat list refreshed.
    pub fn answer_model_refresh(&self, lists: Option<Vec<ModelListRefresh>>) {
        self.service.lock().model_refresh.lists = lists;
    }

    /// How many `rho/model/refresh` requests the daemon answered.
    pub fn model_refreshes(&self) -> usize {
        self.service.lock().model_refresh.answered
    }
}
