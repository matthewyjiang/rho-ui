//! Changes to one MCP server of the daemon's `config.toml` at a time, for
//! Settings → MCP & hooks: turning it on or off and removing it, through
//! `rho/mcp/config/*`, and deleting the stored secrets it named, through
//! `rho/mcp/secret/delete`. Each change reads the servers, then writes
//! against what it read, so a hand edit in between is refused rather than
//! lost.

use rho_protocol::{
    methods, ConfigRevision, McpConfigSetParams, McpSecret, McpSecretDeleteParams, McpServerChange,
    McpServerEntry, SecretSource,
};
use serde_json::Value;

use super::{Daemon, DaemonError, Enablement};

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
    /// The daemon refused it, or the connection is gone.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
}

/// A stored secret that removing its server couldn't delete, and why.
#[derive(Debug)]
pub struct LeftSecret {
    /// The secret's name, as the server's entry listed it.
    pub name: String,
    /// Why it couldn't be deleted.
    pub error: DaemonError,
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
        for name in stored_secrets(&entry.value) {
            if let Err(error) = self.delete_mcp_secret(identity, &name).await {
                left.push(LeftSecret { name, error });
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

/// The names of the stored secrets an entry reads.
fn stored_secrets(value: &Value) -> Vec<String> {
    ["env_from_secret", "headers_from_secret"]
        .iter()
        .filter_map(|key| value.get(key)?.as_array())
        .flatten()
        .filter_map(|name| name.as_str().map(str::to_owned))
        .collect()
}
