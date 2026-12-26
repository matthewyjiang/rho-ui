//! A hooks file's text as its hooks, checked as rho's loader checks them
//! (`hooks/config.rs`) as far as the tests need, with its words: schema
//! version 1, the keys a hook takes, a known event, tools only on a tool
//! event, a command, a project's program by path, a timeout above zero and
//! at most ten minutes, variables without values, and no name twice.
//!
//! It reads a timeout with the form's own parser
//! ([`crate::hook_draft::timeout_millis`]), so a duration the form misreads
//! the fake misreads alike: no test here catches the form disagreeing with
//! rho's `humantime` on duration syntax.

use rho_protocol::{HookConfigEntry, HookEvent};
use serde_json::{Map, Value};

use super::{Programs, Whose};
use crate::hook_draft::{takes_tools, timeout_millis};

/// The keys a hook's table takes.
const KEYS: [&str; 7] = ["id", "on", "tools", "command", "timeout", "env", "enabled"];

/// rho's `MAX_HOOK_TIMEOUT`.
const MAX_TIMEOUT_MS: u64 = 600_000;

/// The hooks of a file's `text`, in file order; none without a file.
/// `Err` says why it doesn't parse, as `rho/hooks/config/get` would.
pub(super) fn entries(text: Option<&str>) -> Result<Vec<HookConfigEntry>, String> {
    let Some(text) = text else {
        return Ok(Vec::new());
    };
    let root: toml::Value = toml::from_str(text).map_err(|error| error.message().to_owned())?;
    let root = serde_json::to_value(root).map_err(|error| error.to_string())?;
    let Some(hooks) = root.get("hook") else {
        return Ok(Vec::new());
    };
    let Value::Array(hooks) = hooks else {
        return Err("`hook` is not an array of tables".to_owned());
    };
    hooks
        .iter()
        .map(|hook| {
            let Value::Object(fields) = hook else {
                return Err("`hook` is not an array of tables".to_owned());
            };
            let Some(Value::String(id)) = fields.get("id") else {
                return Err("a hook has no string `id`".to_owned());
            };
            let value: Map<String, Value> = fields
                .iter()
                .filter(|(key, _)| *key != "id")
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            Ok(HookConfigEntry::new(id.clone(), Value::Object(value)))
        })
        .collect()
}

/// What a session loads of a hooks file.
#[derive(Default)]
pub(super) struct Loads {
    pub(super) hooks: Vec<HookConfigEntry>,
    /// The entries it skips, with something wrong in each.
    pub(super) wrong: Vec<Wrong>,
}

/// An entry of a hooks file that doesn't run.
pub(super) struct Wrong {
    pub(super) id: String,
    /// What is wrong, naming the entry.
    pub(super) error: String,
    pub(super) may_block: bool,
}

/// `whose` file `text` as a session loads it: its schema `version`, which
/// rho requires be 1, then its hooks, each by itself. `Err` says why none
/// of it would load.
pub(super) fn loads(text: &str, whose: Whose<'_>, programs: Programs) -> Result<Loads, String> {
    let root: toml::Value = toml::from_str(text).map_err(|error| error.message().to_owned())?;
    match root.get("version").and_then(toml::Value::as_integer) {
        Some(1) => {}
        Some(version) => return Err(format!("unsupported hooks schema version {version}")),
        None => return Err("missing field `version`".to_owned()),
    }
    let mut loads = Loads::default();
    for hook in entries(Some(text))? {
        match entry(&hook, &loads.hooks, whose, programs) {
            Ok(()) => loads.hooks.push(hook),
            Err(error) => loads.wrong.push(Wrong {
                error,
                may_block: may_block(&hook.value),
                id: hook.id,
            }),
        }
    }
    Ok(loads)
}

/// Whether a wrong entry blocks tools, or may: one on an event nobody
/// knows might.
fn may_block(value: &Value) -> bool {
    value.get("enabled") != Some(&Value::Bool(false))
        && matches!(event(value), HookEvent::BeforeToolUse | HookEvent::Unknown)
}

/// Why rho wouldn't write `hooks` to `whose` file, if it wouldn't: it
/// writes none with a wrong entry, but for one that `stays` as it was.
pub(super) fn file(
    hooks: &[HookConfigEntry],
    stays: impl Fn(&HookConfigEntry) -> bool,
    whose: Whose<'_>,
    programs: Programs,
) -> Result<(), String> {
    (hooks.iter().enumerate())
        .filter(|(_, hook)| !stays(hook))
        .try_for_each(|(ix, hook)| entry(hook, &hooks[..ix], whose, programs))
}

