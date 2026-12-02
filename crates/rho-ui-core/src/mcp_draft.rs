//! An MCP server of `config.toml` as Settings' Add and Edit form holds it,
//! and the `rho/mcp/config/set` write it makes ([`McpServerDraft::write`]).
//!
//! Every value the form takes for an environment variable or a header goes
//! to the daemon's credential store, and the entry names it in
//! `env_from_secret` or `headers_from_secret`: none lands in `config.toml`.
//! A value `config.toml` already holds literally (its `env` or `headers`)
//! can be kept as it is, as the protocol never hands it out, or replaced,
//! which moves it to the store. One read from the daemon's environment is
//! named in `env_from_env` or `headers_from_env`.
//!
//! The fields the form doesn't show (`enabled`, `tools`, `oauth`, …) stay
//! as they were.

mod paste;

use std::fmt;

use rho_protocol::{McpSecret, McpSecretKind, McpSecretSlot, McpServerEntry, SecretSource};
use serde_json::{Map, Value};

pub use paste::{paste, PasteError};

/// How a session starts the server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum McpRuns {
    /// A command, over stdio.
    #[default]
    Command,
    /// A URL, over Streamable HTTP.
    Url,
}

/// Where one variable's or header's value comes from.
#[derive(Clone, PartialEq, Eq)]
pub enum DraftSource {
    /// The server's stored secret of its name: a value to store there, or
    /// `None` to keep what is stored, if anything.
    Secret(Option<String>),
    /// The literal `config.toml` holds now, kept as it is.
    Kept,
    /// The daemon's environment variable of this name.
    Env(String),
}

impl fmt::Debug for DraftSource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Secret(Some(_)) => formatter.write_str("Secret([redacted])"),
            Self::Secret(None) => formatter.write_str("Secret(None)"),
            Self::Kept => formatter.write_str("Kept"),
            Self::Env(name) => formatter.debug_tuple("Env").field(name).finish(),
        }
    }
}

/// One environment variable of a command, or header of a URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftValue {
    /// The variable's or header's name.
    pub name: String,
    /// Where its value comes from.
    pub source: DraftSource,
}

/// A server as the form holds it. Its command and its URL, and their
/// values, are both kept, so switching how it runs and back loses
/// nothing; it writes those of [`Self::runs`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct McpServerDraft {
    /// Its key under `[mcp.servers]`.
    pub identity: String,
    /// Whether it runs its command or reaches its URL.
    pub runs: McpRuns,
    /// The command and its arguments, split as a shell would.
    pub command: String,
    /// The folder it starts in; empty for the session's.
    pub folder: String,
    /// The URL it's reached at.
    pub url: String,
    /// The command's environment variables.
    pub env: Vec<DraftValue>,
    /// The URL's headers.
    pub headers: Vec<DraftValue>,
    /// The entry's other fields, as they were.
    rest: Map<String, Value>,
}

/// What a draft lacks before it can be saved, each for the form to put
/// by its field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DraftProblem {
    /// It has no name.
    NameMissing,
    /// Not ASCII letters, digits, `-` and `_`.
    NameInvalid,
    /// Another server of `config.toml` has it.
    NameTaken,
    /// It runs a command, and has none.
    CommandMissing,
    /// It doesn't split, and why: an unclosed quote.
    CommandUnsplit(String),
    /// It's reached at a URL, and has none.
    UrlMissing,
    /// Not `http://` or `https://`.
    UrlNotHttp,
    /// Value `n` of the list shown has no name.
    ValueNameMissing(usize),
    /// Its name can't be what it's stored or sent as.
    ValueNameInvalid(usize),
    /// An earlier value has its name.
    ValueNameRepeated(usize),
    /// It reads the daemon's environment, and names no variable.
    EnvVarMissing(usize),
}

/// What saving a draft writes: the entry, with the literals it keeps, then
/// the secrets it stores and those it deletes.
pub(crate) struct Write {
    pub(crate) value: Value,
    pub(crate) secrets: Vec<McpSecret>,
    /// By name, each with its value.
    pub(crate) store: Vec<(String, String)>,
    /// Stored secrets the entry named before and no longer reads.
    pub(crate) delete: Vec<String>,
}

