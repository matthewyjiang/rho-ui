//! The fake daemon's MCP servers. Every session reports the same three,
//! configured in the rho home's `config.toml`: [`MCP_DOCS`], connected with
//! two tools; [`MCP_GITHUB`], connected with one; and [`MCP_NOTES`],
//! disabled. With [`Script::mcp`] [`McpStartup::Connecting`] they are
//! still starting until [`FakeDaemon::finish_mcp_startup`]: the docs server
//! connects, the GitHub server has timed out, and the session's tool
//! sources load. With [`McpStartup::NeedsKey`] the GitHub server waits for
//! its stored secret [`MCP_GITHUB_SECRET`] instead, which it names in
//! `missing_secrets`, until one is stored (`rho/mcp/secret/set`, kept
//! where [`FakeDaemon::stored_secret`] reads) and a reload
//! (`rho/session/mcp/reload`) starts it again. With
//! [`McpStartup::NeedsLogin`] it needs an OAuth sign-in instead, until it
//! signs in (`fake_daemon/mcp_login.rs`).
//!
//! The docs server offers two prompts: [`MCP_SEARCH`], one argument whose
//! values it suggests, and `outline`, which suggests none. It offers three
//! resources: [`MCP_INTRO`], a page it reads; [`MCP_CHANGELOG`], whose read
//! fails; and [`MCP_USER`], a template. Listings and reads wait while a
//! test holds them ([`super::Answers`]).

use std::path::PathBuf;

use rho_protocol::{
    ErrorCode, McpSecretDeleteParams, McpSecretKind, McpSecretSetParams, McpSecretSlot, RpcError,
    SessionMcpCatalog, SessionMcpCatalogParams, SessionMcpCompleteParams,
    SessionMcpCompleteResponse, SessionMcpInventoryAnswer, SessionMcpMode, SessionMcpParams,
    SessionMcpPrompt, SessionMcpPromptArgument, SessionMcpReloadAnswer, SessionMcpReloadOutcome,
    SessionMcpReloadParams, SessionMcpResource, SessionMcpResourceContent,
    SessionMcpResourceParams, SessionMcpResourceResponse, SessionMcpServer, SessionMcpServerAnswer,
    SessionMcpStatus,
};

use super::{service::Fake, FakeDaemon, Script, State};

/// What becomes of a write of an MCP server or its secret
/// ([`FakeDaemon::fail_mcp_write`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpFault {
    /// Refused, with nothing done.
    Refused,
    /// Done, and every connection lost before the answer.
    Lost,
}

impl Fake {
    /// Does `write` of an MCP server or its secret, unless it is the one to
    /// fail.
    pub(super) async fn mcp_write<T>(
        &self,
        write: impl FnOnce(&mut State) -> Result<T, RpcError>,
    ) -> Result<T, RpcError> {
        let (fault, answer) = {
            let mut state = self.lock();
            let due = state.mcp_fault.take_if(|(before, _)| *before == 0);
            if let Some((before, _)) = &mut state.mcp_fault {
                *before -= 1;
            }
            let fault = due.map(|(_, fault)| fault);
            if fault == Some(McpFault::Refused) {
                let locked = "the credential store is locked";
                return Err(RpcError::new(ErrorCode::CredentialStoreUnavailable, locked));
            }
            (fault, write(&mut state))
        };
        if fault == Some(McpFault::Lost) {
            self.crash();
            std::future::pending::<()>().await;
        }
        answer
    }
}

impl FakeDaemon {
    /// Makes one write of an MCP server or its secret fail as `fault` says,
    /// once `before` more were made.
    pub fn fail_mcp_write(&self, before: usize, fault: McpFault) {
        self.service.lock().mcp_fault = Some((before, fault));
    }
}

/// The server that exports two tools.
pub const MCP_DOCS: &str = "docs";
/// The server that exports one tool, and times out while starting.
pub const MCP_GITHUB: &str = "github";
/// The server the config disables.
pub const MCP_NOTES: &str = "notes";

/// The docs server's prompt that suggests values for its one argument,
/// `query`: the [`MCP_QUERIES`] that start with what is typed.
pub const MCP_SEARCH: &str = "search";
/// The values [`MCP_SEARCH`] suggests from.
pub const MCP_QUERIES: [&str; 3] = ["rust ownership", "rust lifetimes", "async runtimes"];
/// The docs server's page, which reads as [`MCP_INTRO_TEXT`].
pub const MCP_INTRO: &str = "docs://guide/intro";
/// What [`MCP_INTRO`] reads as.
pub const MCP_INTRO_TEXT: &str = "# Intro\n\nWelcome to the docs.";
/// The docs server's resource whose read fails.
pub const MCP_CHANGELOG: &str = "docs://changelog";
/// The docs server's resource template.
pub const MCP_USER: &str = "docs://users/{id}";

