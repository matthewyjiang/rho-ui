//! Signing an MCP server in with OAuth (`rho/mcp/login`), as a person
//! asks: the daemon runs the flow and stores the tokens, and the browser
//! comes back to a listener on this machine, where rho-ui opens the page
//! ([`crate::RedirectListener`]), whose redirect rho-ui hands the daemon
//! (`rho/mcp/login/complete`). So a daemon on another machine signs a
//! server in as one here does. Its prompt and end arrive as a provider
//! login's do, [`super::DaemonEvent::LoginPrompt`] and
//! [`super::DaemonEvent::LoginFinished`], and [`Daemon::cancel_login`]
//! stops it.
//!
//! A page can't listen, so it names an address `rho-ui serve` may answer
//! ([`McpReturn::Address`]) and hands over what comes back to it itself.

use rho_protocol::{
    methods, ClientEnvironment, ErrorCode, LoginId, McpLoginCompleteParams, McpLoginParams,
};

use super::{Daemon, DaemonError};

/// The path a sign-in's browser comes back to, the only one rho takes.
pub const MCP_CALLBACK_PATH: &str = "/oauth/callback";

/// Where a sign-in's browser comes back to.
#[derive(Clone, Debug)]
pub enum McpReturn {
    /// A listener on this machine, whose redirects [`McpLogin`] gives.
    #[cfg(not(target_family = "wasm"))]
    Listener,
    /// `http://127.0.0.1:PORT/oauth/callback`, which whoever asks watches.
    Address(String),
}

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
/// to, whose redirects go to [`Daemon::complete_mcp_login`].
#[derive(Debug)]
pub struct McpLogin {
    /// What its prompt, its end, and a cancel name it by.
    pub login: LoginId,
    /// What listens for its browser, for [`McpReturn::Listener`].
    #[cfg(not(target_family = "wasm"))]
    pub redirects: Option<crate::RedirectListener>,
}

impl Daemon {
    /// Starts server `identity`'s sign-in, whose browser comes back to `back`.
    ///
    /// # Errors
    ///
    /// Fails if no loopback port is free, the daemon predates sign-ins,
    /// refuses this one, or the connection is gone.
    pub async fn mcp_login(
        &self,
        identity: &str,
        back: McpReturn,
    ) -> Result<McpLogin, McpLoginError> {
        let params = McpLoginParams::new(identity, ClientEnvironment::clone(&self.environment));
        #[cfg(not(target_family = "wasm"))]
        let mut redirects = None;
        #[cfg_attr(
            target_family = "wasm",
            expect(
                clippy::infallible_destructuring_match,
                reason = "a page has one way back, the desktop two"
            )
        )]
        let address = match back {
            #[cfg(not(target_family = "wasm"))]
            McpReturn::Listener => {
                let listener = crate::RedirectListener::bind().map_err(McpLoginError::Listen)?;
                let address = listener.redirect_uri().to_owned();
                redirects = Some(listener);
                address
            }
            McpReturn::Address(address) => address,
        };
        let params = params.with_redirect_uri(address);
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
