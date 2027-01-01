//! An in-memory inventory for the user and one project. Like Rho, a grant
//! change invalidates both revisions; a setting change only its own.

use std::path::Path;

use rho_protocol::{
    ErrorCode, ExtensionEntry, ExtensionOrigin, ExtensionSettingValue, ExtensionStatus,
    ExtensionsListParams, ExtensionsListResponse, ExtensionsSetEnabledParams,
    ExtensionsSetSettingParams, RpcError, EXTENSIONS_LIST, EXTENSIONS_SET_ENABLED,
    EXTENSIONS_SET_SETTING,
};

use super::{FakeDaemon, State};

impl FakeDaemon {
    /// Replaces the machine's extension inventory, including its project entries.
    pub fn set_extensions(&self, entries: Vec<ExtensionEntry>) {
        self.service.lock().extensions = entries;
    }

    /// All entries with their current approvals and overrides.
    pub fn extensions(&self) -> Vec<ExtensionEntry> {
        self.service.lock().extensions.clone()
    }
}

fn visible(entry: &ExtensionEntry, workspace: Option<&Path>) -> bool {
    workspace.is_some() || entry.origin != ExtensionOrigin::Project
}

fn invalid(message: &str) -> RpcError {
    RpcError::new(ErrorCode::InvalidParams, message.to_owned())
}

impl State {
    fn inventory(&self, workspace: Option<&Path>) -> ExtensionsListResponse {
        ExtensionsListResponse::new(
            self.extensions
                .iter()
                .filter(|entry| visible(entry, workspace))
                .cloned()
                .collect(),
        )
    }

    fn extension_mut(
        &mut self,
        workspace: Option<&Path>,
        id: &str,
    ) -> Result<&mut ExtensionEntry, RpcError> {
        self.extensions
            .iter_mut()
            .find(|entry| entry.id == id && visible(entry, workspace))
            .ok_or_else(|| invalid("unknown extension"))
    }

    pub(super) fn extensions_list(
        &self,
        params: &ExtensionsListParams,
    ) -> Result<ExtensionsListResponse, RpcError> {
        self.configured.served(EXTENSIONS_LIST)?;
        Ok(self.inventory(params.workspace.as_deref()))
    }

    pub(super) fn extensions_set_enabled(
        &mut self,
        params: &ExtensionsSetEnabledParams,
    ) -> Result<ExtensionsListResponse, RpcError> {
        self.configured.served(EXTENSIONS_SET_ENABLED)?;
        let workspace = params.workspace.as_deref();
        let entry = self.extension_mut(workspace, &params.id)?;
        if params.enabled {
            if params.revision.is_none() || params.revision != entry.revision {
                return Err(invalid(
                    "the extension changed while you were reviewing it; review it again",
                ));
            }
            if matches!(entry.status, ExtensionStatus::Invalid { .. }) {
                return Err(invalid("invalid extension"));
            }
            entry.status = ExtensionStatus::Enabled;
        } else if let ExtensionStatus::Invalid { has_grant, .. } = &mut entry.status {
            *has_grant = false;
        } else {
            entry.status = ExtensionStatus::Disabled;
        }
        if let Some(revision) = &mut entry.revision {
            revision.push('+');
        }
        if let Some(settings) = &mut entry.settings {
            settings.revision.push('+');
        }
        Ok(self.inventory(workspace))
    }

    pub(super) fn extensions_set_setting(
        &mut self,
        params: ExtensionsSetSettingParams,
    ) -> Result<ExtensionsListResponse, RpcError> {
        self.configured.served(EXTENSIONS_SET_SETTING)?;
        let workspace = params.workspace.as_deref();
        let entry = self.extension_mut(workspace, &params.id)?;
        let settings = entry
            .settings
            .as_mut()
            .ok_or_else(|| invalid("no extension settings"))?;
        if params.revision != settings.revision {
            return Err(invalid(
                "extension settings changed while you were editing them; open Settings again",
            ));
        }
        if let Some(error) = &settings.error {
            return Err(invalid(error));
        }
        let field = settings
            .fields
            .iter_mut()
            .find(|field| field.name == params.key)
            .ok_or_else(|| invalid("unknown extension setting"))?;
        if let Some(value) = &params.value {
            if std::mem::discriminant(value) != std::mem::discriminant(&field.default) {
                return Err(invalid("wrong extension setting type"));
            }
            if matches!(value, ExtensionSettingValue::String(text)
                if !field.choices.is_empty() && !field.choices.contains(text))
            {
                return Err(invalid("unknown extension setting choice"));
            }
        }
        field.value = params.value.filter(|value| value != &field.default);
        field.error = None;
        settings.revision.push('+');
        Ok(self.inventory(workspace))
    }
}
