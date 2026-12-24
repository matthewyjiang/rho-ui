//! A hook of a hooks file as Settings' Add and Edit form holds it, and the
//! `rho/hooks/config/set` put it makes ([`HookDraft::write`]).
//!
//! The form owns a hook's event (`on`), its tools, its command, its timeout
//! and the variables it may read (`env`). Every other key it has, its
//! `enabled` and any a newer rho reads, stays as it was.

use rho_protocol::{HookConfigEntry, HookEvent, HooksConfigScope};
use serde_json::{Map, Value};

use crate::Enablement;

/// The keys the form owns, but `on` and `tools` of a hook on an event
/// this rho-ui doesn't know ([`owns`]).
const OWNED: [&str; 5] = ["on", "tools", "command", "timeout", "env"];

/// rho's longest timeout, in milliseconds (`MAX_HOOK_TIMEOUT`, ten
/// minutes).
const MAX_TIMEOUT_MS: u64 = 600_000;

/// The unit a timeout is typed in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimeUnit {
    /// Milliseconds, `ms`.
    Milliseconds,
    /// Seconds, `s`.
    #[default]
    Seconds,
    /// Minutes, `m`.
    Minutes,
}

impl TimeUnit {
    /// Every unit, shortest first.
    pub const ALL: [Self; 3] = [Self::Milliseconds, Self::Seconds, Self::Minutes];

    /// `ms` as an amount of the largest unit that holds it whole.
    pub fn whole(ms: u64) -> (u64, Self) {
        let unit = Self::ALL
            .into_iter()
            .rev()
            .find(|unit| ms.is_multiple_of(unit.millis()))
            .unwrap_or(Self::Milliseconds);
        (ms / unit.millis(), unit)
    }

    fn millis(self) -> u64 {
        match self {
            Self::Milliseconds => 1,
            Self::Seconds => 1_000,
            Self::Minutes => 60_000,
        }
    }

    /// Its suffix in a hooks file's `timeout`, as rho reads durations.
    fn suffix(self) -> &'static str {
        match self {
            Self::Milliseconds => "ms",
            Self::Seconds => "s",
            Self::Minutes => "m",
        }
    }
}

/// A hook as the form holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HookDraft {
    /// Its `id`, which tells it from the file's other hooks.
    pub id: String,
    /// The event that runs it.
    pub event: HookEvent,
    /// The tools whose events run it, separated by commas or spaces; empty
    /// for every tool. Only tool events take them.
    pub tools: String,
    /// The program and its arguments, split as a shell would.
    pub command: String,
    /// How long it may run, in [`Self::unit`]s.
    pub timeout: String,
    /// The unit of [`Self::timeout`].
    pub unit: TimeUnit,
    /// The names of rho's environment variables it may read, separated by
    /// commas or spaces.
    pub env: String,
    /// Its other keys, as they were.
    rest: Map<String, Value>,
    /// The hook it edits, as it was read: a save refuses to write over
    /// another.
    origin: Option<HookConfigEntry>,
}

impl Default for HookDraft {
    fn default() -> Self {
        Self {
            id: String::new(),
            event: HookEvent::BeforeToolUse,
            tools: String::new(),
            command: String::new(),
            timeout: "30".to_owned(),
            unit: TimeUnit::Seconds,
            env: String::new(),
            rest: Map::new(),
            origin: None,
        }
    }
}

/// What a draft lacks before it can be saved, each for the form to put by
/// its field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HookProblem {
    /// It has no name.
    IdMissing,
    /// Not ASCII letters, digits, `-`, `_` and `.`.
    IdInvalid,
    /// Another hook of its file has it.
    IdTaken,
    /// A tool pattern rho doesn't read: a `*` anywhere but at its end.
    ToolInvalid(String),
    /// It has no command.
    CommandMissing,
    /// A backslash the command's split would drop, as in an unquoted
    /// Windows path: `C:\Tools\hook.exe` splits to `C:Toolshook.exe`.
    CommandBackslash,
    /// The command doesn't split, and why: an unclosed quote.
    CommandUnsplit(String),
    /// A project's hook names its program by a bare name, which rho
    /// refuses: a project could shadow any program on the `PATH`.
    CommandNotByPath,
    /// Not a whole number above zero.
    TimeoutInvalid,
    /// Longer than rho lets a hook run.
    TimeoutTooLong,
    /// A variable written as a name/value pair, which rho refuses.
    VariableInvalid(String),
}