/// What is wrong with `hook`, after the hooks `before` it, if anything.
fn entry(
    hook: &HookConfigEntry,
    before: &[HookConfigEntry],
    whose: Whose<'_>,
    programs: Programs,
) -> Result<(), String> {
    let id = &hook.id;
    if before.iter().any(|it| it.id == *id) {
        return Err(format!(
            "hook '{id}': field 'id': duplicate hook ID in this file"
        ));
    }
    let lacks = |key: &&str| hook.value.get(*key).is_none();
    if let Some(key) = ["on", "command", "timeout"].into_iter().find(lacks) {
        return Err(format!("hook '{id}': missing field `{key}`"));
    }
    match hook_error(hook, whose, programs) {
        Some((field, message)) => Err(format!("hook '{id}': field '{field}': {message}")),
        None => Ok(()),
    }
}

/// The field of `hook` rho would refuse, and why.
fn hook_error(
    hook: &HookConfigEntry,
    whose: Whose<'_>,
    programs: Programs,
) -> Option<(&'static str, String)> {
    let value = &hook.value;
    let fields = value.as_object()?;
    if let Some(key) = fields.keys().find(|key| !KEYS.contains(&key.as_str())) {
        return Some(("id", format!("unknown field `{key}`")));
    }
    if !hook
        .id
        .chars()
        .all(|it| it.is_ascii_alphanumeric() || matches!(it, '-' | '_' | '.'))
        || hook.id.is_empty()
    {
        let said = "hook ID may contain only ASCII letters, digits, '-', '_', and '.'";
        return Some(("id", said.to_owned()));
    }
    let event = event(value);
    if event == HookEvent::Unknown {
        return Some(("on", "unknown event".to_owned()));
    }
    if fields.contains_key("tools") && !takes_tools(event) {
        return Some(("tools", "this event has no tool to match".to_owned()));
    }
    let command = strings(value.get("command"));
    let Some(program) = command.first() else {
        return Some(("command", "command argv is empty".to_owned()));
    };
    let by_path = program.contains('/') || program.contains('\\');
    if matches!(whose, Whose::Project(_)) && !by_path {
        return Some((
            "command",
            format!(
                "project hooks must name a program by path, not a bare PATH name like \
                 '{program}'; use './relative/path' or an absolute path"
            ),
        ));
    }
    if programs == Programs::Missing && program.starts_with("/nonexistent/") {
        return Some((
            "command",
            format!("hook program '{program}' does not exist"),
        ));
    }
    let timeout = value.get("timeout").and_then(Value::as_str).unwrap_or("");
    match timeout_millis(timeout) {
        None | Some(0) => return Some(("timeout", format!("invalid duration: {timeout}"))),
        Some(ms) if ms > MAX_TIMEOUT_MS => {
            let said = format!("timeout {timeout} exceeds the 600 second maximum");
            return Some(("timeout", said));
        }
        Some(_) => {}
    }
    if let Some(name) = strings(value.get("env"))
        .into_iter()
        .find(|it| it.contains('='))
    {
        let said = format!("'{name}' is a name/value pair; list only variable names");
        return Some(("env", said));
    }
    None
}

/// The event a hook's `on` names.
pub(super) fn event(value: &Value) -> HookEvent {
    value
        .get("on")
        .and_then(|on| serde_json::from_value(on.clone()).ok())
        .unwrap_or(HookEvent::Unknown)
}

/// The strings of a JSON array.
pub(super) fn strings(value: Option<&Value>) -> Vec<&str> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// `hooks` as a hooks file's text.
pub(super) fn render(hooks: &[HookConfigEntry]) -> String {
    let tables: Vec<Value> = hooks
        .iter()
        .map(|hook| {
            let mut table = Map::new();
            table.insert("id".to_owned(), Value::String(hook.id.clone()));
            if let Value::Object(fields) = &hook.value {
                table.extend(fields.clone());
            }
            Value::Object(table)
        })
        .collect();
    let mut root = Map::new();
    root.insert("version".to_owned(), Value::from(1));
    root.insert("hook".to_owned(), Value::Array(tables));
    toml::to_string(&Value::Object(root)).unwrap_or_default()
}
