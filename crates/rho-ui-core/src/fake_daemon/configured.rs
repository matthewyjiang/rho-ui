//! What the fake daemon's configuration sets up, read without a session:
//! `rho/mcp/list` and `rho/hooks/list`, made up but shaped as rho's are.
//!
//! Its `config.toml` lists the servers of `[mcp.servers]`, which
//! `rho/mcp/config/*` reads and writes (`fake_daemon/secrets.rs`). With
//! [`McpConfigSeed::Listed`] they start as [`MCP_DOCS`] (stdio),
//! [`MCP_GITHUB`] (HTTP, its key not stored), [`MCP_NOTES`] (disabled, its
//! `NOTES_TOKEN` stored) and `broken`, whose configuration is invalid. The
//! user's plugin `review` adds `review/lint`. The list is the same for
//! every workspace.
//!
//! The user's hooks file defines `user:notify`. Given a workspace, its
//! project's hooks file defines `project:fmt`, and is untrusted whatever
//! the client's environment says, so a test doesn't follow the
//! environment it runs in; but the project's file in
//! [`INVALID_HOOKS_WORKSPACE`] doesn't parse, which disables the user's.
//! With [`Script::configured`] [`ConfiguredMethods::Unserved`] it is a
//! daemon from before both, which answers `MethodNotFound`.

use std::path::{Path, PathBuf};

use rho_protocol::{
    ConfiguredMcpServer, ErrorCode, HookContract, HookEvent, HookStatus, HookTools, HookWarning,
    HooksFile, HooksFileScope, HooksFileStatus, HooksListParams, HooksListResponse, McpListParams,
    McpListResponse, McpServerSource, McpTransport, PluginStatus, RpcError, HOOKS_LIST, MCP_LIST,
};

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::{FakeDaemon, Script, State, MCP_DOCS, MCP_GITHUB, MCP_GITHUB_SECRET, MCP_NOTES};
use crate::platform;

/// Which MCP servers the fake's `config.toml` starts with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum McpConfigSeed {
    /// None.
    #[default]
    Empty,
    /// docs, github, notes and broken, as the module says.
    Listed,
}

/// The secret notes reads, which [`McpConfigSeed::Listed`] stores.
pub const MCP_NOTES_SECRET: &str = "NOTES_TOKEN";

/// The servers `seed` starts with, by identity, as `rho/mcp/config/get`
/// gives them.
pub(super) fn seeded_servers(seed: McpConfigSeed) -> Vec<(String, Value)> {
    match seed {
        McpConfigSeed::Empty => Vec::new(),
        McpConfigSeed::Listed => vec![
            (
                MCP_DOCS.to_owned(),
                json!({"transport": "stdio", "command": "npx", "args": ["-y", "@acme/docs-mcp"]}),
            ),
            (
                MCP_GITHUB.to_owned(),
                json!({
                    "transport": "streamable_http",
                    "url": "https://api.githubcopilot.com/mcp/",
                    "headers_from_secret": [MCP_GITHUB_SECRET],
                }),
            ),
            (
                MCP_NOTES.to_owned(),
                json!({
                    "transport": "stdio",
                    "command": "notes-mcp",
                    "args": ["--stdio"],
                    "enabled": false,
                    "env_from_secret": [MCP_NOTES_SECRET],
                }),
            ),
            ("broken".to_owned(), json!({})),
        ],
    }
}

/// The stored secrets `seed` starts with, by server and name.
pub(super) fn seeded_secrets(seed: McpConfigSeed) -> BTreeMap<(String, String), String> {
    match seed {
        McpConfigSeed::Empty => BTreeMap::new(),
        McpConfigSeed::Listed => BTreeMap::from([(
            (MCP_NOTES.to_owned(), MCP_NOTES_SECRET.to_owned()),
            "notes-token".to_owned(),
        )]),
    }
}

/// Server `identity` of `[mcp.servers]` as `rho/mcp/list` lists it: one
/// that doesn't load ([`load_error`]) starts in no session.
fn listed(identity: String, value: &Value) -> ConfiguredMcpServer {
    let error = load_error(&identity, value);
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    let transport = match text("transport").as_deref() {
        _ if error.is_some() => None,
        Some("stdio") => text("command").map(|command| McpTransport::Stdio {
            command,
            args: value
                .get("args")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|arg| arg.as_str().map(str::to_owned))
                .collect(),
        }),
        Some("streamable_http") => text("url").map(|url| McpTransport::StreamableHttp { url }),
        _ => None,
    };
    let enabled = error.is_none() && value.get("enabled") != Some(&Value::Bool(false));
    ConfiguredMcpServer::new(identity, McpServerSource::Config, enabled, transport, error)
}

