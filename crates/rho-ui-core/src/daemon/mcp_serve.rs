//! What a machine's daemon knows of its `rho mcp serve` (`rho/mcp/get`,
//! rho 3.18 on): the servers running there, the tokens their MCP clients
//! call with and the client that last used each, and the webhooks they
//! post to. It holds no secret: no token's, and of a webhook's URL only
//! its host.

use rho_protocol::{methods, DaemonFeature, McpGetParams};

/// What [`Daemon::mcp_serve`] reads, as rho-protocol has it.
pub use rho_protocol::{
    GrantAccess, GrantWorkspaces, McpGetResponse as McpServe, McpServeClient, McpServeDelivery,
    McpServeDeliveryResult, McpServeServer, McpServeToken, McpServeTokenMachine, McpServeTokenUse,
    McpServeTransport, McpServeWebhook,
};

use super::{Daemon, DaemonError, DaemonInfo};

impl DaemonInfo {
    /// Whether the daemon says what its machine's `rho mcp serve` is doing
    /// ([`Daemon::mcp_serve`]).
    pub fn reports_mcp_serve(&self) -> bool {
        self.features.contains(&DaemonFeature::McpStatus)
    }
}

impl Daemon {
    /// What the daemon knows of its machine's `rho mcp serve` now; `None`
    /// from a daemon from before it says ([`DaemonInfo::reports_mcp_serve`]),
    /// which has nothing to say.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone.
    pub async fn mcp_serve(&self) -> Result<Option<McpServe>, DaemonError> {
        if !self.info.reports_mcp_serve() {
            return Ok(None);
        }
        let read = self
            .client
            .request::<methods::McpGet>(&McpGetParams::default())
            .await?;
        Ok(Some(read))
    }
}
