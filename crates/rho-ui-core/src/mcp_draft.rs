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

use rho_protocol::{
    McpProbeDraft, McpProbeSecret, McpSecret, McpSecretKind, McpSecretSlot, McpServerEntry,
    SecretSource,
};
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

/// A server as the form holds it. It writes the command or the URL, as
/// [`Self::runs`] says; its values are the command's environment
/// variables or the URL's headers.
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
    /// The command's environment variables, or the URL's headers.
    pub values: Vec<DraftValue>,
    /// The entry's other fields, as they were.
    rest: Map<String, Value>,
    /// The entry it edits, as it was read: a save refuses to write over
    /// another one.
    origin: Option<McpServerEntry>,
    /// The entries saves before sent, whose answers were lost.
    sent: Vec<McpServerEntry>,
    /// Stored secrets that a save before stopped reading, and may not have
    /// deleted.
    dropped: Vec<String>,
    /// Its literals of a kind this rho-ui doesn't know, which a newer rho
    /// may send: kept as they are, as the form can't show them.
    unknown: Vec<McpSecretSlot>,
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

impl Write {
    /// The entry of server `identity` that it makes.
    pub(crate) fn entry(&self, identity: &str) -> McpServerEntry {
        let slots = self.secrets.iter().map(|it| it.slot.clone()).collect();
        McpServerEntry::new(identity.to_owned(), self.value.clone(), slots, None)
    }
}