/// Why rho wouldn't load server `identity` as `value`, as far as the fake
/// checks: its name, its transport, and the command or URL that takes.
/// `rho/mcp/list` and `rho/mcp/config/get` say it; `rho/mcp/config/set`
/// refuses a put it finds.
pub(super) fn load_error(identity: &str, value: &Value) -> Option<String> {
    let named = !identity.is_empty()
        && identity
            .chars()
            .all(|it| it.is_ascii_alphanumeric() || matches!(it, '-' | '_'));
    if !named {
        return Some("an MCP server identity uses ASCII letters, digits, - and _".to_owned());
    }
    let text = |key: &str| value.get(key).and_then(Value::as_str);
    let error = match text("transport") {
        None => "missing field `transport`".to_owned(),
        Some("stdio") => match text("command") {
            None => "missing field `command`".to_owned(),
            Some(command) if command.trim().is_empty() => {
                "stdio command must not be empty".to_owned()
            }
            Some(_) => return None,
        },
        Some("streamable_http") => match text("url") {
            None => "missing field `url`".to_owned(),
            Some(url) if !(url.starts_with("https://") || cleartext_ok(url, value)) => {
                format!("MCP URL `{url}` must use HTTPS unless its host is loopback")
            }
            Some(_) => return None,
        },
        Some(other) => {
            format!("unknown variant `{other}`, expected `stdio` or `streamable_http`")
        }
    };
    Some(error)
}

/// Whether `url` may be plain `http://`, as rho allows: its host is
/// loopback, or the entry sets `allow_insecure_http`.
fn cleartext_ok(url: &str, value: &Value) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    let loopback = host.eq_ignore_ascii_case("localhost")
        || host == "::1"
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|it| it.is_loopback());
    loopback || value.get("allow_insecure_http") == Some(&Value::Bool(true))
}

/// The workspace whose project's hooks file is invalid.
pub const INVALID_HOOKS_WORKSPACE: &str = "/w/b";

/// Whether the fake daemon serves `rho/mcp/list`, `rho/hooks/list` and
/// `rho/plugins/*`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConfiguredMethods {
    /// It serves them.
    #[default]
    Served,
    /// As a daemon from before them: each answers `MethodNotFound`.
    Unserved,
}

/// Which listing a client asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfiguredList {
    /// `rho/mcp/list`.
    Mcp,
    /// `rho/hooks/list`.
    Hooks,
}

/// One `rho/mcp/list` or `rho/hooks/list` request, as the daemon got it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfiguredRead {
    /// Which listing.
    pub list: ConfiguredList,
    /// The workspace it named.
    pub workspace: Option<PathBuf>,
}

/// How the fake answers both listings, and what it was asked.
#[derive(Debug)]
pub(super) struct FakeConfigured {
    methods: ConfiguredMethods,
    reads: Vec<ConfiguredRead>,
}

impl FakeConfigured {
    pub(super) fn new(script: &Script) -> Self {
        Self {
            methods: script.configured,
            reads: Vec::new(),
        }
    }

    /// Notes the request, and refuses it as an older daemon would.
    fn read(
        &mut self,
        list: ConfiguredList,
        workspace: Option<&Path>,
        method: &str,
    ) -> Result<(), RpcError> {
        self.reads.push(ConfiguredRead {
            list,
            workspace: workspace.map(Path::to_path_buf),
        });
        match self.methods {
            ConfiguredMethods::Served => Ok(()),
            ConfiguredMethods::Unserved => Err(RpcError::new(
                ErrorCode::MethodNotFound,
                format!("unknown method {method}"),
            )),
        }
    }
}

/// `rest` in `workspace`, as a daemon on a Unix machine names it: the
/// fake's workspaces are such paths (`/w/a`) on any OS the tests run on,
/// and `Path::join` would add the test machine's separator instead.
pub(super) fn in_workspace(workspace: &Path, rest: &str) -> PathBuf {
    PathBuf::from(format!("{}/{rest}", workspace.display()))
}

/// The fake's rho home, as a real daemon of this user's would have it.
pub(super) fn rho_home() -> PathBuf {
    platform::home_dir()
        .unwrap_or_else(|| PathBuf::from("/home/user"))
        .join(".rho")
}

