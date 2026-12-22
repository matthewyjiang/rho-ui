//! A forge of `config.toml` (`[forges]`) as Settings' Add and Edit form
//! holds it, and the `rho/config/table/set` put it makes
//! ([`ForgeDraft::write`]).
//!
//! The form owns the host, `gh`, `command` and `env_from_env`. Every other
//! field, which a newer rho may read, stays as it was. An adapter's
//! variables are names alone: their values stay in the login environment
//! of the machine that runs it.

use std::fmt;

use rho_protocol::TableEntry;
use serde_json::{Map, Value};

use crate::hook_draft::drops_backslash;

/// The host rho serves itself, whose entry takes only a `gh`.
const GITHUB: &str = "github.com";

/// The fields the form owns; every other one is kept as it was.
const OWNED: [&str; 3] = ["gh", "command", "env_from_env"];

/// What serves a forge's host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ForgeServer {
    /// GitHub's CLI, for a GitHub Enterprise host or github.com.
    #[default]
    Gh,
    /// An adapter, a program that connects another forge.
    Adapter,
}

/// A variable an adapter gets from its machine's login environment.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ForgeVariable {
    /// Its name as the adapter sees it.
    pub name: String,
    /// Its name in the login environment; empty for the same one.
    pub source: String,
}

/// Leaves out both names: one typed as `TOKEN=value` holds a secret.
impl fmt::Debug for ForgeVariable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ForgeVariable")
            .finish_non_exhaustive()
    }
}

/// A forge as the form holds it.
#[derive(Clone, PartialEq, Eq)]
pub struct ForgeDraft {
    /// The host it serves, or a URL there ([`forge_host`]).
    pub host: String,
    /// Which of [`Self::gh`] and [`Self::command`] was picked; github.com
    /// takes only `gh` ([`Self::served_by`]).
    pub server: ForgeServer,
    /// The `gh` to run: a name, or a path.
    pub gh: String,
    /// The adapter and its arguments, split as a shell would.
    pub command: String,
    /// The variables the adapter gets.
    pub variables: Vec<ForgeVariable>,
    /// The entry's other fields, as they were.
    rest: Map<String, Value>,
    /// The entry it edits, as it was read: a save refuses to write over
    /// another.
    origin: Option<TableEntry>,
}

impl Default for ForgeDraft {
    fn default() -> Self {
        Self {
            host: String::new(),
            server: ForgeServer::Gh,
            gh: "gh".to_owned(),
            command: String::new(),
            variables: Vec::new(),
            rest: Map::new(),
            origin: None,
        }
    }
}

/// Leaves out the command, whose arguments no log may hold, and a host
/// still typed as a URL, which may hold a password.
impl fmt::Debug for ForgeDraft {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ForgeDraft")
            .field("host", &Some(&self.host).filter(|host| is_host(host)))
            .field("server", &self.server)
            .finish_non_exhaustive()
    }
}

/// What a draft lacks before it can be saved, each for the form to put by
/// its field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForgeProblem {
    /// It has no host.
    HostMissing,
    /// Not a host alone: it has a port or a path, or a character no host
    /// has.
    HostInvalid,
    /// Another entry of `config.toml` serves it.
    HostTaken,
    /// It runs `gh`, and names none.
    GhMissing,
    /// Its `gh` is a relative path, or more than a program.
    GhInvalid,
    /// It runs an adapter, and has no command.
    CommandMissing,
    /// A backslash the command's split would drop, as in an unquoted
    /// Windows path.
    CommandBackslash,
    /// The command doesn't split, and why: an unclosed quote.
    CommandUnsplit(String),
    /// The command's program is a relative path, which a repository could
    /// supply.
    CommandRelative,
    /// Variable `n` has no name.
    VariableUnnamed(usize),
    /// Variable `n` has a name, here or in the login environment, that no
    /// variable can have, as one written with its value.
    VariableInvalid(usize),
    /// An earlier variable has the name of variable `n`.
    VariableRepeated(usize),
}