/// The fields the form owns; every other one is kept as it was.
const OWNED: [&str; 9] = [
    "transport",
    "command",
    "args",
    "cwd",
    "env_from_env",
    "env_from_secret",
    "url",
    "headers_from_env",
    "headers_from_secret",
];

/// Fields only a URL's entry takes, which a command's write drops.
const URL_ONLY: [&str; 2] = ["oauth", "allow_insecure_http"];

impl McpServerDraft {
    /// The draft of `entry`, as `rho/mcp/config/get` gave it.
    pub fn from_entry(entry: &McpServerEntry) -> Self {
        let value = &entry.value;
        let text = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
        let runs = if text("transport") == "streamable_http" || value.get("url").is_some() {
            McpRuns::Url
        } else {
            McpRuns::Command
        };
        let args: Vec<&str> = strings(value.get("args"));
        let mut draft = Self {
            identity: entry.identity.clone(),
            runs,
            command: command_line(text("command"), &args),
            folder: text("cwd").to_owned(),
            url: text("url").to_owned(),
            ..Self::default()
        };
        draft.env = values(value, "env_from_secret", "env_from_env");
        draft.headers = values(value, "headers_from_secret", "headers_from_env");
        for slot in &entry.secrets {
            let kept = DraftValue {
                name: slot.name.clone(),
                source: DraftSource::Kept,
            };
            match slot.kind {
                McpSecretKind::Env => draft.env.push(kept),
                McpSecretKind::Header => draft.headers.push(kept),
                _ => {}
            }
        }
        if let Value::Object(fields) = value {
            draft.rest = fields
                .iter()
                .filter(|(key, _)| !OWNED.contains(&key.as_str()))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
        }
        draft
    }

    /// The values it writes: the command's variables or the URL's headers.
    pub fn values(&self) -> &[DraftValue] {
        match self.runs {
            McpRuns::Command => &self.env,
            McpRuns::Url => &self.headers,
        }
    }

    /// What it lacks, `taken` saying whether another server has a name.
    pub fn problems(&self, taken: impl Fn(&str) -> bool) -> Vec<DraftProblem> {
        let mut problems = Vec::new();
        let identity = self.identity.trim();
        if identity.is_empty() {
            problems.push(DraftProblem::NameMissing);
        } else if !is_name(identity) {
            problems.push(DraftProblem::NameInvalid);
        } else if taken(identity) {
            problems.push(DraftProblem::NameTaken);
        }
        match self.runs {
            McpRuns::Command => match shell_words::split(&self.command) {
                Ok(words) if words.is_empty() => problems.push(DraftProblem::CommandMissing),
                Ok(_) => {}
                Err(error) => problems.push(DraftProblem::CommandUnsplit(error.to_string())),
            },
            McpRuns::Url => {
                let url = self.url.trim();
                if url.is_empty() {
                    problems.push(DraftProblem::UrlMissing);
                } else if !(url.starts_with("https://") || url.starts_with("http://")) {
                    problems.push(DraftProblem::UrlNotHttp);
                }
            }
        }
        for (ix, value) in self.values().iter().enumerate() {
            let name = value.name.trim();
            let earlier = &self.values()[..ix];
            let named = match &value.source {
                // Stored and sent under its own name.
                DraftSource::Secret(_) => is_name(name),
                DraftSource::Kept | DraftSource::Env(_) => {
                    !name.contains(|it: char| it == '=' || it.is_whitespace() || it == '\0')
                }
            };
            if name.is_empty() {
                problems.push(DraftProblem::ValueNameMissing(ix));
            } else if !named {
                problems.push(DraftProblem::ValueNameInvalid(ix));
            } else if earlier.iter().any(|it| it.name.trim() == name) {
                problems.push(DraftProblem::ValueNameRepeated(ix));
            }
            if matches!(&value.source, DraftSource::Env(var) if var.trim().is_empty()) {
                problems.push(DraftProblem::EnvVarMissing(ix));
            }
        }
        problems
    }

