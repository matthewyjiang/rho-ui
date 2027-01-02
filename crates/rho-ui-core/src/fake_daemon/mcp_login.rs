//! The fake daemon's MCP sign-ins (`rho/mcp/login`). A server signs in
//! with OAuth when its saved `url` is [`MCP_SIGN_IN_URL`], or when it is
//! [`MCP_GITHUB`] of [`McpStartup::NeedsLogin`]'s sessions or
//! [`McpConfigSeed::SignIn`]'s config. Its prompt names
//! [`MCP_AUTHORIZE_URL`] with the login's `state` and `redirect_uri`, as an
//! authorization server's page does; [`FakeDaemon::approve_mcp_login`] is
//! the person approving there: the browser goes back to the client's
//! listener, whose redirect the client hands back
//! (`rho/mcp/login/complete`), checked against the login's `state`. A
//! login with no `redirect_uri` comes back to the daemon's own listener,
//! so the approval ends it directly. Once signed in, how a session last
//! found the server is forgotten, and a session's [`MCP_GITHUB`] connects
//! with one tool.
//!
//! [`McpStartup::NeedsLogin`]: super::McpStartup::NeedsLogin
//! [`McpConfigSeed::SignIn`]: super::McpConfigSeed::SignIn

use std::collections::BTreeSet;
use std::io::{Read as _, Write as _};
use std::net::TcpStream;

use rho_protocol::{
    login_relay, ErrorCode, LoginId, LoginOutcome, LoginPrompt, LoginRelay, LoginStream,
    McpLoginCompleteParams, McpLoginCompleteResponse, McpLoginParams, McpLoginResponse, RpcError,
};

use super::{FakeDaemon, State, MCP_GITHUB};

/// The `url` of a server that signs in with OAuth: Test connection finds
/// it needs a sign-in until it has one.
pub const MCP_SIGN_IN_URL: &str = "https://upsy.example/connect";

/// The authorization page a sign-in's prompt opens.
pub const MCP_AUTHORIZE_URL: &str = "https://fake.example/authorize";

/// The code the authorization page sends back.
const GRANTED_CODE: &str = "granted";

/// A sign-in under way.
#[derive(Debug)]
struct UnderWay {
    id: LoginId,
    identity: String,
    redirect_uri: Option<String>,
    state: String,
    relay: LoginRelay,
}

/// The sign-ins: the one under way, and the servers signed in.
#[derive(Debug, Default)]
pub(super) struct FakeMcpLogins {
    under_way: Option<UnderWay>,
    started: usize,
    /// Redirects handed back that weren't the login's.
    refused: usize,
    signed_in: BTreeSet<String>,
}

impl FakeMcpLogins {
    /// Whether server `identity` has its tokens.
    pub(super) fn signed_in(&self, identity: &str) -> bool {
        self.signed_in.contains(identity)
    }
}

impl State {
    /// Whether server `identity` signs in with OAuth.
    fn signs_in(&self, identity: &str) -> bool {
        identity == MCP_GITHUB
            || self
                .secrets
                .mcp_config()
                .servers
                .iter()
                .any(|server| server.identity == identity && server.value["url"] == MCP_SIGN_IN_URL)
    }

