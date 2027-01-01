//! Extension declarations, approvals and settings on the connected machine.

use std::path::Path;

use rho_protocol::{
    methods, ErrorCode, ExtensionEntry, ExtensionsListParams, ExtensionsSetEnabledParams,
    ExtensionsSetSettingParams,
};

use super::{Daemon, DaemonError};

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
    ) -> Result<Option<Vec<ExtensionEntry>>, DaemonError> {
        let params = ExtensionsListParams::new(workspace.map(Path::to_path_buf));
        match self
            .client
            .request::<methods::ExtensionsList>(&params)
            .await
        {
            Ok(list) => Ok(Some(list.entries)),
            Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => Ok(None),
            Err(error) => Err(error.into()),
        }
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
    ) -> Result<Vec<ExtensionEntry>, DaemonError> {
        let list = self
            .client
            .request::<methods::ExtensionsSetEnabled>(&params)
            .await?;
        Ok(list.entries)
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
    ) -> Result<Vec<ExtensionEntry>, DaemonError> {
        let list = self
            .client
            .request::<methods::ExtensionsSetSetting>(&params)
            .await?;
        Ok(list.entries)
    }
}
