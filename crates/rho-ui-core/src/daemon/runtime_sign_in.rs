//! Whether Claude Code or Antigravity is signed in on the daemon's machine
//! (`rho/runtime/sign_in_status`), and signing it in from here
//! (`rho/runtime/login`). The daemon runs the agent's own sign-in, which
//! gives a link to open in any browser and takes the code its page ends
//! with ([`Daemon::send_login_code`]). What the user must do, and how it
//! ended, arrive as a provider login's do,
//! [`super::DaemonEvent::LoginPrompt`] and
//! [`super::DaemonEvent::LoginFinished`], and [`Daemon::cancel_login`]
//! stops it. An agent that asks for the code again, as after an incomplete
//! one, sends another prompt.

use rho_protocol::{
    methods, ClientEnvironment, DaemonFeature, LoginId, RuntimeLoginCodeParams, RuntimeLoginParams,
    RuntimeLogoutOutcome, RuntimeLogoutParams, RuntimeSignInStatusParams,
    RuntimeSignInStatusResponse,
};

use super::{Daemon, DaemonError, DaemonInfo};
use crate::Runtime;

impl DaemonInfo {
    /// Whether it tells if `runtime`'s agent is signed in, and signs it in
    /// (`runtime_sign_in`).
    pub fn signs_in(&self, runtime: Runtime) -> bool {
        matches!(runtime, Runtime::ClaudeCode | Runtime::Antigravity)
            && self.features.contains(&DaemonFeature::RuntimeSignIn)
    }
}

impl Daemon {
    /// Asks whether `runtime`'s agent is signed in for a session opened
    /// from here, which takes a few seconds, and what signs it in by hand.
    /// Asking about Claude Code changes nothing. Antigravity's check may
    /// renew its sign-in, so ask only once the user has chosen it.
    ///
    /// # Errors
    ///
    /// Fails if the daemon doesn't [`DaemonInfo::signs_in`] it, or the
    /// connection is gone. A check that can't tell is no error.
    pub async fn sign_in_status(
        &self,
        runtime: Runtime,
    ) -> Result<RuntimeSignInStatusResponse, DaemonError> {
        let params = RuntimeSignInStatusParams::new(
            runtime.to_wire(),
            ClientEnvironment::clone(&self.environment),
        );
        let status = self
            .client
            .request::<methods::RuntimeSignInStatus>(&params)
            .await?;
        Ok(status)
    }

    /// Signs out only the account the person confirmed, in the session's environment.
    ///
    /// # Errors
    /// A refusal or lost reply is not evidence of sign-out. Never resend automatically.
    pub async fn logout_runtime(
        &self,
        runtime: Runtime,
        expected_account: String,
    ) -> Result<RuntimeLogoutOutcome, DaemonError> {
        let params = RuntimeLogoutParams::new(
            runtime.to_wire(),
            ClientEnvironment::clone(&self.environment),
            expected_account,
        );
        let response = self
            .client
            .request::<methods::RuntimeLogout>(&params)
            .await?;
        Ok(response.outcome)
    }

    /// Starts signing `runtime`'s agent in.
    ///
    /// # Errors
    ///
    /// Fails with [`DaemonError::LoginBusy`] while one is under way, from
    /// any client, and if the daemon can't start it, or the connection is
    /// gone.
    pub async fn login_to_runtime(&self, runtime: Runtime) -> Result<LoginId, DaemonError> {
        let params = RuntimeLoginParams::new(
            runtime.to_wire(),
            ClientEnvironment::clone(&self.environment),
        );
        let started = self
            .client
            .request::<methods::RuntimeLogin>(&params)
            .await?;
        Ok(started.login)
    }

    /// Hands login `login`'s agent the `code` its page gave. What it makes
    /// of it follows as an event.
    ///
    /// # Errors
    ///
    /// Fails if `code` is blank or not one line, the login no longer waits
    /// for one, or the connection is gone.
    pub async fn send_login_code(&self, login: &LoginId, code: &str) -> Result<(), DaemonError> {
        let params = RuntimeLoginCodeParams::new(login.clone(), code);
        self.client
            .request::<methods::RuntimeLoginCode>(&params)
            .await?;
        Ok(())
    }
}
