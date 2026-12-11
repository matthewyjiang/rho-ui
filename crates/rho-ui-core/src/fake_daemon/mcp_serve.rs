//! The fake daemon's `rho/mcp/get`: what it says of its machine's `rho mcp
//! serve`, as a test sets it ([`FakeDaemon::report_mcp_serve`]). Until a
//! test does, it is a daemon from before the method: it names no
//! `mcp_status`, and answers `MethodNotFound`.

use rho_protocol::{McpGetParams, McpGetResponse, McpStatusService, RpcError};

use super::{service::Fake, FakeDaemon};

#[expect(
    clippy::unused_async_trait_impl,
    reason = "the trait's method returns a future; the state answers at once"
)]
impl McpStatusService for Fake {
    async fn get(&self, _: McpGetParams) -> Result<McpGetResponse, RpcError> {
        self.lock().mcp_serve.clone().ok_or_else(|| {
            RpcError::new(
                rho_protocol::ErrorCode::MethodNotFound,
                format!("unknown method {}", rho_protocol::MCP_GET),
            )
        })
    }
}

impl FakeDaemon {
    /// Says `status` of this machine's `rho mcp serve` from now on, and
    /// names `mcp_status` to the connections that say hello next.
    pub fn report_mcp_serve(&self, status: McpGetResponse) {
        self.service.lock().mcp_serve = Some(status);
    }
}

/// A webhook's delivery at `at`, Unix seconds, of session `session`'s
/// news, which its receiver took.
pub fn delivered_at(at: u64, session: &str) -> rho_protocol::McpServeDelivery {
    rho_protocol::McpServeDelivery::new(
        at,
        rho_protocol::SessionId::new(session),
        rho_protocol::McpServeDeliveryResult::delivered(200),
    )
}