/// The host `text` names, as `[forges]` keys it: in lowercase, and from a
/// URL, the host in it.
pub fn forge_host(text: &str) -> String {
    let text = text.trim();
    let of_url = text
        .contains("://")
        .then(|| url::Url::parse(text).ok()?.host_str().map(str::to_owned))
        .flatten();
    of_url.unwrap_or_else(|| text.to_owned()).to_lowercase()
}

/// Whether an adapter may serve `host`: not github.com, which rho serves
/// itself.
pub fn takes_adapter(host: &str) -> bool {
    host != GITHUB
}

impl ForgeDraft {
    /// A new forge for `host`, served by the `gh` a terminal there runs.
    pub fn for_host(host: &str) -> Self {
        Self {
            host: host.to_owned(),
            ..Self::default()
        }
    }

    /// The draft of `entry` of the `forges` table; `None` for one the form
    /// can't show, as a hand edit or a newer rho may leave.
    pub fn from_entry(entry: &TableEntry) -> Option<Self> {
        let fields = entry.value.as_object()?;
        let variables = match fields.get("env_from_env") {
            None => Vec::new(),
            Some(named) => named
                .as_object()?
                .iter()
                .map(|(name, source)| {
                    let source = source.as_str().filter(|source| fits_field(source))?;
                    fits_field(name).then(|| ForgeVariable {
                        name: name.clone(),
                        source: source.to_owned(),
                    })
                })
                .collect::<Option<_>>()?,
        };
        let mut draft = Self {
            host: entry.key.clone(),
            variables,
            rest: fields
                .iter()
                .filter(|(key, _)| !OWNED.contains(&key.as_str()))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            origin: Some(entry.clone()),
            ..Self::default()
        };
        match (fields.get("gh"), fields.get("command")) {
            // The form shows variables only for an adapter, and rho takes
            // them only for one.
            (Some(gh), None) if draft.variables.is_empty() => gh
                .as_str()
                .filter(|gh| fits_field(gh))?
                .clone_into(&mut draft.gh),
            // It shows no command for github.com.
            (None, Some(command)) if takes_adapter(&forge_host(&entry.key)) => {
                let words = command
                    .as_array()?
                    .iter()
                    .map(|word| word.as_str().filter(|word| fits_field(word)))
                    .collect::<Option<Vec<_>>>()?;
                draft.server = ForgeServer::Adapter;
                draft.command = shell_words::join(words);
            }
            _ => return None,
        }
        Some(draft)
    }

    /// The entry it edits, as it was read; `None` for a new one.
    pub fn origin(&self) -> Option<&TableEntry> {
        self.origin.as_ref()
    }

    /// Whether it adds a forge, rather than editing one it was read from.
    pub fn is_new(&self) -> bool {
        self.origin.is_none()
    }

    /// What serves its host: what was picked, but for github.com, which
    /// takes no adapter.
    pub fn served_by(&self) -> ForgeServer {
        if takes_adapter(&forge_host(&self.host)) {
            self.server
        } else {
            ForgeServer::Gh
        }
    }

    /// What it lacks, `taken` saying whether `config.toml` has an entry for
    /// a host. The entry it edits is its own.
    pub fn problems(&self, taken: impl Fn(&str) -> bool) -> Vec<ForgeProblem> {
        let mut problems = Vec::new();
        let host = forge_host(&self.host);
        let own = self.origin.as_ref().is_some_and(|entry| entry.key == host);
        if host.is_empty() {
            problems.push(ForgeProblem::HostMissing);
        } else if !is_host(&host) {
            problems.push(ForgeProblem::HostInvalid);
        } else if !own && taken(&host) {
            problems.push(ForgeProblem::HostTaken);
        }
        match self.served_by() {
            ForgeServer::Gh => match self.gh.trim() {
                "" => problems.push(ForgeProblem::GhMissing),
                gh if !is_program(gh) => problems.push(ForgeProblem::GhInvalid),
                _ => {}
            },
            ForgeServer::Adapter => {
                problems.extend(self.command().err());
                problems.extend(self.variable_problems());
            }
        }
        problems
    }

