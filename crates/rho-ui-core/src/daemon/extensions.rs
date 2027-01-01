//! Extension declarations, approvals and settings on the connected machine.

use std::path::Path;

use rho_protocol::{
    methods, ClientError, ErrorCode, ExtensionsApplyParams, ExtensionsListParams,
    ExtensionsListResponse, ExtensionsPrepareParams, ExtensionsPrepareResponse,
    ExtensionsSetEnabledParams, ExtensionsSetSettingParams,
};

use super::{Daemon, DaemonError};

// Listing and preparing changes arrived in separate Rho releases.
fn if_supported<T>(response: Result<T, ClientError>) -> Result<Option<T>, DaemonError> {
    match response {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

impl Daemon {
    /// Lists the user's extensions and, given a workspace, the project's.
    /// `None` means the daemon predates extension management.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses the workspace or the connection is gone.
    pub async fn extensions(
        &self,
        workspace: Option<&Path>,
    ) -> Result<Option<ExtensionsListResponse>, DaemonError> {
        let params = ExtensionsListParams::new(workspace.map(Path::to_path_buf));
        if_supported(
            self.client
                .request::<methods::ExtensionsList>(&params)
                .await,
        )
    }

    /// Asks the machine to preview an add, update or removal. This can fetch
    /// a repository, so only prepare a change the user requested.
    /// `None` means Rho predates previews, even if it can list extensions.
    ///
    /// # Errors
    ///
    /// Fails if the machine cannot prepare the change or the connection is gone.
    pub async fn prepare_extension(
        &self,
        params: &ExtensionsPrepareParams,
    ) -> Result<Option<ExtensionsPrepareResponse>, DaemonError> {
        if_supported(
            self.client
                .request::<methods::ExtensionsPrepare>(params)
                .await,
        )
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
    /// revision. Returns the fresh inventory for the same workspace.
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
