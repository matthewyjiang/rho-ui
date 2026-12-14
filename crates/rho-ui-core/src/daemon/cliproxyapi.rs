//! Endpoint-bound inference and optional local monitoring. Setup errors are
//! classified without forwarding messages from a provider or a credential store.

use rho_protocol::{
    methods, CliProxyApiEndpoint, CliProxyApiGetParams, CliProxyApiPreview, CliProxyApiSetParams,
    CliProxyApiSetResponse, ClientEnvironment, ClientError, ErrorCode, MonitorEnableParams,
    MonitorGetParams, MonitorGetResponse, MonitorPreview, MonitorValidateParams,
    MonitorValidateResponse,
};

use super::Daemon;

/// What the caller can act on. A write without an acknowledgement needs a
/// fresh read, never an automatic retry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProxySetupError {
    /// The daemon needs an update.
    #[error("The daemon needs an update.")]
    Unsupported,
    /// This client cannot administer this feature.
    #[error("This client cannot administer this feature.")]
    Denied,
    /// The proposed input is invalid.
    #[error("The proposed input is invalid.")]
    Invalid,
    /// The preview no longer applies.
    #[error("The preview no longer applies.")]
    Conflict,
    /// The credential store is unavailable.
    #[error("The credential store is unavailable.")]
    Store,
    /// The environment supplies this credential.
    #[error("The environment supplies this credential.")]
    Environment,
    /// The provider rejected the key.
    #[error("The provider rejected the key.")]
    Refused,
    /// No definitive result was received.
    #[error("No definitive result was received.")]
    Unconfirmed,
}

impl From<ClientError> for ProxySetupError {
    fn from(error: ClientError) -> Self {
        match error.error_code() {
            Some(ErrorCode::MethodNotFound) => Self::Unsupported,
            Some(
                ErrorCode::CapabilityRequired
                | ErrorCode::LocalOnly
                | ErrorCode::NotForLinkedMachines,
            ) => Self::Denied,
            Some(ErrorCode::InvalidParams) => Self::Invalid,
            Some(ErrorCode::ConfigConflict) => Self::Conflict,
            Some(ErrorCode::CredentialStoreUnavailable) => Self::Store,
            Some(ErrorCode::EnvironmentOverride) => Self::Environment,
            Some(ErrorCode::KeyRefused) => Self::Refused,
            _ => Self::Unconfirmed,
        }
    }
}

impl Daemon {
    /// Read the installed profile or preview an edited destination without
    /// contacting it. `None` means the legacy custom entry owns the name.
    ///
    /// # Errors
    /// Fails for an invalid candidate or if setup is unavailable.
    pub async fn cliproxyapi_preview(
        &self,
        candidate: Option<CliProxyApiEndpoint>,
    ) -> Result<Option<CliProxyApiPreview>, ProxySetupError> {
        let mut params = CliProxyApiGetParams::new(ClientEnvironment::clone(&self.environment));
        params.candidate = candidate;
        Ok(self
            .client
            .request::<methods::CliProxyApiGet>(&params)
            .await?
            .preview)
    }

    /// Save exactly the preview the user confirmed, including its store
    /// and prior profile. The reply includes the targeted model discovery.
    ///
    /// # Errors
    /// Fails on conflict, refusal or lost delivery. Re-read before retrying.
    pub async fn save_cliproxyapi(
        &self,
        preview: CliProxyApiPreview,
        key: Option<String>,
    ) -> Result<CliProxyApiSetResponse, ProxySetupError> {
        let mut params =
            CliProxyApiSetParams::new(ClientEnvironment::clone(&self.environment), preview);
        params.key = key;
        Ok(self
            .client
            .request::<methods::CliProxyApiSet>(&params)
            .await?)
    }

    /// Only a direct local socket can administer the monitor. An SSH
    /// forward can look like a local connection to the daemon.
    pub fn can_setup_monitor(&self) -> bool {
        #[cfg(local)]
        {
            self.link.is_none() && self.wire.is_none()
        }
        #[cfg(not(local))]
        {
            false
        }
    }

    fn require_local(&self) -> Result<(), ProxySetupError> {
        self.can_setup_monitor()
            .then_some(())
            .ok_or(ProxySetupError::Denied)
    }

    /// Discard any previous draft and optionally preview a management URL.
    /// Does not contact the proxy.
    ///
    /// # Errors
    /// Fails on a remote connection, invalid address or unavailable setup.
    pub async fn monitor_preview(
        &self,
        address: Option<String>,
    ) -> Result<MonitorGetResponse, ProxySetupError> {
        self.require_local()?;
        let params = address.map_or_else(MonitorGetParams::default, MonitorGetParams::preview);
        Ok(self.client.request::<methods::MonitorGet>(&params).await?)
    }

    /// Test the inventory at the confirmed destination without enabling it.
    ///
    /// # Errors
    /// Fails on a remote connection, expired preview or unavailable setup.
    pub async fn test_monitor(
        &self,
        preview: MonitorPreview,
        key: String,
    ) -> Result<MonitorValidateResponse, ProxySetupError> {
        self.require_local()?;
        let params = MonitorValidateParams::new(&preview, key);
        Ok(self
            .client
            .request::<methods::MonitorValidate>(&params)
            .await?)
    }

    /// Activate the tested inventory after confirmation. Returns whether
    /// cleanup of the previous credential is still pending.
    ///
    /// # Errors
    /// Fails on a remote connection, stale validation or unconfirmed write.
    pub async fn enable_monitor(&self, validation: String) -> Result<bool, ProxySetupError> {
        self.require_local()?;
        let params = MonitorEnableParams::new(validation);
        Ok(self
            .client
            .request::<methods::MonitorEnable>(&params)
            .await?
            .cleanup_pending)
    }
}