/// What the fake's MCP servers are doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum McpStartup {
    /// Every server has connected, or failed to.
    #[default]
    Done,
    /// [`MCP_DOCS`] is connecting, [`MCP_GITHUB`] has timed out, and the
    /// session's tool sources load.
    Connecting,
    /// [`MCP_DOCS`] is connected, and [`MCP_GITHUB`] reads the stored
    /// secret [`MCP_GITHUB_SECRET`], which holds no value, so it was not
    /// started.
    NeedsKey,
    /// [`MCP_DOCS`] is connected, and [`MCP_GITHUB`] signs in with OAuth
    /// and has no tokens, so it was not started, until it signs in
    /// (`fake_daemon/mcp_login.rs`).
    NeedsLogin,
}

/// The stored secret [`McpStartup::NeedsKey`]'s GitHub server reads, and
/// sends as the header of that name.
pub const MCP_GITHUB_SECRET: &str = "Authorization";
/// A secret's value `rho/mcp/secret/set` refuses.
pub const MCP_REFUSED_SECRET: &str = "refuse";

/// What the fake's MCP servers are doing.
#[derive(Debug)]
pub(super) struct FakeMcp {
    startup: McpStartup,
    /// Whether the catalog fails; see [`FakeDaemon::fail_mcp_catalog`].
    catalog_fails: bool,
    /// How many times the catalog was asked for.
    catalog_reads: usize,
    /// The OAuth sign-ins.
    pub(super) logins: super::mcp_login::FakeMcpLogins,
}

impl FakeMcp {
    pub(super) fn new(script: &Script) -> Self {
        Self {
            startup: script.mcp,
            catalog_fails: false,
            catalog_reads: 0,
            logins: super::mcp_login::FakeMcpLogins::default(),
        }
    }
}

impl State {
    /// Whether [`MCP_GITHUB_SECRET`] holds a value, which the GitHub server
    /// reads when it next starts.
    fn github_secret_stored(&self) -> bool {
        let slot = (MCP_GITHUB.to_owned(), MCP_GITHUB_SECRET.to_owned());
        self.secrets.stored.contains_key(&slot)
    }

