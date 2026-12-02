//! Changes to one MCP server of the daemon's `config.toml` at a time, for
//! Settings → MCP & hooks: adding or editing it from a draft, turning it
//! on or off and removing it, through `rho/mcp/config/*`, and storing and
//! deleting the secrets it names, through `rho/mcp/secret/*`. Each change
//! reads the servers, then writes against what it read, so a hand edit in
//! between is refused rather than lost. An edit also refuses to write
//! over an entry that changed since its draft was read from it.
//!
//! `config.toml` is written first, then the secrets: a write the daemon
//! refuses leaves every stored value as it was. A value that then fails
//! to store is returned, and the server waits for that key, as a session
//! would say.

use rho_protocol::{
    methods, ConfigRevision, McpConfigSetParams, McpSecret, McpSecretDeleteParams, McpServerChange,
    McpServerEntry, SecretSource,
};
use serde_json::Value;

use super::{Daemon, DaemonError, Enablement};
use crate::mcp_draft::{stored_names, DraftProblem, McpServerDraft};

/// Why a change to an MCP server didn't land.
#[derive(Debug, thiserror::Error)]
pub enum McpEditError {
    /// The daemon predates writing MCP servers (`rho/mcp/config/*`).
    #[error("Rho there is too old to change MCP servers")]
    TooOld,
    /// The server isn't in `config.toml` any more, as a hand edit or
    /// another client left it.
    #[error("{0} isn't in config.toml any more")]
    Missing(String),
    /// A server added has the name of one `config.toml` has already.
    #[error("{0} is in config.toml already")]
    Taken(String),
    /// The server changed in `config.toml` since the draft was read from
    /// it, as a hand edit or another client left it.
    #[error(
        "{0} changed in config.toml since this was opened. Cancel, then edit it again to start \
         from what it holds now."
    )]
    Changed(String),
    /// The draft lacks something; the form says what first.
    #[error("the server lacks something: {0:?}")]
    Draft(Vec<DraftProblem>),
    /// The daemon refused it, or the connection is gone.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
}

/// A stored secret a change couldn't store or delete once `config.toml`
/// was written, and why.
#[derive(Debug)]
pub struct LeftSecret {
    /// The secret's name, as the server's entry lists it.
    pub name: String,
    /// Whether it was to be stored or deleted.
    pub step: SecretStep,
    /// Why it wasn't.
    pub error: DaemonError,
}

/// What a change did with a stored secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretStep {
    /// Stored the value typed for it: the server waits for it until it is.
    Store,
    /// Deleted it, as nothing reads it any more.
    Delete,
}

/// Whether a save adds a server or edits one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpSave {
    /// A new server, whose name `config.toml` must not have.
    Add,
    /// The server of its name, which `config.toml` must have.
    Edit,
}

impl Daemon {
    /// Turns server `identity` of `config.toml` on or off, keeping the
    /// rest of its entry and its secrets as they are.
    ///
    /// # Errors
    ///
    /// Fails if the daemon predates writing MCP servers, the server is
    /// gone, `config.toml` changed meanwhile ([`DaemonError::Conflict`]),
    /// the daemon refuses the entry, or the connection is gone.
    pub async fn set_mcp_server_enabled(
        &self,
        identity: &str,
        enablement: Enablement,
    ) -> Result<(), McpEditError> {
        let (revision, entry) = self.mcp_entry(identity).await?;
        let mut value = entry.value;
        if let Value::Object(fields) = &mut value {
            // rho starts a server unless its entry says otherwise, so on is
            // the entry without the key.
            match enablement {
                Enablement::Enabled => {
                    fields.remove("enabled");
                }
                Enablement::Disabled => {
                    fields.insert("enabled".to_owned(), Value::Bool(false));
                }
            }
        }
        let secrets = entry
            .secrets
            .into_iter()
            .map(|slot| McpSecret::new(slot, SecretSource::Keep))
            .collect();
        let change = McpServerChange::Put {
            identity: identity.to_owned(),
            value,
            secrets,
        };
        self.set_mcp_config(McpConfigSetParams::new(revision, vec![change]))
            .await?;
        Ok(())
    }