    /// `rho/mcp/login`: its prompt follows at once.
    pub(super) fn mcp_login(
        &mut self,
        params: &McpLoginParams,
    ) -> Result<(McpLoginResponse, LoginStream), RpcError> {
        if !self.signs_in(&params.identity) {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                format!(
                    "MCP server `{}` does not sign in with OAuth",
                    params.identity
                ),
            ));
        }
        if let Some(uri) = &params.redirect_uri {
            let loopback = uri.starts_with("http://127.0.0.1:") || uri.starts_with("http://[::1]:");
            if !loopback || !uri.ends_with("/oauth/callback") {
                return Err(RpcError::new(
                    ErrorCode::InvalidParams,
                    format!("redirect_uri `{uri}` is not a loopback callback"),
                ));
            }
        }
        let logins = &mut self.mcp.logins;
        if logins.under_way.is_some() {
            return Err(RpcError::new(
                ErrorCode::LoginBusy,
                "a sign-in is under way",
            ));
        }
        logins.started += 1;
        let id = LoginId::new(format!("mcp-login-{}", logins.started));
        let state = format!("state-{}", logins.started);
        let back = params
            .redirect_uri
            .clone()
            .unwrap_or_else(|| "http://127.0.0.1:1/oauth/callback".to_owned());
        let query: String = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("response_type", "code")
            .append_pair("client_id", "fake-client")
            .append_pair("state", &state)
            .append_pair("redirect_uri", &back)
            .finish();
        let (relay, stream) = login_relay();
        relay.prompt(LoginPrompt {
            url: format!("{MCP_AUTHORIZE_URL}?{query}"),
            user_code: None,
            url_with_code: None,
            instruction: format!("Sign in to {} in your browser.", params.identity),
        });
        logins.under_way = Some(UnderWay {
            id: id.clone(),
            identity: params.identity.clone(),
            redirect_uri: params.redirect_uri.clone(),
            state,
            relay,
        });
        Ok((McpLoginResponse::new(id), stream))
    }

    /// `rho/mcp/login/complete`: a redirect to the login's `redirect_uri`
    /// with its `state` signs it in; another is refused, and it waits on.
    pub(super) fn complete_mcp_login(
        &mut self,
        params: &McpLoginCompleteParams,
    ) -> Result<McpLoginCompleteResponse, RpcError> {
        let under_way = self
            .mcp
            .logins
            .under_way
            .as_ref()
            .filter(|login| login.id == params.login && login.redirect_uri.is_some())
            .ok_or_else(|| RpcError::new(ErrorCode::LoginNotFound, "no such login"))?;
        let uri = under_way.redirect_uri.as_deref().unwrap_or_default();
        let query = params
            .callback_url
            .strip_prefix(uri)
            .and_then(|rest| rest.strip_prefix('?'))
            .unwrap_or_default();
        let pairs: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect();
        let has =
            |name: &str, value: &str| pairs.iter().any(|(key, it)| key == name && it == value);
        if !has("state", &under_way.state) || !has("code", GRANTED_CODE) {
            self.mcp.logins.refused += 1;
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "the redirect is not to this login's redirect_uri",
            ));
        }
        self.finish_mcp_login();
        Ok(McpLoginCompleteResponse::new())
    }

    /// Cancels sign-in `login`, if it is the one under way.
    pub(super) fn cancel_mcp_login(&mut self, login: &LoginId) -> bool {
        match self.mcp.logins.under_way.take_if(|it| it.id == *login) {
            Some(under_way) => {
                under_way.relay.finish(LoginOutcome::Cancelled);
                true
            }
            None => false,
        }
    }

    /// The code was exchanged: the server is signed in, and how a session
    /// last found it no longer holds, as rho forgets it. A session's
    /// [`MCP_GITHUB`] connects from now on, as rho starts it again in the
    /// sessions that wait on it.
    fn finish_mcp_login(&mut self) {
        let Some(under_way) = self.mcp.logins.under_way.take() else {
            return;
        };
        self.mcp.logins.signed_in.insert(under_way.identity.clone());
        self.secrets.forget_seen(&under_way.identity);
        under_way.relay.finish(LoginOutcome::Succeeded {
            refreshed: Vec::new(),
        });
    }
}

/// Follows redirect `back` to a client's listener, as a browser does,
/// outside the daemon's lock: the client hands it back through the daemon.
fn follow(back: &str) {
    let rest = back.strip_prefix("http://").expect("a loopback redirect");
    let (address, target) = rest.split_at(rest.find('/').expect("a path"));
    let mut stream = TcpStream::connect(address).expect("the client listens for the redirect");
    write!(stream, "GET {target} HTTP/1.1\r\nhost: {address}\r\n\r\n")
        .expect("the redirect is sent");
    let mut answer = String::new();
    stream
        .read_to_string(&mut answer)
        .expect("the client answers");
    assert!(
        answer.starts_with("HTTP/1.1 200"),
        "the client refused the redirect: {answer}"
    );
}

impl FakeDaemon {
    /// The person approves the sign-in under way on the authorization page:
    /// the browser goes back to the client's listener, or to the daemon's
    /// own for a login without one, which ends it at once.
    ///
    /// # Panics
    ///
    /// If no sign-in is under way, or the client's listener doesn't take
    /// the redirect.
    pub fn approve_mcp_login(&self) {
        if let Some(back) = self.mcp_login_return() {
            follow(&back);
        } else {
            let mut state = self.service.lock();
            assert!(state.mcp.logins.under_way.is_some(), "a sign-in under way");
            state.finish_mcp_login();
        }
    }

    /// The address the browser goes to once the person approves the sign-in
    /// under way, if that isn't the daemon's own listener.
    pub fn mcp_login_return(&self) -> Option<String> {
        let state = self.service.lock();
        let under_way = state.mcp.logins.under_way.as_ref()?;
        let uri = under_way.redirect_uri.as_ref()?;
        Some(format!(
            "{uri}?code={GRANTED_CODE}&state={}",
            under_way.state
        ))
    }

    /// A browser tab of an earlier sign-in comes back to the client's
    /// listener for the one under way, with another `state`, which the
    /// daemon refuses ([`Self::refused_mcp_redirects`]).
    ///
    /// # Panics
    ///
    /// If no sign-in under way names a client's listener, or it doesn't
    /// take the redirect.
    pub fn return_stale_mcp_login(&self) {
        let uri = self
            .mcp_login_redirect()
            .expect("a sign-in to a client's listener");
        follow(&format!("{uri}?code={GRANTED_CODE}&state=stale"));
    }

    /// How many redirects the client handed back that the daemon refused.
    pub fn refused_mcp_redirects(&self) -> usize {
        self.service.lock().mcp.logins.refused
    }

    /// Where the sign-in under way sends the browser back to, if not to the
    /// daemon's own listener.
    pub fn mcp_login_redirect(&self) -> Option<String> {
        let state = self.service.lock();
        state.mcp.logins.under_way.as_ref()?.redirect_uri.clone()
    }

    /// Whether MCP server `identity` is signed in.
    pub fn mcp_signed_in(&self, identity: &str) -> bool {
        self.service.lock().mcp.logins.signed_in(identity)
    }
}