impl State {
    /// Answers `rho/mcp/list`.
    pub(super) fn configured_mcp(
        &mut self,
        params: &McpListParams,
    ) -> Result<McpListResponse, RpcError> {
        self.configured
            .read(ConfiguredList::Mcp, params.workspace.as_deref(), MCP_LIST)?;
        let stdio = |command: &str, args: &[&str]| {
            Some(McpTransport::Stdio {
                command: command.to_owned(),
                args: args.iter().map(|&arg| arg.to_owned()).collect(),
            })
        };
        let server = ConfiguredMcpServer::new;
        // A loaded plugin's servers, each run as `uvx <plugin>-<name>-mcp`.
        let plugin_servers: Vec<ConfiguredMcpServer> = self
            .plugins
            .list(params.workspace.as_deref())
            .into_iter()
            .filter(|plugin| plugin.status == PluginStatus::Loaded)
            .flat_map(|plugin| {
                plugin
                    .mcp_servers
                    .iter()
                    .map(move |name| {
                        let command = format!("{}-{name}-mcp", plugin.name);
                        server(
                            format!("{}/{name}", plugin.name),
                            McpServerSource::Plugin {
                                plugin: plugin.name.clone(),
                            },
                            true,
                            stdio("uvx", &[&command]),
                            None,
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        let config = self.secrets.mcp_config().servers.into_iter();
        Ok(McpListResponse::new(
            rho_home().join("config.toml"),
            config
                .map(|entry| listed(entry.identity, &entry.value))
                .chain(plugin_servers)
                .collect(),
        ))
    }

    /// Answers `rho/hooks/list`.
    pub(super) fn configured_hooks(
        &mut self,
        params: &HooksListParams,
    ) -> Result<HooksListResponse, RpcError> {
        self.configured.read(
            ConfiguredList::Hooks,
            params.workspace.as_deref(),
            HOOKS_LIST,
        )?;
        let home = rho_home();
        let user_path = home.join("hooks.toml");
        let Some(workspace) = &params.workspace else {
            return Ok(HooksListResponse::new(vec![user_file(
                user_path,
                HooksFileStatus::Loaded,
            )]));
        };
        let project_path = in_workspace(workspace, ".rho/hooks.toml");
        if workspace == Path::new(INVALID_HOOKS_WORKSPACE) {
            return Ok(HooksListResponse::new(vec![
                user_file(
                    user_path,
                    HooksFileStatus::Disabled {
                        by: project_path.clone(),
                    },
                ),
                HooksFile::new(
                    project_path,
                    HooksFileScope::Project,
                    HooksFileStatus::Invalid {
                        error: "expected `=`, found newline at line 3 column 9".to_owned(),
                    },
                    Vec::new(),
                ),
            ]));
        }
        let fmt = HookContract {
            id: "project:fmt".to_owned(),
            status: HookStatus::Untrusted,
            event: HookEvent::BeforeToolUse,
            tools: HookTools::Matching {
                patterns: vec!["edit".to_owned(), "write".to_owned()],
            },
            command: vec![
                in_workspace(workspace, "scripts/fmt.sh")
                    .display()
                    .to_string(),
                "--check".to_owned(),
            ],
            working_directory: workspace.clone(),
            timeout_ms: 30_000,
            environment: vec!["RHO_TOOL_NAME".to_owned()],
            warnings: vec![HookWarning::MissingEditTools {
                tools: vec!["apply_patch".to_owned()],
            }],
        };
        Ok(HooksListResponse::new(vec![
            user_file(user_path, HooksFileStatus::Loaded),
            HooksFile::new(
                project_path,
                HooksFileScope::Project,
                HooksFileStatus::Untrusted { error: None },
                vec![fmt],
            ),
        ]))
    }
}

/// The user's hooks file at `path`, with `status`, defining `user:notify`.
fn user_file(path: PathBuf, status: HooksFileStatus) -> HooksFile {
    let hook_status = match status {
        HooksFileStatus::Disabled { .. } => HookStatus::Disabled,
        _ => HookStatus::Active,
    };
    let notify = HookContract {
        id: "user:notify".to_owned(),
        status: hook_status,
        event: HookEvent::RunCompleted,
        tools: HookTools::All,
        command: vec!["notify-send".to_owned(), "rho: turn done".to_owned()],
        working_directory: path.parent().map_or_else(PathBuf::new, Path::to_path_buf),
        timeout_ms: 5_000,
        environment: Vec::new(),
        warnings: Vec::new(),
    };
    HooksFile::new(path, HooksFileScope::User, status, vec![notify])
}

impl FakeDaemon {
    /// Every `rho/mcp/list` and `rho/hooks/list` request the daemon got,
    /// in order, refused ones too.
    pub fn configured_reads(&self) -> Vec<ConfiguredRead> {
        self.service.lock().configured.reads.clone()
    }
}