impl HookDraft {
    /// The draft of `entry`, as `rho/hooks/config/get` gave it.
    pub fn from_entry(entry: &HookConfigEntry) -> Self {
        let value = &entry.value;
        let words = |key: &str| strings(value.get(key));
        let event = value
            .get("on")
            .and_then(|on| serde_json::from_value(on.clone()).ok())
            .unwrap_or(HookEvent::Unknown);
        let command = words("command");
        let raw_timeout = value.get("timeout").and_then(Value::as_str).unwrap_or("");
        let (timeout, unit) =
            timeout_of(raw_timeout).unwrap_or_else(|| (raw_timeout.to_owned(), TimeUnit::Seconds));
        let rest = match value {
            Value::Object(fields) => fields
                .iter()
                .filter(|(key, _)| !owns(event, key))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            _ => Map::new(),
        };
        Self {
            id: entry.id.clone(),
            event,
            tools: words("tools").join(", "),
            command: shell_words::join(&command),
            timeout,
            unit,
            env: words("env").join(", "),
            rest,
            origin: Some(entry.clone()),
        }
    }

    /// The hook it edits, as it was read; `None` for a new one.
    pub(crate) fn origin(&self) -> Option<&HookConfigEntry> {
        self.origin.as_ref()
    }

    /// Whether it adds a hook, rather than editing one it was read from.
    pub fn is_new(&self) -> bool {
        self.origin.is_none()
    }

    /// Whether its file runs it: `enabled = false` turns it off whatever
    /// the file's own standing.
    pub fn enablement(&self) -> Enablement {
        Enablement::from(self.rest.get("enabled") != Some(&Value::Bool(false)))
    }

    /// What it lacks to go in `file`, `taken` saying whether another hook
    /// there has a name.
    pub fn problems(
        &self,
        file: &HooksConfigScope,
        taken: impl Fn(&str) -> bool,
    ) -> Vec<HookProblem> {
        let mut problems = Vec::new();
        let id = self.id.trim();
        if id.is_empty() {
            problems.push(HookProblem::IdMissing);
        } else if !is_id(id) {
            problems.push(HookProblem::IdInvalid);
        } else if taken(id) {
            problems.push(HookProblem::IdTaken);
        }
        if takes_tools(self.event) {
            problems.extend(
                list(&self.tools)
                    .into_iter()
                    .find(|tool| tool.find('*').is_some_and(|at| at + 1 != tool.len()))
                    .map(|tool| HookProblem::ToolInvalid(tool.to_owned())),
            );
        }
        match shell_words::split(&self.command) {
            Ok(words) => match words.first() {
                None => problems.push(HookProblem::CommandMissing),
                Some(_) if drops_backslash(&self.command) => {
                    problems.push(HookProblem::CommandBackslash);
                }
                Some(program)
                    if matches!(file, HooksConfigScope::Project { .. }) && !by_path(program) =>
                {
                    problems.push(HookProblem::CommandNotByPath);
                }
                Some(_) => {}
            },
            Err(error) => problems.push(HookProblem::CommandUnsplit(error.to_string())),
        }
        match self.timeout_ms() {
            None => problems.push(HookProblem::TimeoutInvalid),
            Some(ms) if ms > MAX_TIMEOUT_MS => problems.push(HookProblem::TimeoutTooLong),
            Some(_) => {}
        }
        problems.extend(
            list(&self.env)
                .into_iter()
                .find(|name| name.contains('='))
                .map(|name| HookProblem::VariableInvalid(name.to_owned())),
        );
        problems
    }

    /// The hook's value for a put to `file`, without its `id`.
    ///
    /// # Errors
    ///
    /// What it lacks, but for a taken name: the form says so first.
    pub(crate) fn write(&self, file: &HooksConfigScope) -> Result<Value, Vec<HookProblem>> {
        let problems = self.problems(file, |_| false);
        if !problems.is_empty() {
            return Err(problems);
        }
        // The keys it doesn't own first, which a known event then
        // overrides: a hook read on an unknown one may hold `on` and
        // `tools` there.
        let mut fields = self.rest.clone();
        // On is the hook without the key, which rho leaves out too.
        if fields.get("enabled") == Some(&Value::Bool(true)) {
            fields.remove("enabled");
        }
        if self.event != HookEvent::Unknown {
            fields.remove("tools");
            let on = serde_json::to_value(self.event).unwrap_or(Value::Null);
            fields.insert("on".into(), on);
            let tools = list(&self.tools);
            if takes_tools(self.event) && !tools.is_empty() {
                fields.insert("tools".into(), tools.into());
            }
        }
        let command = shell_words::split(&self.command)
            .map_err(|error| vec![HookProblem::CommandUnsplit(error.to_string())])?;
        fields.insert("command".into(), command.into());
        let timeout = format!("{}{}", self.timeout.trim(), self.unit.suffix());
        fields.insert("timeout".into(), timeout.into());
        let env = list(&self.env);
        if env.is_empty() {
            fields.remove("env");
        } else {
            fields.insert("env".into(), env.into());
        }
        Ok(Value::Object(fields))
    }