    /// `rho/mcp/secret/set`: stores the secret with those secret asks
    /// answer. It refuses an empty value, as rho does, and the value
    /// [`MCP_REFUSED_SECRET`], as a credential store that fails would.
    pub(super) fn set_mcp_secret(&mut self, params: McpSecretSetParams) -> Result<(), RpcError> {
        if params.value.is_empty() {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "a secret's value must not be empty",
            ));
        }
        if params.value == MCP_REFUSED_SECRET {
            return Err(RpcError::new(
                ErrorCode::CredentialStoreUnavailable,
                "the credential store is locked",
            ));
        }
        self.secrets.forget_seen(&params.server);
        self.secrets
            .stored
            .insert((params.server, params.name), params.value);
        Ok(())
    }

    /// `rho/mcp/secret/delete`: deletes the stored secret; says whether
    /// one was stored.
    pub(super) fn delete_mcp_secret(&mut self, params: McpSecretDeleteParams) -> bool {
        let deleted = self
            .secrets
            .stored
            .remove(&(params.server.clone(), params.name))
            .is_some();
        // rho forgets on any delete it's asked, stored or not.
        self.secrets.forget_seen(&params.server);
        deleted
    }

    /// `rho/session/mcp`: the inventory of a session the daemon holds.
    pub(super) fn mcp_inventory(
        &mut self,
        params: &SessionMcpParams,
    ) -> Result<SessionMcpInventoryAnswer, RpcError> {
        self.session(&params.session)?;
        let connecting = self.mcp.startup == McpStartup::Connecting;
        // As rho words them: a failed server's error is in its detail too,
        // after its transport line, the only line such a server has.
        let server = |identity: &str, status, tool_count, lines: &[&str], error: Option<&str>| {
            let detail: Vec<String> = lines
                .iter()
                .map(|&line| line.to_owned())
                .chain(error.map(|error| format!("error: {error}")))
                .collect();
            SessionMcpServer {
                identity: identity.to_owned(),
                enabled: true,
                status,
                tool_count,
                detail: detail.join("\n"),
                error: error.map(str::to_owned),
            }
        };
        let docs_up = server(
            MCP_DOCS,
            SessionMcpStatus::Connected,
            2,
            &[
                "stdio · docs-server --stdio",
                "2 tool(s): mcp__docs__search, mcp__docs__read",
            ],
            None,
        );
        let github = |status, tool_count, lines: &[&str], error: Option<&str>| {
            let lines: Vec<&str> = ["http · https://api.github.com/mcp"]
                .into_iter()
                .chain(lines.iter().copied())
                .collect();
            server(MCP_GITHUB, status, tool_count, &lines, error)
        };
        // What github waits for before it starts, as rho says it.
        let waits = match self.mcp.startup {
            McpStartup::NeedsKey => Some((
                SessionMcpStatus::NeedsSecret,
                format!(
                    "needs stored secret `{MCP_GITHUB_SECRET}`; store each with \
                     `rho mcp secret set {MCP_GITHUB} <name>`"
                ),
            )),
            McpStartup::NeedsLogin if !self.mcp.logins.signed_in(MCP_GITHUB) => Some((
                SessionMcpStatus::NeedsLogin,
                format!(
                    "needs a sign-in: sign it in from Rho UI, or run `/mcp login {MCP_GITHUB}`"
                ),
            )),
            McpStartup::Connecting | McpStartup::Done | McpStartup::NeedsLogin => None,
        };
        let (docs, github) = match (self.mcp.startup, waits) {
            (McpStartup::Connecting, _) => (
                server(
                    MCP_DOCS,
                    SessionMcpStatus::Connecting,
                    0,
                    &["stdio · docs-server --stdio", "connecting"],
                    None,
                ),
                github(
                    SessionMcpStatus::TimedOut,
                    0,
                    &[],
                    Some("no answer to initialize within 30s"),
                ),
            ),
            (_, Some((status, error))) => (docs_up, github(status, 0, &[], Some(&error))),
            (_, None) => (
                docs_up,
                github(
                    SessionMcpStatus::Connected,
                    1,
                    &["1 tool(s): mcp__github__issues"],
                    None,
                ),
            ),
        };
        let missing = if self.mcp.startup == McpStartup::NeedsKey {
            vec![McpSecretSlot::new(McpSecretKind::Header, MCP_GITHUB_SECRET)]
        } else {
            Vec::new()
        };
        let notes = SessionMcpServer {
            identity: MCP_NOTES.to_owned(),
            enabled: false,
            status: SessionMcpStatus::Disabled,
            tool_count: 0,
            detail: "stdio · notes-mcp\nenabled = false".to_owned(),
            error: None,
        };
        Ok(SessionMcpInventoryAnswer::new(
            PathBuf::from("/home/me/.rho/config.toml"),
            SessionMcpMode::Native,
            vec![
                docs.into(),
                SessionMcpServerAnswer::new(github, missing),
                notes.into(),
            ],
            connecting,
        ))
    }
}

impl State {
    /// `rho/session/mcp/reload`, as rho reloads: refused mid-turn and while
    /// servers connect; else the running servers stay and the GitHub server
    /// starts again, connecting if its secret is stored by now.
    pub(super) fn mcp_reload(
        &mut self,
        params: &SessionMcpReloadParams,
    ) -> Result<SessionMcpReloadAnswer, RpcError> {
        if self.session(&params.session)?.turn.is_some() {
            return Err(RpcError::new(
                ErrorCode::SessionBusy,
                "the session is in a turn; reload once it ends",
            ));
        }
        let outcome = match self.mcp.startup {
            McpStartup::Connecting => SessionMcpReloadOutcome::Refused {
                reason: "MCP servers are still connecting".to_owned(),
            },
            McpStartup::NeedsKey => {
                if self.github_secret_stored() {
                    self.mcp.startup = McpStartup::Done;
                }
                SessionMcpReloadOutcome::Reloaded {
                    kept: vec![MCP_DOCS.to_owned()],
                    started: vec![MCP_GITHUB.to_owned()],
                    stopped: Vec::new(),
                }
            }
            // Its inventory shows github connected once signed in.
            McpStartup::NeedsLogin => SessionMcpReloadOutcome::Reloaded {
                kept: vec![MCP_DOCS.to_owned()],
                started: vec![MCP_GITHUB.to_owned()],
                stopped: Vec::new(),
            },
            McpStartup::Done => SessionMcpReloadOutcome::Reloaded {
                kept: vec![MCP_DOCS.to_owned(), MCP_GITHUB.to_owned()],
                started: Vec::new(),
                stopped: Vec::new(),
            },
        };
        let inventory = self.mcp_inventory(&SessionMcpParams {
            session: params.session.clone(),
        })?;
        Ok(SessionMcpReloadAnswer::new(outcome, inventory))
    }

