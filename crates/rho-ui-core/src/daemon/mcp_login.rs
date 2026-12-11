//! Signing an MCP server in with OAuth (`rho/mcp/login`), as a person
//! asks: the daemon runs the flow and stores the tokens, and the browser
//! comes back to a listener on this machine, where rho-ui opens the page
//! ([`crate::RedirectListener`]), whose redirect rho-ui hands the daemon
//! (`rho/mcp/login/complete`). So a daemon on another machine signs a
//! server in as one here does. Its prompt and end arrive as a provider
//! login's do, [`super::DaemonEvent::LoginPrompt`] and
//! [`super::DaemonEvent::LoginFinished`], and [`Daemon::cancel_login`]
//! stops it.

use rho_protocol::{
    methods, ClientEnvironment, ErrorCode, LoginId, McpLoginCompleteParams, McpLoginParams,
};

use super::{Daemon, DaemonError};

/// Why a sign-in didn't start.
#[derive(Debug, thiserror::Error)]
pub enum McpLoginError {
    /// The daemon predates signing a server in (`rho/mcp/login`).
    #[error("Rho on that machine is too old to sign a server in. Update it there.")]
    TooOld,
    /// No port on this machine could take the browser's return.
    #[cfg(not(target_family = "wasm"))]
    #[error("could not listen for the browser's return on this machine: {0}")]
    Listen(#[source] std::io::Error),
    /// The daemon refused it, as for a server that doesn't sign in or one
    /// whose sign-in is under way, or the connection is gone.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
}

/// A sign-in under way: its ID, and the listener its browser comes back
/// to, whose redirects go to [`Daemon::complete_mcp_login`]. In a browser,
/// where rho-ui can't listen, the daemon listens on its own machine, so the
/// sign-in finishes only in a browser there.
#[derive(Debug)]
pub struct McpLogin {
    /// What its prompt, its end, and a cancel name it by.
    pub login: LoginId,
    /// Where its browser comes back to.
    #[cfg(not(target_family = "wasm"))]
    pub redirects: crate::RedirectListener,
}

impl Daemon {
    /// Starts server `identity`'s sign-in.
    ///
    /// # Errors
    ///
    /// Fails if no loopback port is free, the daemon predates sign-ins,
    /// refuses this one, or the connection is gone.
    pub async fn mcp_login(&self, identity: &str) -> Result<McpLogin, McpLoginError> {
        let params = McpLoginParams::new(identity, ClientEnvironment::clone(&self.environment));
        #[cfg(not(target_family = "wasm"))]
        let redirects = crate::RedirectListener::bind().map_err(McpLoginError::Listen)?;
        #[cfg(not(target_family = "wasm"))]
        let params = params.with_redirect_uri(redirects.redirect_uri());
        match self.client.request::<methods::McpLogin>(&params).await {
            Ok(started) => Ok(McpLogin {
                login: started.login,
                #[cfg(not(target_family = "wasm"))]
                redirects,
            }),
            Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => {
                Err(McpLoginError::TooOld)
            }
            Err(error) => Err(DaemonError::from(error).into()),
        }
    }

    /// Hands login `login` the URL its browser came back to.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses the redirect, as one with another
    /// `state`, after which the login still waits; or the login ended, or
    /// the connection is gone.
    pub async fn complete_mcp_login(
        &self,
        login: &LoginId,
        callback_url: &str,
    ) -> Result<(), DaemonError> {
        let params = McpLoginCompleteParams::new(login.clone(), callback_url);
        self.client
            .request::<methods::McpLoginComplete>(&params)
            .await?;
        Ok(())
    }
}