    /// Its timeout in milliseconds, if it's a whole number above zero.
    fn timeout_ms(&self) -> Option<u64> {
        let amount: u64 = self.timeout.trim().parse().ok()?;
        (amount > 0).then(|| amount.saturating_mul(self.unit.millis()))
    }
}

/// A name for the hook running `command`: its program's, without its
/// folder and extension, in the characters a hook's name takes.
pub fn suggested_id(command: &str) -> String {
    let program = shell_words::split(command)
        .ok()
        .and_then(|words| words.into_iter().next())
        .unwrap_or_default();
    let file = program.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = file.split_once('.').map_or(file, |(stem, _)| stem);
    stem.chars()
        .map(|it| if is_id_char(it) { it } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_owned()
}

/// Whether `event` passes a tool, so a hook on it can name tools.
pub fn takes_tools(event: HookEvent) -> bool {
    matches!(event, HookEvent::BeforeToolUse | HookEvent::AfterToolUse)
}

/// Whether the form owns `key` of a hook on `event`: on an event this
/// rho-ui doesn't know, `on` and `tools` stay as written, since the form
/// can't say whether that event takes tools.
fn owns(event: HookEvent, key: &str) -> bool {
    OWNED.contains(&key) && !(event == HookEvent::Unknown && matches!(key, "on" | "tools"))
}

/// Whether `command`, split as a shell would, drops a backslash before a
/// letter, digit or `.`, which no one escapes on purpose: an unquoted
/// Windows path, as `C:\Tools\hook.exe`. A backslash in quotes, or one
/// escaping a backslash, a quote or a space, is meant.
pub(crate) fn drops_backslash(command: &str) -> bool {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Quote {
        None,
        Single,
        Double,
    }
    let mut quote = Quote::None;
    let mut chars = command.chars();
    while let Some(it) = chars.next() {
        match (quote, it) {
            (Quote::Single, '\'') | (Quote::Double, '"') => quote = Quote::None,
            (Quote::None, '\'') => quote = Quote::Single,
            (Quote::None, '"') => quote = Quote::Double,
            (Quote::None, '\\') => {
                if chars
                    .next()
                    .is_some_and(|next| next.is_ascii_alphanumeric() || next == '.')
                {
                    return true;
                }
            }
            // In double quotes a backslash escapes only these, and stays
            // before anything else.
            (Quote::Double, '\\')
                if chars
                    .clone()
                    .next()
                    .is_some_and(|next| "\"\\$`".contains(next)) =>
            {
                chars.next();
            }
            _ => {}
        }
    }
    false
}

/// Whether a program is named by a path, as a project's hook must name it.
fn by_path(program: &str) -> bool {
    program.contains('/') || program.contains('\\')
}

fn is_id_char(it: char) -> bool {
    it.is_ascii_alphanumeric() || matches!(it, '-' | '_' | '.')
}

/// Whether `id` is a hook's name: ASCII letters, digits, `-`, `_`, `.`.
fn is_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(is_id_char)
}

/// The items of a list typed with commas or spaces.
fn list(text: &str) -> Vec<&str> {
    text.split(|it: char| it == ',' || it.is_whitespace())
        .filter(|it| !it.is_empty())
        .collect()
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

/// A hooks file's `timeout`, such as `30s`, `1m 30s` or `500ms`, in
/// milliseconds; `None` for one this doesn't read.
pub(crate) fn timeout_millis(raw: &str) -> Option<u64> {
    let mut total: u64 = 0;
    let mut rest = raw.trim();
    if rest.is_empty() {
        return None;
    }
    while !rest.is_empty() {
        let digits = rest
            .find(|it: char| !it.is_ascii_digit())
            .unwrap_or(rest.len());
        let amount: u64 = rest[..digits].parse().ok()?;
        rest = rest[digits..].trim_start();
        let letters = rest
            .find(|it: char| !it.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let unit = match &rest[..letters] {
            "ms" | "msec" | "millis" => TimeUnit::Milliseconds,
            "s" | "sec" | "secs" | "second" | "seconds" => TimeUnit::Seconds,
            "m" | "min" | "mins" | "minute" | "minutes" => TimeUnit::Minutes,
            _ => return None,
        };
        rest = rest[letters..].trim_start();
        total = total.checked_add(amount.checked_mul(unit.millis())?)?;
    }
    Some(total)
}

/// A hooks file's `timeout` as an amount of the largest unit that holds it
/// whole; `None` for one this doesn't read, which the form then shows as
/// written.
fn timeout_of(raw: &str) -> Option<(String, TimeUnit)> {
    let (amount, unit) = TimeUnit::whole(timeout_millis(raw)?);
    Some((amount.to_string(), unit))
}

#[cfg(test)]
#[path = "hook_draft_tests.rs"]
mod tests;
