//! One machine's defaults for new sessions on an external runtime.
use std::collections::BTreeMap;

use rho_protocol::{ConfigRevision, ConfigTable, TableChange};
use serde::{Deserialize, Serialize};

use super::{Daemon, DaemonError};
use crate::{ModelRef, Runtime, RuntimeInfo};

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<ModelRef>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    options: BTreeMap<String, String>,
}

/// One entry together with the choices offered now and the revision it can replace.
#[derive(Debug)]
pub struct RuntimeDefaults {
    /// The agent's models and options as of opening its settings.
    pub info: RuntimeInfo,
    revision: ConfigRevision,
    entry: Entry,
}

impl RuntimeDefaults {
    /// The saved model, even when it is no longer offered.
    pub fn model(&self) -> Option<&ModelRef> {
        self.entry.model.as_ref()
    }

    /// The saved option values, including ones the agent no longer lists.
    pub fn options(&self) -> &BTreeMap<String, String> {
        &self.entry.options
    }

    /// Replaces this entry only. Removing its last choice removes the entry.
    ///
    /// # Errors
    /// Fails on a concurrent edit, invalid choice or lost connection.
    pub async fn save(
        mut self,
        daemon: &Daemon,
        model: Option<ModelRef>,
        options: BTreeMap<String, String>,
    ) -> Result<Self, DaemonError> {
        let key = self.info.runtime().session_agent().to_owned();
        self.entry = Entry { model, options };
        let change = if self.entry.model.is_none() && self.entry.options.is_empty() {
            TableChange::Remove { key }
        } else {
            TableChange::Put {
                key,
                value: serde_json::json!(self.entry),
            }
        };
        self.revision = daemon
            .set_config_table(ConfigTable::RuntimeDefaults, self.revision, vec![change])
            .await?;
        Ok(self)
    }
}

impl Daemon {
    /// Reads the choices again because a first turn can have supplied new ones since setup.
    ///
    /// # Errors
    /// Fails when the runtime disappeared, its configuration is invalid or the read failed.
    pub async fn runtime_defaults(&self, runtime: Runtime) -> Result<RuntimeDefaults, DaemonError> {
        let unavailable = || {
            DaemonError::Refused(format!(
                "{} is no longer available. Go back to Runtimes to check its status.",
                runtime.name()
            ))
        };
        let info = self
            .list_runtimes()
            .await?
            .unwrap_or_default()
            .into_iter()
            .find(|info| info.runtime() == runtime && info.defaults && info.unavailable().is_none())
            .ok_or_else(unavailable)?;
        let table = self
            .config_table(ConfigTable::RuntimeDefaults)
            .await?
            .ok_or_else(unavailable)?;
        let entry = table.entries.into_iter()
            .find(|entry| entry.key == runtime.session_agent())
            .map(|entry| serde_json::from_value(entry.value))
            .transpose()
            .map_err(|_| {
                DaemonError::Refused(format!(
                    "Couldn't read {}'s saved defaults in config.toml. Fix or remove that section to edit them here.",
                    runtime.name()
                ))
            })?
            .unwrap_or_default();
        Ok(RuntimeDefaults {
            info,
            revision: table.revision,
            entry,
        })
    }
}
