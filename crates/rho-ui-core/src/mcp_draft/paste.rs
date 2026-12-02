//! Paste config: the servers of the JSON a server's README gives, as
//! Claude (`mcpServers`), Cursor (the same) or VS Code (`servers`, or
//! `mcp.servers` in its settings) take them, or of a TOML `[mcp.servers]`
//! table as rho's `config.toml` holds them (or Codex's `[mcp_servers]`),
//! each as a draft for the Add form. Nothing is written: the user saves
//! the form.
//!
//! A value written as a placeholder for an environment variable, `${VAR}`
//! or `${env:VAR}`, reads that variable on the daemon's machine; one with a placeholder inside, such as `Bearer ${TOKEN}` or
//! VS Code's `${input:…}`, can't be read so and is left for the user to
//! type. Every other value goes to the credential store on save.

use serde_json::{Map, Value};

use super::{command_line, strings, DraftSource, DraftValue, McpRuns, McpServerDraft, URL_ONLY};

/// Why a paste gave no server.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PasteError {
    /// Nothing but whitespace.
    #[error("Paste a server's config.")]
    Empty,
    /// Neither JSON nor TOML, with why it isn't JSON, as that is what most
    /// READMEs give.
    #[error("It isn't JSON or TOML: {0}")]
    Unreadable(String),
    /// It reads, and names no server with a command or URL.
    #[error("It names no server with a command or a URL.")]
    NoServer,
}

/// The fields of rho's own entries a paste keeps as they are.
const KEPT: [&str; 6] = [
    "enabled",
    "tools",
    "log_level",
    "sampling",
    URL_ONLY[0],
    URL_ONLY[1],
];

/// The servers `text` gives, in its order.
///
/// # Errors
///
/// It's empty, neither JSON nor TOML, or names no server.
pub fn paste(text: &str) -> Result<Vec<McpServerDraft>, PasteError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(PasteError::Empty);
    }
    let root: Value = match serde_json::from_str(text) {
        Ok(root) => root,
        Err(json) => toml::from_str::<toml::Value>(text)
            .ok()
            .and_then(|root| serde_json::to_value(root).ok())
            .ok_or_else(|| PasteError::Unreadable(json.to_string()))?,
    };
    let drafts: Vec<McpServerDraft> = servers(&root)
        .into_iter()
        .filter_map(|(identity, server)| draft(identity, server))
        .collect();
    if drafts.is_empty() {
        return Err(PasteError::NoServer);
    }
    Ok(drafts)
}

/// The servers of `root`, each with its name, if it gives one.
fn servers(root: &Value) -> Vec<(String, &Value)> {
    let map = [
        root.get("mcpServers"),
        root.get("servers"),
        root.get("mcp").and_then(|mcp| mcp.get("servers")),
        root.get("mcp_servers"),
    ]
    .into_iter()
    .flatten()
    .find_map(Value::as_object);
    if let Some(map) = map {
        return named(map);
    }
    if is_server(root) {
        return vec![(String::new(), root)];
    }
    // A map of servers on its own, as a README's snippet may be.
    root.as_object().map(named).unwrap_or_default()
}

fn named(map: &Map<String, Value>) -> Vec<(String, &Value)> {
    map.iter()
        .filter(|(_, server)| is_server(server))
        .map(|(name, server)| (name.clone(), server))
        .collect()
}

fn is_server(value: &Value) -> bool {
    value.get("command").is_some() || value.get("url").is_some()
}

/// The draft of `server`, named `identity`.
fn draft(identity: String, server: &Value) -> Option<McpServerDraft> {
    let text = |key: &str| server.get(key).and_then(Value::as_str);
    let mut draft = McpServerDraft {
        identity,
        url: text("url").unwrap_or_default().to_owned(),
        folder: text("cwd").unwrap_or_default().to_owned(),
        ..McpServerDraft::default()
    };
    if text("url").is_some() {
        draft.runs = McpRuns::Url;
        draft.headers = values(server, "headers", "headers_from_secret", "headers_from_env");
    } else {
        let command = text("command")?;
        let args = strings(server.get("args"));
        // A README may put the whole line in `command`.
        draft.command = if args.is_empty() && command.contains(' ') {
            command.to_owned()
        } else {
            command_line(command, &args)
        };
        draft.env = values(server, "env", "env_from_secret", "env_from_env");
    }
    draft.rest = KEPT
        .iter()
        .filter_map(|key| Some(((*key).to_owned(), server.get(*key)?.clone())))
        .collect();
    Some(draft)
}

/// A server's values: its literals, then the names it reads from stored
/// secrets and from the environment, as rho's entries give them.
fn values(server: &Value, literal: &str, from_secret: &str, from_env: &str) -> Vec<DraftValue> {
    let map = |key: &str| {
        server
            .get(key)
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(name, value)| (name.clone(), value.as_str().unwrap_or_default().to_owned()))
            .collect::<Vec<_>>()
    };
    let literals = map(literal).into_iter().map(|(name, value)| DraftValue {
        source: placeholder(&value),
        name,
    });
    let stored = strings(server.get(from_secret))
        .into_iter()
        .map(|name| DraftValue {
            name: name.to_owned(),
            source: DraftSource::Secret(None),
        });
    let env = map(from_env).into_iter().map(|(name, var)| DraftValue {
        name,
        source: DraftSource::Env(var),
    });
    literals.chain(stored).chain(env).collect()
}

/// Where a pasted literal's value comes from: the variable it stands for
/// wholly, the user when a placeholder sits inside it, else itself.
fn placeholder(value: &str) -> DraftSource {
    let braced = value
        .strip_prefix("${")
        .and_then(|rest| rest.strip_suffix('}'))
        .map(|inner| inner.strip_prefix("env:").unwrap_or(inner));
    match braced {
        Some(var) if is_var(var) => DraftSource::Env(var.to_owned()),
        _ if value.contains("${") => DraftSource::Secret(None),
        _ => DraftSource::Secret(Some(value.to_owned())),
    }
}

fn is_var(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(|it: char| it.is_ascii_digit())
        && name
            .chars()
            .all(|it| it.is_ascii_alphanumeric() || it == '_')
}
