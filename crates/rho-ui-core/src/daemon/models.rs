//! The provider model lists the daemon keeps. It fetches a provider's
//! list when a credential for it is saved, and again when a client asks,
//! as for a model released since.

use rho_protocol::{
    methods, ClientEnvironment, ErrorCode, ModelRefreshParams, ModelRefreshResponse,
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
        let params = ModelRefreshParams {
            environment: ClientEnvironment::clone(&self.environment),
            only: None,
        };
        self.client
            .request::<methods::ModelRefresh>(&params)
            .await
            .map_err(|error| match error.error_code() {
                Some(ErrorCode::MethodNotFound) => DaemonError::Refused(
                    "The machine's Rho is too old to refresh model lists. Update it.".to_owned(),
                ),
                _ => error.into(),
            })
    }
}