    /// Removes server `identity` from `config.toml`, then deletes each
    /// stored secret its entry named (`env_from_secret`,
    /// `headers_from_secret`), which nothing else reads. Returns those it
    /// couldn't delete.
    ///
    /// # Errors
    ///
    /// As [`Self::set_mcp_server_enabled`]. Once the server is removed, a
    /// secret that couldn't be deleted is returned, not an error.
    pub async fn remove_mcp_server(&self, identity: &str) -> Result<Vec<LeftSecret>, McpEditError> {
        let (revision, entry) = self.mcp_entry(identity).await?;
        let change = McpServerChange::Remove {
            identity: identity.to_owned(),
        };
        self.set_mcp_config(McpConfigSetParams::new(revision, vec![change]))
            .await?;
        let mut left = Vec::new();
        for name in stored_names(&entry.value) {
            if let Err(error) = self.delete_mcp_secret(identity, &name).await {
                left.push(LeftSecret {
                    name,
                    step: SecretStep::Delete,
                    error,
                });
            }
        }
        Ok(left)
    }

    /// Writes `draft` to `config.toml` as a new server or over the one of
    /// its name, then stores the values typed for it and deletes the
    /// stored secrets it no longer reads. Returns those it couldn't.
    ///
    /// # Errors
    ///
    /// As [`Self::set_mcp_server_enabled`]; also fails if a server added
    /// has a name `config.toml` has already, or the daemon refuses the
    /// entry, with why. Once `config.toml` is written, a secret that
    /// couldn't be stored or deleted is returned, not an error.
    pub async fn save_mcp_server(
        &self,
        draft: &McpServerDraft,
        save: McpSave,
    ) -> Result<Vec<LeftSecret>, McpEditError> {
        let identity = draft.identity.trim();
        let read = self.mcp_config().await?.ok_or(McpEditError::TooOld)?;
        let before = read.servers.iter().find(|entry| entry.identity == identity);
        match (save, before) {
            (McpSave::Add, Some(_)) => return Err(McpEditError::Taken(identity.to_owned())),
            (McpSave::Edit, None) => return Err(McpEditError::Missing(identity.to_owned())),
            (McpSave::Edit, before) if before != draft.origin() => {
                return Err(McpEditError::Changed(identity.to_owned()));
            }
            _ => {}
        }
        let write = draft.write().map_err(McpEditError::Draft)?;
        let change = McpServerChange::Put {
            identity: identity.to_owned(),
            value: write.value,
            secrets: write.secrets,
        };
        self.set_mcp_config(McpConfigSetParams::new(read.revision, vec![change]))
            .await?;
        let mut left = Vec::new();
        for (name, value) in write.store {
            if let Err(error) = self.set_mcp_secret(identity, &name, &value).await {
                left.push(LeftSecret {
                    name,
                    step: SecretStep::Store,
                    error,
                });
            }
        }
        for name in write.delete {
            if let Err(error) = self.delete_mcp_secret(identity, &name).await {
                left.push(LeftSecret {
                    name,
                    step: SecretStep::Delete,
                    error,
                });
            }
        }
        Ok(left)
    }

    /// Deletes the stored secret `name` of MCP server `server`; says
    /// whether one was stored.
    ///
    /// # Errors
    ///
    /// Fails if the daemon can't reach its credential store, predates
    /// stored secrets (`MethodNotFound`), or the connection is gone.
    async fn delete_mcp_secret(&self, server: &str, name: &str) -> Result<bool, DaemonError> {
        let params = McpSecretDeleteParams::new(server, name);
        let answer = self
            .client
            .request::<methods::McpSecretDelete>(&params)
            .await?;
        Ok(answer.deleted)
    }

    /// The servers' revision, and server `identity`'s entry.
    async fn mcp_entry(
        &self,
        identity: &str,
    ) -> Result<(ConfigRevision, McpServerEntry), McpEditError> {
        let read = self.mcp_config().await?.ok_or(McpEditError::TooOld)?;
        let entry = read
            .servers
            .into_iter()
            .find(|entry| entry.identity == identity)
            .ok_or_else(|| McpEditError::Missing(identity.to_owned()))?;
        Ok((read.revision, entry))
    }
}
