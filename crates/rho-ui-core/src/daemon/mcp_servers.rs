//! Changes to one MCP server of the daemon's `config.toml` at a time, for
//! Settings → MCP & hooks: adding or editing it from a draft, turning it
//! on or off and removing it, through `rho/mcp/config/*`, and storing and
//! deleting the secrets it names, through `rho/mcp/secret/*`. Each change
//! reads the servers, then writes against what it read, so a hand edit in
//! between is refused rather than lost. An edit also refuses to write
//! over an entry that changed since its draft was read from it.
//!
//! A server reads a stored secret by its name, wherever its entry points.
//! So a save that changes the entry deletes the values it replaces before
//! it writes `config.toml`, and stores the new ones after: cut off anywhere,
//! the server waits for its key, and none reaches an address it wasn't
//! typed for.

use std::fmt::Write as _;

use rho_protocol::{
    methods, ConfigRevision, McpConfigSetParams, McpSecret, McpSecretDeleteParams, McpServerChange,
    McpServerEntry, SecretSource,
};
use serde_json::Value;

use super::{Daemon, DaemonError, Enablement};
use crate::{
    mcp_draft::{same, stored_names, DraftProblem, McpServerDraft},
    Became,
};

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
    #[error("{0} changed in config.toml since this opened")]
    Changed(String),
    /// The draft lacks something; the form says what first.
    #[error("the server lacks something: {0:?}")]
    Draft(Vec<DraftProblem>),
    /// The daemon refused it, or the connection is gone.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
    /// As [`Self::Daemon`], once a save deleted stored values it replaces.
    #[error("{}", cleared_words(gone, unsure.as_ref(), error))]
    Cleared {
        /// The secrets of the server that hold no value now.
        gone: Vec<String>,
        /// The one that may hold none: the connection went before the daemon
        /// said whether it deleted it.
        unsure: Option<String>,
        /// Why it went no further.
        error: DaemonError,
    },
    /// The connection went before the daemon said whether it wrote the
    /// entry; [`McpServerDraft::became`] tells.
    #[error("{error}")]
    Unanswered {
        /// The secrets of the server that hold no value now.
        gone: Vec<String>,
        /// How the connection went.
        error: DaemonError,
    },
}

impl McpServerDraft {
    /// Whether a save of it may write over `there`, the entry of its name: a
    /// new one's name is free, and an edited one is as it was read.
    fn may_replace(&self, there: Option<&McpServerEntry>) -> Result<(), McpEditError> {
        let name = self.identity.trim().to_owned();
        match (self.origin(), there) {
            (None, Some(_)) => Err(McpEditError::Taken(name)),
            (Some(_), None) => Err(McpEditError::Missing(name)),
            (Some(origin), Some(there)) if !same(origin, there) => Err(McpEditError::Changed(name)),
            _ => Ok(()),
        }
    }

    /// What became of a save of it whose answer was lost, as `config.toml`
    /// has the servers `now`. Once its entry landed: the stored secrets it
    /// still has to store, then those to delete, as rho wasn't asked yet.
    pub fn became(
        &self,
        now: &[McpServerEntry],
    ) -> Became<(Vec<String>, Vec<String>), McpEditError> {
        let identity = self.identity.trim();
        let there = now.iter().find(|entry| entry.identity == identity);
        match (self.write(), there) {
            (Ok(write), Some(there)) if same(&write.entry(identity), there) => {
                let store = write.store.into_iter().map(|(name, _)| name);
                Became::Landed((store.collect(), write.delete))
            }
            _ => match self.may_replace(there) {
                Ok(()) => Became::Untouched,
                Err(why) => Became::Conflict(why),
            },
        }
    }
}

/// A save that `error` stopped, with the stored values that are `gone` or,
/// as nobody is sure, may be.
fn stopped(gone: Vec<String>, unsure: Option<String>, error: DaemonError) -> McpEditError {
    if gone.is_empty() && unsure.is_none() {
        return error.into();
    }
    McpEditError::Cleared {
        gone,
        unsure,
        error,
    }
}

/// Why a save stopped, then which stored values that leaves gone.
fn cleared_words(gone: &[String], unsure: Option<&String>, error: &DaemonError) -> String {
    let error = error.to_string();
    let mut said = error.trim_end_matches('.').to_owned();
    if !gone.is_empty() {
        let _ = write!(said, ". No value is stored for {} now", gone.join(", "));
    }
    if let Some(name) = unsure {
        let _ = write!(said, ". The value stored for {name} may be deleted");
    }
    said.push('.');
    said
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
    /// Stored the value typed for it.
    Store {
        /// Whether the one before was deleted first: then none is stored,
        /// unless only the answer was lost.
        cleared: bool,
    },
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
    /// stored secrets it no longer reads. Returns those it couldn't. When
    /// that changes the entry, the values it replaces are deleted first.
    /// An entry that a save cut off left is gone on from as an edit
    /// ([`McpServerDraft::landed`]).
    ///
    /// # Errors
    ///
    /// As [`Self::set_mcp_server_enabled`]; also fails if a server added
    /// has a name `config.toml` has already, or the daemon refuses the
    /// entry, with why. [`McpEditError::Cleared`] and
    /// [`McpEditError::Unanswered`] say which stored values are gone by then.
    /// Once `config.toml` is written, a secret that couldn't be stored or
    /// deleted is returned, not an error.
    pub async fn save_mcp_server(
        &self,
        draft: &McpServerDraft,
        save: McpSave,
    ) -> Result<Vec<LeftSecret>, McpEditError> {
        let identity = draft.identity.trim();
        let read = self.mcp_config().await?.ok_or(McpEditError::TooOld)?;
        let before = read.servers.iter().find(|entry| entry.identity == identity);
        let write = draft.write().map_err(McpEditError::Draft)?;
        let stays = before.is_some_and(|entry| same(entry, &write.entry(identity)));
        // An add is refused even over the same entry: its keys are someone
        // else's.
        if save == McpSave::Add || !stays {
            draft.may_replace(before)?;
        }
        let named = before.map_or_default(|entry| stored_names(&entry.value));
        let mut gone = Vec::new();
        if !stays {
            let store = write.store.iter().map(|(name, _)| name);
            // One named again has an old value too, even with none typed.
            let again = draft.dropped.iter();
            for name in store.chain(again.filter(|it| !write.delete.contains(it))) {
                let deleted = self.delete_mcp_secret(identity, name).await;
                // A value the entry didn't read isn't missed.
                let read = named.contains(name).then(|| name.clone());
                if let Err(error) = deleted {
                    let unsure = read.filter(|_| error.lost_answer());
                    return Err(stopped(gone, unsure, error));
                }
                gone.extend(read);
            }
        }
        let change = McpServerChange::Put {
            identity: identity.to_owned(),
            value: write.value,
            secrets: write.secrets,
        };
        self.set_mcp_config(McpConfigSetParams::new(read.revision, vec![change]))
            .await
            .map_err(|error| {
                if !error.lost_answer() {
                    return stopped(gone, None, error);
                }
                if !stays {
                    // It may be there, and then lacks every one.
                    gone = write.store.iter().map(|(name, _)| name.clone()).collect();
                }
                McpEditError::Unanswered { gone, error }
            })?;
        let mut left = Vec::new();
        for (name, value) in write.store {
            if let Err(error) = self.set_mcp_secret(identity, &name, &value).await {
                left.push(LeftSecret {
                    name,
                    step: SecretStep::Store { cleared: !stays },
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
