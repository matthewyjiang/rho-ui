//! What a machine's daemon knows of its `rho mcp serve` (`rho/mcp/get`): the servers running there, the tokens their MCP clients
//! call with and the client that last used each, and the webhooks they
//! post to. It holds no secret: no token's, and of a webhook's URL only
//! its host.

use rho_protocol::{methods, McpGetParams};

/// What [`Daemon::mcp_serve`] reads, as rho-protocol has it.
pub use rho_protocol::{
    GrantAccess, GrantWorkspaces, McpGetResponse as McpServe, McpServeClient, McpServeDelivery,
    McpServeDeliveryResult, McpServeServer, McpServeToken, McpServeTokenMachine, McpServeTokenUse,
    McpServeTransport, McpServeWebhook,
};

use super::{Daemon, DaemonError};

impl Daemon {
    /// What the daemon knows of its machine's `rho mcp serve` now.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone.
    pub async fn mcp_serve(&self) -> Result<McpServe, DaemonError> {
        let params = McpGetParams::default();
        Ok(self.client.request::<methods::McpGet>(&params).await?)
    }
}
