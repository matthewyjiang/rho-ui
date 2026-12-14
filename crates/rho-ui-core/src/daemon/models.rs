//! The provider model lists the daemon keeps. It fetches a provider's
//! list when a credential for it is saved, and again when a client asks,
//! as for a model released since.

use rho_protocol::{
    methods, ClientEnvironment, ErrorCode, ModelListKind, ModelRefreshOutcome, ModelRefreshParams,
    ModelRefreshResponse, ModelRefreshTarget,
};

use super::{Daemon, DaemonError};

impl Daemon {
    /// Has the daemon fetch every signed-in provider's model lists again,
    /// with the credentials this client's environment reaches, then the
    /// models.dev catalog of model names and limits. Answers once every
    /// fetch ended, with how each went. Every loaded session's options
    /// and every model list read follow on their own.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request, as a rho too old to
    /// refresh the lists, or the connection is gone.
    /// A fetch that failed is no error: the answer says why, and the list
    /// the daemon had stays.
    pub async fn refresh_models(&self) -> Result<ModelRefreshResponse, DaemonError> {
        self.refresh(None).await
    }

    /// Has the daemon fetch rho `provider`'s model lists with profile
    /// `auth`'s credential, as after a host's address is set.
    ///
    /// # Errors
    ///
    /// Fails as [`Self::refresh_models`] does, and with the provider's
    /// words if the fetch of its chat models failed, as a server that
    /// doesn't answer fails. Its other lists, as a decision list a server
    /// that isn't Ollama's own lacks, may fail alone.
    pub async fn refresh_provider_models(
        &self,
        provider: &str,
        auth: &str,
    ) -> Result<(), DaemonError> {
        let only = ModelRefreshTarget {
            provider: provider.to_owned(),
            auth: auth.to_owned(),
        };
        let refreshed = self.refresh(Some(only)).await?;
        let failed = refreshed
            .lists
            .into_iter()
            .find_map(|list| match list.outcome {
                ModelRefreshOutcome::Failed { message }
                    if list.provider == provider && list.list == ModelListKind::Chat =>
                {
                    Some(message)
                }
                _ => None,
            });
        failed.map_or(Ok(()), |why| Err(DaemonError::Refused(why)))
    }

    /// Retry just the installed provider's chat discovery. Use the real
    /// credential method or keyless method returned by the provider list.
    ///
    /// # Errors
    /// Fails as [`Self::refresh_models`] does. A failed discovery has no count.
    pub async fn discover_cliproxyapi(&self, auth: String) -> Result<Option<u32>, DaemonError> {
        let target = ModelRefreshTarget {
            provider: "cliproxyapi".into(),
            auth,
        };
        let result = self.refresh(Some(target)).await?;
        Ok(Self::cliproxyapi_count(&result.lists))
    }

    /// The count from this discovery, not from a cached list after failure.
    pub fn cliproxyapi_count(lists: &[rho_protocol::ModelListRefresh]) -> Option<u32> {
        lists.iter().find_map(|list| match list.outcome {
            ModelRefreshOutcome::Refreshed { models }
                if list.provider == "cliproxyapi" && list.list == ModelListKind::Chat =>
            {
                Some(models)
            }
            _ => None,
        })
    }

    async fn refresh(
        &self,
        only: Option<ModelRefreshTarget>,
    ) -> Result<ModelRefreshResponse, DaemonError> {
        let params = ModelRefreshParams {
            environment: ClientEnvironment::clone(&self.environment),
            only,
        };
        self.client
            .request::<methods::ModelRefresh>(&params)
            .await
            .map_err(|error| match error.error_code() {
                Some(ErrorCode::MethodNotFound) => DaemonError::Refused(
                    "Rho on this machine is too old to refresh model lists.".to_owned(),
                ),
                _ => error.into(),
            })
    }
}