    /// What saving it writes over `before`, the entry it edits, if any.
    ///
    /// # Errors
    ///
    /// The command doesn't split; [`Self::problems`] says so first.
    pub(crate) fn write(&self, before: Option<&McpServerEntry>) -> Result<Write, String> {
        let mut fields = self.rest.clone();
        let (kind, from_secret, from_env) = match self.runs {
            McpRuns::Command => {
                let mut words = shell_words::split(&self.command).map_err(|it| it.to_string())?;
                if words.is_empty() {
                    return Err("it has no command".to_owned());
                }
                let command = words.remove(0);
                fields.insert("transport".into(), "stdio".into());
                fields.insert("command".into(), command.into());
                if !words.is_empty() {
                    fields.insert("args".into(), words.into());
                }
                let folder = self.folder.trim();
                if !folder.is_empty() {
                    fields.insert("cwd".into(), folder.into());
                }
                for key in URL_ONLY {
                    fields.remove(key);
                }
                (McpSecretKind::Env, "env_from_secret", "env_from_env")
            }
            McpRuns::Url => {
                fields.insert("transport".into(), "streamable_http".into());
                fields.insert("url".into(), self.url.trim().into());
                (
                    McpSecretKind::Header,
                    "headers_from_secret",
                    "headers_from_env",
                )
            }
        };
        let mut secrets = Vec::new();
        let (mut named, mut env, mut store) = (Vec::new(), Map::new(), Vec::new());
        for value in self.values() {
            let name = value.name.trim().to_owned();
            match &value.source {
                DraftSource::Secret(typed) => {
                    if let Some(typed) = typed.as_ref().filter(|it| !it.is_empty()) {
                        store.push((name.clone(), typed.clone()));
                    }
                    named.push(Value::from(name));
                }
                DraftSource::Kept => {
                    let slot = McpSecretSlot::new(kind, name);
                    secrets.push(McpSecret::new(slot, SecretSource::Keep));
                }
                DraftSource::Env(var) => {
                    env.insert(name, var.trim().into());
                }
            }
        }
        if !named.is_empty() {
            fields.insert(from_secret.into(), named.clone().into());
        }
        if !env.is_empty() {
            fields.insert(from_env.into(), env.into());
        }
        let delete = before
            .map(|entry| stored_names(&entry.value))
            .unwrap_or_default()
            .into_iter()
            .filter(|name| !named.iter().any(|it| it.as_str() == Some(name)))
            .collect();
        Ok(Write {
            value: Value::Object(fields),
            secrets,
            store,
            delete,
        })
    }
}

/// The names of the stored secrets an entry reads.
pub(crate) fn stored_names(value: &Value) -> Vec<String> {
    ["env_from_secret", "headers_from_secret"]
        .iter()
        .flat_map(|key| strings(value.get(key)))
        .map(str::to_owned)
        .collect()
}

/// Whether `name` is ASCII letters, digits, `-` and `_`, as an identity
/// and a stored secret's name must be.
fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|it| it.is_ascii_alphanumeric() || matches!(it, '-' | '_'))
}

/// The strings of a JSON array.
fn strings(value: Option<&Value>) -> Vec<&str> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// `command` and `args` as one line that splits back into them.
fn command_line(command: &str, args: &[&str]) -> String {
    if command.is_empty() {
        return String::new();
    }
    shell_words::join(std::iter::once(command).chain(args.iter().copied()))
}

/// An entry's stored and environment values, from its `from_secret` list
/// and `from_env` map.
fn values(value: &Value, from_secret: &str, from_env: &str) -> Vec<DraftValue> {
    let stored = strings(value.get(from_secret))
        .into_iter()
        .map(|name| DraftValue {
            name: name.to_owned(),
            source: DraftSource::Secret(None),
        });
    let env = value
        .get(from_env)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(name, var)| DraftValue {
            name: name.clone(),
            source: DraftSource::Env(var.as_str().unwrap_or_default().to_owned()),
        });
    stored.chain(env).collect()
}

#[cfg(test)]
#[path = "mcp_draft_tests.rs"]
mod tests;
