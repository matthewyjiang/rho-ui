//! Testing an MCP server through `rho/mcp/probe`, for Settings' Test
//! connection: rho starts it as a session would, in this client's
//! environment, lists its tools and stops it, storing nothing. A server
//! not saved yet is sent as its draft, with the values typed for it.

use rho_protocol::{
    methods, ClientEnvironment, ErrorCode, McpProbeOutcome, McpProbeParams, McpProbeServer,
};

use super::{Daemon, DaemonError};
use crate::mcp_draft::{DraftProblem, DraftSource, McpServerDraft};

/// Why a test didn't run.
#[derive(Debug, thiserror::Error)]
pub enum McpProbeError {
    /// The daemon predates testing a server (`rho/mcp/probe`).
    #[error("Rho there is too old to test a server")]
    TooOld,
    /// The draft lacks something it needs to start; the form says what.
    #[error("the server lacks something: {0:?}")]
    Draft(Vec<DraftProblem>),
    /// The draft would use stored keys its original entry never named.
    #[error("enter a value for each unexpected stored key")]
    StoredKeys(Vec<String>),
    /// The daemon refused it, or the connection is gone.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
}

impl Daemon {
    /// Starts `draft` as it would be saved, and says how that went. A new
    /// server's name that another server has now, as `config.toml` is read
    /// again for it, isn't sent, so the test reads only the values typed,
    /// not that server's stored ones.
    ///
    /// # Errors
    ///
    /// Fails if the draft lacks what it needs to start, the daemon predates
    /// the test, or the connection is gone.
    pub async fn probe_mcp_draft(
        &self,
        draft: &McpServerDraft,
    ) -> Result<McpProbeOutcome, McpProbeError> {
        let taken: Vec<String> = match draft.origin() {
            Some(_) => Vec::new(),
            None => self
                .mcp_config()
                .await?
                .ok_or(McpProbeError::TooOld)?
                .servers
                .into_iter()
                .map(|it| it.identity)
                .collect(),
        };
        let probe = draft
            .probe(|name| taken.iter().any(|it| it == name))
            .map_err(McpProbeError::Draft)?;
        if let Some(server) = &probe.identity {
            let blank = draft
                .new_keys()
                .filter(|value| matches!(value.source, DraftSource::Secret(None)))
                .map(|value| value.name.trim().to_owned())
                .collect();
            let stored = self.stored_mcp_keys(server, blank).await?;
            if !stored.is_empty() {
                return Err(McpProbeError::StoredKeys(stored));
            }
        }
        self.probe_mcp(McpProbeServer::Draft(probe)).await
    }

    /// Starts server `identity` of `config.toml` as saved, with its stored
    /// secrets, and says how that went.
    ///
    /// # Errors
    ///
    /// Fails if the daemon predates the test, has no server `identity`, or
    /// the connection is gone.
    pub async fn probe_mcp_server(&self, identity: &str) -> Result<McpProbeOutcome, McpProbeError> {
        let server = McpProbeServer::Saved {
            identity: identity.to_owned(),
        };
        self.probe_mcp(server).await
    }

    async fn probe_mcp(&self, server: McpProbeServer) -> Result<McpProbeOutcome, McpProbeError> {
        let params = McpProbeParams::new(server, ClientEnvironment::clone(&self.environment));
        match self.client.request::<methods::McpProbe>(&params).await {
            Ok(answer) => Ok(answer.outcome),
            Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => {
                Err(McpProbeError::TooOld)
            }
            Err(error) => Err(DaemonError::from(error).into()),
        }
    }
}