    /// The adapter and its arguments, or what is wrong with them.
    fn command(&self) -> Result<Vec<String>, ForgeProblem> {
        let words = shell_words::split(&self.command)
            .map_err(|error| ForgeProblem::CommandUnsplit(error.to_string()))?;
        match words.first() {
            None => Err(ForgeProblem::CommandMissing),
            Some(_) if drops_backslash(&self.command) => Err(ForgeProblem::CommandBackslash),
            Some(program) if !is_program(program) => Err(ForgeProblem::CommandRelative),
            Some(_) => Ok(words),
        }
    }

    fn variable_problems(&self) -> impl Iterator<Item = ForgeProblem> + '_ {
        self.variables.iter().enumerate().filter_map(|(ix, it)| {
            let name = it.name.trim();
            let earlier = &self.variables[..ix];
            if name.is_empty() {
                Some(ForgeProblem::VariableUnnamed(ix))
            } else if !is_variable(name) || !is_variable(it.source.trim()) {
                Some(ForgeProblem::VariableInvalid(ix))
            } else if earlier.iter().any(|it| it.name.trim() == name) {
                Some(ForgeProblem::VariableRepeated(ix))
            } else {
                None
            }
        })
    }

    /// The entry a save puts, whole.
    ///
    /// # Errors
    ///
    /// What it lacks, but for a taken host: a save checks that against the
    /// table it writes to.
    pub(crate) fn write(&self) -> Result<TableEntry, Vec<ForgeProblem>> {
        let problems = self.problems(|_| false);
        if !problems.is_empty() {
            return Err(problems);
        }
        let mut fields = self.rest.clone();
        match self.served_by() {
            ForgeServer::Gh => {
                fields.insert("gh".into(), self.gh.trim().into());
            }
            ForgeServer::Adapter => {
                let command = self.command().map_err(|problem| vec![problem])?;
                fields.insert("command".into(), command.into());
                let named: Map<String, Value> = self
                    .variables
                    .iter()
                    .map(|it| {
                        let name = it.name.trim();
                        let source = match it.source.trim() {
                            "" => name,
                            source => source,
                        };
                        (name.to_owned(), source.into())
                    })
                    .collect();
                if !named.is_empty() {
                    fields.insert("env_from_env".into(), named.into());
                }
            }
        }
        Ok(TableEntry::new(forge_host(&self.host), fields.into()))
    }
}

/// Whether rho takes `host` as a forge's key.
fn is_host(host: &str) -> bool {
    let edge = |it: char| matches!(it, '.' | '-');
    host.chars()
        .all(|it| it.is_ascii_lowercase() || it.is_ascii_digit() || matches!(it, '.' | '-' | '_'))
        && !host.starts_with(edge)
        && !host.ends_with(edge)
}

/// Whether rho may take `program`, on a machine of either system: an
/// absolute path, one from the home, or a bare name.
fn is_program(program: &str) -> bool {
    let separator = |it: char| matches!(it, '/' | '\\');
    let in_home = program
        .strip_prefix("~")
        .is_some_and(|rest| rest.starts_with(separator) && rest.len() > 1);
    let on_drive = matches!(
        program.as_bytes(),
        [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic()
    );
    let named = !program.starts_with(['-', '.'])
        && program
            .chars()
            .all(|it| it.is_ascii_alphanumeric() || matches!(it, '.' | '-' | '_' | '+'));
    program.starts_with(separator) || in_home || on_drive || named
}

/// Whether a one-line field holds `text` as it is: it drops a tab or a line
/// break, which a save would then drop too.
fn fits_field(text: &str) -> bool {
    !text.contains(['\t', '\n', '\r'])
}

/// Whether a variable can have `name`; an empty one is for its form to
/// judge.
fn is_variable(name: &str) -> bool {
    !name.contains(|it: char| it == '=' || it.is_whitespace() || it == '\0')
}

#[cfg(test)]
#[path = "forge_draft_tests.rs"]
mod tests;
