//! The parts of rho's configuration no setting edits, read and written
//! whole entries at a time for settings sync: provider profiles, model
//! aliases and favorites (`rho/config/table/*`), and the user's hooks file
//! (`rho/hooks/file/*`). Each has its own revision, which a write sends
//! back; a stale one is refused as [`DaemonError::Conflict`].

use rho_protocol::{
    methods, ConfigRevision, ConfigTable, ConfigTableGetParams, ConfigTableSetParams, ErrorCode,
    HooksFileGetParams, HooksFileSetParams, TableChange, TableEntry,
};
use serde_json::{Map, Value};

use super::{Daemon, DaemonError};

/// One table as [`Daemon::config_table`] read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableRead {
    /// The table's own revision, which a write sends back.
    pub revision: ConfigRevision,
    /// Provider profiles and aliases by key; favorites in the file's order.
    pub entries: Vec<TableEntry>,
}

/// An edit of one provider's entry of the `providers` table, which can be
/// undone ([`Daemon::undo_provider_change`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderChange {
    provider: String,
    /// The table's, as the edit was planned.
    revision: ConfigRevision,
    /// The entry before it, if there was one.
    before: Option<Value>,
    after: Value,
}

impl ProviderChange {
    /// Whether it adds the entry.
    pub fn is_new(&self) -> bool {
        self.before.is_none()
    }
}

/// The user's hooks file as [`Daemon::hooks_file`] read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HooksFileRead {
    /// The file's revision, which a write sends back.
    pub revision: ConfigRevision,
    /// Its whole text; `None` when there is no file.
    pub text: Option<String>,
}

impl Daemon {
    /// `table`'s entries and revision. `None` from a daemon older than
    /// tables.
    ///
    /// # Errors
    ///
    /// Fails if the daemon can't read `config.toml`, or the connection is
    /// gone.
    pub async fn config_table(&self, table: ConfigTable) -> Result<Option<TableRead>, DaemonError> {
        let params = ConfigTableGetParams::new(table);
        match self
            .client
            .request::<methods::ConfigTableGet>(&params)
            .await
        {
            Ok(read) => Ok(Some(TableRead {
                revision: read.revision,
                entries: read.entries,
            })),
            Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Writes `changes` to `table`, all of them or none, against
    /// `revision`, and returns the new revision for the next edit.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Conflict`] if the table changed since `revision`.
    /// Also fails if the daemon refuses an entry, or the file wouldn't load
    /// with it. Nothing was written then.
    pub async fn set_config_table(
        &self,
        table: ConfigTable,
        revision: ConfigRevision,
        changes: Vec<TableChange>,
    ) -> Result<ConfigRevision, DaemonError> {
        let params = ConfigTableSetParams::new(table, revision, changes);
        let written = self
            .client
            .request::<methods::ConfigTableSet>(&params)
            .await?;
        Ok(written.revision)
    }

    /// Sets rho `provider`'s address, `base_url`, in its entry of the
    /// `providers` table, as a host logged in through its address needs
    /// before its models list. The entry's other fields stay.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses the address, or can't read or write
    /// `config.toml`, or the connection is gone.
    pub async fn set_provider_endpoint(
        &self,
        provider: &str,
        base_url: &str,
    ) -> Result<(), DaemonError> {
        let edit = |entry: &mut Map<String, Value>| {
            entry.insert("base_url".to_owned(), base_url.into());
        };
        match self.plan_provider_change(provider, edit).await? {
            Some(change) => self.make_provider_change(&change).await,
            None => Ok(()),
        }
    }

    /// What `edit` makes of rho `provider`'s entry of the `providers` table,
    /// or of an empty one if it has none, for [`Self::make_provider_change`].
    /// `None` if the entry is so already.
    ///
    /// # Errors
    ///
    /// Fails if the daemon can't read `config.toml` or is too old for its
    /// tables, or the connection is gone.
    pub(super) async fn plan_provider_change(
        &self,
        provider: &str,
        edit: impl FnOnce(&mut Map<String, Value>),
    ) -> Result<Option<ProviderChange>, DaemonError> {
        let (revision, before) = self.provider_entry(provider).await?;
        let mut after = match &before {
            Some(Value::Object(fields)) => fields.clone(),
            _ => Map::new(),
        };
        edit(&mut after);
        let after = Value::Object(after);
        Ok((before.as_ref() != Some(&after)).then(|| ProviderChange {
            provider: provider.to_owned(),
            revision,
            before,
            after,
        }))
    }

    /// Writes `change`.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Conflict`] if the table changed since it was planned.
    /// Also fails if the daemon refuses the entry, or the connection is
    /// gone, when it may have been written.
    pub async fn make_provider_change(&self, change: &ProviderChange) -> Result<(), DaemonError> {
        let put = TableChange::Put {
            key: change.provider.clone(),
            value: change.after.clone(),
        };
        self.set_config_table(ConfigTable::Providers, change.revision.clone(), vec![put])
            .await
            .map(|_| ())
    }

    /// Puts back the entry `change` replaced, or removes one it added,
    /// unless the entry is no longer as `change` left it, as after someone
    /// else's edit, or `change` was never written.
    ///
    /// # Errors
    ///
    /// Fails if the daemon can't read or write `config.toml`, or the
    /// connection is gone.
    pub async fn undo_provider_change(&self, change: &ProviderChange) -> Result<(), DaemonError> {
        loop {
            let (revision, now) = self.provider_entry(&change.provider).await?;
            if now.as_ref() != Some(&change.after) {
                return Ok(());
            }
            let key = change.provider.clone();
            let back = match change.before.clone() {
                Some(value) => TableChange::Put { key, value },
                None => TableChange::Remove { key },
            };
            let written = self
                .set_config_table(ConfigTable::Providers, revision, vec![back])
                .await;
            match written {
                // Another entry changed, perhaps: read this one again.
                Err(DaemonError::Conflict(_)) => {}
                written => return written.map(|_| ()),
            }
        }
    }

    /// Rho `provider`'s entry of the `providers` table, if it has one, and
    /// the table's revision.
    pub(super) async fn provider_entry(
        &self,
        provider: &str,
    ) -> Result<(ConfigRevision, Option<Value>), DaemonError> {
        let Some(read) = self.config_table(ConfigTable::Providers).await? else {
            return Err(DaemonError::Refused(
                "The machine's Rho is too old to set a provider up. Update it.".to_owned(),
            ));
        };
        let entry = read.entries.into_iter().find(|entry| entry.key == provider);
        Ok((read.revision, entry.map(|entry| entry.value)))
    }

    /// The user's hooks file. `None` from a daemon older than reading it.
    ///
    /// # Errors
    ///
    /// Fails if the daemon can't read the file, or the connection is gone.
    pub async fn hooks_file(&self) -> Result<Option<HooksFileRead>, DaemonError> {
        let params = HooksFileGetParams::new();
        match self.client.request::<methods::HooksFileGet>(&params).await {
            Ok(read) => Ok(Some(HooksFileRead {
                revision: read.revision,
                text: read.text,
            })),
            Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Replaces the user's hooks file with `text`, or deletes it when
    /// `None`, against `revision`.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Conflict`] if the file changed since `revision`. Also
    /// fails if the text doesn't load, as when a hook names a program by a
    /// path the machine lacks. Nothing was written then.
    pub async fn set_hooks_file(
        &self,
        revision: ConfigRevision,
        text: Option<String>,
    ) -> Result<(), DaemonError> {
        let params = HooksFileSetParams::new(revision, text);
        self.client
            .request::<methods::HooksFileSet>(&params)
            .await?;
        Ok(())
    }
}