/// Whether two entries are the same server's and the same, whatever order
/// their literals are named in.
pub(crate) fn same(a: &McpServerEntry, b: &McpServerEntry) -> bool {
    a.identity == b.identity
        && a.value == b.value
        && a.secrets.len() == b.secrets.len()
        && a.secrets.iter().all(|slot| b.secrets.contains(slot))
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
        let (kind, from_secret, from_env) = runs.keys();
        draft.values = values(value, from_secret, from_env);
        for slot in &entry.secrets {
            match slot.kind {
                it if it == kind => draft.values.push(DraftValue {
                    name: slot.name.clone(),
                    source: DraftSource::Kept,
                }),
                // The other transport's, which its entry can't hold.
                McpSecretKind::Env | McpSecretKind::Header => {}
                _ => draft.unknown.push(slot.clone()),
            }
        }
        draft.origin = Some(entry.clone());
        if let Value::Object(fields) = value {
            draft.rest = fields
                .iter()
                .filter(|(key, _)| !OWNED.contains(&key.as_str()))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
        }
        draft
    }

    /// The entry it edits, as it was read.
    pub(crate) fn origin(&self) -> Option<&McpServerEntry> {
        self.origin.as_ref()
    }

    /// The answer to a save that wrote `sent` was lost: if its entry is
    /// there, it is this one's to go over.
    pub fn may_have_landed(&mut self, sent: &Self) {
        if let Ok(write) = sent.write() {
            self.sent.push(write.entry(sent.identity.trim()));
        }
    }

    /// Whether `entry` is the one it edits, as it was read, or one that a
    /// save of its own left.
    pub(crate) fn owns(&self, entry: &McpServerEntry) -> bool {
        let mut own = self.origin.iter().chain(&self.sent);
        own.any(|it| same(it, entry))
    }

    /// The same once the entry it writes is in `config.toml`, for the next
    /// save to go over.
    #[must_use]
    pub fn landed(mut self) -> Self {
        if let Ok(write) = self.write() {
            self.origin = Some(write.entry(self.identity.trim()));
            self.dropped = write.delete;
        }
        self
    }

    /// What it lacks, `taken` saying whether another server has a name.
    pub fn problems(&self, taken: impl Fn(&str) -> bool) -> Vec<DraftProblem> {
        let identity = self.identity.trim();
        let mut problems = Vec::new();
        if identity.is_empty() {
            problems.push(DraftProblem::NameMissing);
        } else if !is_name(identity) {
            problems.push(DraftProblem::NameInvalid);
        } else if taken(identity) {
            problems.push(DraftProblem::NameTaken);
        }
        problems.extend(self.start_problems());
        problems
    }

    /// What it lacks to start, as Test connection starts it: everything
    /// [`Self::problems`] finds but a name.
    pub fn start_problems(&self) -> Vec<DraftProblem> {
        let mut problems = Vec::new();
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
                } else if !(starts_with_ignoring_case(url, "https://")
                    || starts_with_ignoring_case(url, "http://"))
                {
                    problems.push(DraftProblem::UrlNotHttp);
                }
            }
        }
        // Header names are the same whatever their case.
        let same = |a: &str, b: &str| match self.runs {
            McpRuns::Command => a == b,
            McpRuns::Url => a.eq_ignore_ascii_case(b),
        };
        for (ix, value) in self.values.iter().enumerate() {
            let name = value.name.trim();
            let earlier = &self.values[..ix];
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
            } else if earlier.iter().any(|it| same(it.name.trim(), name)) {
                problems.push(DraftProblem::ValueNameRepeated(ix));
            }
            if matches!(&value.source, DraftSource::Env(var) if var.trim().is_empty()) {
                problems.push(DraftProblem::EnvVarMissing(ix));
            }
        }
        problems
    }

    /// What saving it writes over the entry it edits, if any.
    ///
    /// # Errors
    ///
    /// What it lacks, but for a taken name: the form says so first.
    pub(crate) fn write(&self) -> Result<Write, Vec<DraftProblem>> {
        let problems = self.problems(|_| false);
        if !problems.is_empty() {
            return Err(problems);
        }
        self.entry()
    }

    /// What `rho/mcp/probe` starts to test it before it's saved: the entry
    /// a save writes, with the values typed for it, and the literals it
    /// keeps. A new server's name that is bad or that `taken` says another
    /// server has doesn't stop a test: it starts unnamed, so it reads no
    /// server's stored secrets but the ones typed. An edited one keeps its
    /// own name, and so its own stored secrets.
    ///
    /// # Errors
    ///
    /// What it lacks but a good name.
    pub(crate) fn probe(
        &self,
        taken: impl Fn(&str) -> bool,
    ) -> Result<McpProbeDraft, Vec<DraftProblem>> {
        let problems = self.start_problems();
        if !problems.is_empty() {
            return Err(problems);
        }
        // What a save would delete from the store doesn't matter to a test.
        let write = self.entry()?;
        let secrets = write
            .store
            .into_iter()
            .map(|(name, value)| McpProbeSecret::new(name, value))
            .collect();
        // Every secret an entry writes keeps a literal.
        let keep = write.secrets.into_iter().map(|it| it.slot).collect();
        let draft = McpProbeDraft::new(write.value)
            .with_secrets(secrets)
            .with_keep(keep);
        let identity = self.identity.trim();
        let own = self.origin.is_some();
        Ok(if is_name(identity) && (own || !taken(identity)) {
            draft.with_identity(identity)
        } else {
            draft
        })
    }

    /// The entry, the secrets it stores and those it deletes, as the
    /// fields hold them; it fails only on a command that doesn't split,
    /// which [`Self::start_problems`] catches first.
    fn entry(&self) -> Result<Write, Vec<DraftProblem>> {
        let mut fields = self.rest.clone();
        let (kind, from_secret, from_env) = self.runs.keys();
        match self.runs {
            McpRuns::Command => {
                let mut words = shell_words::split(&self.command)
                    .map_err(|it| vec![DraftProblem::CommandUnsplit(it.to_string())])?;
                if words.is_empty() {
                    return Err(vec![DraftProblem::CommandMissing]);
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
            }
            McpRuns::Url => {
                fields.insert("transport".into(), "streamable_http".into());
                fields.insert("url".into(), self.url.trim().into());
            }
        }
        let mut secrets: Vec<McpSecret> = self
            .unknown
            .iter()
            .map(|slot| McpSecret::new(slot.clone(), SecretSource::Keep))
            .collect();
        let (mut named, mut env, mut store) = (Vec::new(), Map::new(), Vec::new());
        for value in &self.values {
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
        let delete = self
            .origin
            .as_ref()
            .map_or_default(|entry| stored_names(&entry.value))
            .into_iter()
            .chain(self.dropped.iter().cloned())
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

impl McpRuns {
    /// The kind of its values' slots, and the keys naming them stored and
    /// read from the environment.
    fn keys(self) -> (McpSecretKind, &'static str, &'static str) {
        match self {
            Self::Command => (McpSecretKind::Env, "env_from_secret", "env_from_env"),
            Self::Url => (
                McpSecretKind::Header,
                "headers_from_secret",
                "headers_from_env",
            ),
        }
    }
}

fn starts_with_ignoring_case(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// The names of the stored secrets an entry reads.
pub fn stored_names(value: &Value) -> Vec<String> {
    ["env_from_secret", "headers_from_secret"]
        .iter()
        .flat_map(|key| strings(value.get(key)))
        .map(str::to_owned)
        .collect()
}

/// Whether `name` is ASCII letters, digits, `-` and `_`, as an identity
/// and a stored secret's name must be.
pub(crate) fn is_name(name: &str) -> bool {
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