    /// `rho/session/mcp/catalog`: what the docs server offers.
    pub(super) fn mcp_catalog(
        &mut self,
        params: &SessionMcpCatalogParams,
    ) -> Result<SessionMcpCatalog, RpcError> {
        self.session(&params.session)?;
        self.mcp.catalog_reads += 1;
        if self.mcp.catalog_fails {
            let message = format!("{MCP_DOCS}: listing failed: timed out");
            return Err(RpcError::new(ErrorCode::InternalError, message));
        }
        let prompt = |name: &str, argument: &str, completes_arguments| SessionMcpPrompt {
            server: MCP_DOCS.to_owned(),
            name: name.to_owned(),
            title: None,
            description: None,
            arguments: vec![SessionMcpPromptArgument {
                name: argument.to_owned(),
                description: None,
                required: true,
            }],
            completes_arguments,
        };
        let resource = |uri: &str, name: &str, templated| SessionMcpResource {
            server: MCP_DOCS.to_owned(),
            uri: uri.to_owned(),
            name: name.to_owned(),
            title: None,
            description: None,
            mime_type: Some("text/markdown".to_owned()),
            templated,
        };
        Ok(SessionMcpCatalog {
            prompts: vec![
                prompt(MCP_SEARCH, "query", true),
                prompt("outline", "topic", false),
            ],
            resources: vec![
                resource(MCP_INTRO, "Intro", false),
                resource(MCP_CHANGELOG, "Changelog", false),
                resource(MCP_USER, "User", true),
            ],
        })
    }

    /// `rho/session/mcp/resource`: a read of one of the docs server's
    /// resources.
    pub(super) fn mcp_resource(
        &mut self,
        params: &SessionMcpResourceParams,
    ) -> Result<SessionMcpResourceResponse, RpcError> {
        self.session(&params.session)?;
        if params.server != MCP_DOCS {
            let message = format!("MCP server {} is not connected", params.server);
            return Err(RpcError::new(ErrorCode::InvalidParams, message));
        }
        let uri = params.uri.as_str();
        if uri != MCP_INTRO {
            let message = format!("{MCP_DOCS}: reading {uri} failed: timed out");
            return Err(RpcError::new(ErrorCode::InternalError, message));
        }
        Ok(SessionMcpResourceResponse {
            contents: vec![SessionMcpResourceContent::Text {
                uri: params.uri.clone(),
                mime_type: Some("text/markdown".to_owned()),
                text: MCP_INTRO_TEXT.to_owned(),
            }],
        })
    }

    /// `rho/session/mcp/complete`: [`MCP_SEARCH`]'s suggestions.
    pub(super) fn mcp_complete(
        &mut self,
        params: &SessionMcpCompleteParams,
    ) -> Result<SessionMcpCompleteResponse, RpcError> {
        self.session(&params.session)?;
        let values = if params.server == MCP_DOCS && params.prompt == MCP_SEARCH {
            MCP_QUERIES
                .iter()
                .filter(|query| query.starts_with(&params.value))
                .map(|&query| query.to_owned())
                .collect()
        } else {
            Vec::new()
        };
        Ok(SessionMcpCompleteResponse { values })
    }
}

impl FakeDaemon {
    /// Ends the MCP startup [`McpStartup::Connecting`] began: [`MCP_DOCS`]
    /// and [`MCP_GITHUB`] connect, with their tools, and the tool sources
    /// have loaded.
    pub fn finish_mcp_startup(&self) {
        self.service.lock().mcp.startup = McpStartup::Done;
    }

    /// Makes `rho/session/mcp/catalog` fail, as a server's listing that
    /// times out does.
    pub fn fail_mcp_catalog(&self) {
        self.service.lock().mcp.catalog_fails = true;
    }

    /// How many times `rho/session/mcp/catalog` was answered.
    pub fn mcp_catalog_reads(&self) -> usize {
        self.service.lock().mcp.catalog_reads
    }
}
