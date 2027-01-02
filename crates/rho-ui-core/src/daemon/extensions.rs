//! Extension declarations, approvals and settings on the connected machine.

use rho_protocol::{
    methods, ExtensionsApplyParams, ExtensionsListParams, ExtensionsListResponse,
    ExtensionsPrepareParams, ExtensionsPrepareResponse, ExtensionsSetEnabledParams,
    ExtensionsSetSettingParams,
};

use super::{Daemon, DaemonError};

impl Daemon {
    /// Lists the user's extensions and those that ship with Rho.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses or the connection is gone.
    pub async fn extensions(&self) -> Result<ExtensionsListResponse, DaemonError> {
        let params = ExtensionsListParams::default();
        Ok(self
            .client
            .request::<methods::ExtensionsList>(&params)
            .await?)
    }

    /// Asks the machine to preview an add, update or removal. This can fetch
    /// a repository, so only prepare a change the user requested.
    ///
    /// # Errors
    ///
    /// Fails if the machine cannot prepare the change or the connection is gone.
    pub async fn prepare_extension(
        &self,
        params: &ExtensionsPrepareParams,
    ) -> Result<ExtensionsPrepareResponse, DaemonError> {
        Ok(self
            .client
            .request::<methods::ExtensionsPrepare>(params)
            .await?)
    }

    /// Confirms the exact request and revision the user reviewed.
    ///
    /// # Errors
    ///
    /// Fails on a stale review, another refusal or a lost connection.
    pub async fn apply_extension(
        &self,
        params: &ExtensionsApplyParams,
    ) -> Result<ExtensionsListResponse, DaemonError> {
        Ok(self
            .client
            .request::<methods::ExtensionsApply>(params)
            .await?)
    }

    /// Approves the reviewed entry revision or revokes approval without a
    /// revision. Returns the fresh inventory.
    ///
    /// # Errors
    ///
    /// Fails on a stale approval, another refusal or a lost connection.
    pub async fn set_extension_enabled(
        &self,
        params: ExtensionsSetEnabledParams,
    ) -> Result<ExtensionsListResponse, DaemonError> {
        Ok(self
            .client
            .request::<methods::ExtensionsSetEnabled>(&params)
            .await?)
    }

    /// Writes or resets one override against the settings revision, without
    /// approving the extension. Returns the fresh inventory.
    ///
    /// # Errors
    ///
    /// Fails on stale settings, another refusal or a lost connection.
    pub async fn set_extension_setting(
        &self,
        params: ExtensionsSetSettingParams,
    ) -> Result<ExtensionsListResponse, DaemonError> {
        Ok(self
            .client
            .request::<methods::ExtensionsSetSetting>(&params)
            .await?)
    }
}
