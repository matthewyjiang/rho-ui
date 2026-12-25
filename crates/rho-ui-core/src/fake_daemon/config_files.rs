//! The fake daemon's `config.toml` tables (`rho/config/table/*`): each its
//! own revision, a digest of what it holds, which a write must send back,
//! as rho's daemon checks them.

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};

use rho_protocol::{
    ConfigRevision, ConfigTable, ConfigTableGetResponse, ConfigTableSetParams, ErrorCode, RpcError,
    TableChange, TableEntry,
};
use serde_json::Value;

/// The revision of `content`: equal content, equal revision.
fn revision(content: &impl Hash) -> ConfigRevision {
    let mut hasher = DefaultHasher::new();
    content.hash(&mut hasher);
    ConfigRevision::new(format!("{:x}", hasher.finish()))
}

/// The program forge `entry` names: a `gh` or a `command`, not both.
pub(super) fn forge_program(entry: &Value) -> Option<&str> {
    match (entry.get("gh"), entry.get("command")) {
        (Some(gh), None) => gh.as_str(),
        (None, Some(command)) => command.get(0)?.as_str(),
        _ => None,
    }
}

/// Whether a daemon on Unix takes the program forge `entry` names.
fn names_program(entry: &Value) -> bool {
    forge_program(entry).is_some_and(|program| {
        program.starts_with('/') || program.starts_with("~/") || !program.contains(['/', '\\'])
    })
}

/// One table's entries, in order.
#[derive(Debug, Default)]
struct Table {
    entries: Vec<TableEntry>,
}

impl Table {
    fn revision(&self) -> ConfigRevision {
        let content: Vec<(&str, String)> = self
            .entries
            .iter()
            .map(|entry| (entry.key.as_str(), entry.value.to_string()))
            .collect();
        revision(&content)
    }
}

/// Sets `key` of `entries` to `value`.
fn put(entries: &mut Vec<TableEntry>, key: String, value: Value) {
    match entries.iter_mut().find(|entry| entry.key == key) {
        Some(entry) => entry.value = value,
        None => entries.push(TableEntry::new(key, value)),
    }
}

/// The fake's tables.
#[derive(Debug, Default)]
pub(super) struct FakeConfigFiles {
    tables: HashMap<ConfigTable, Table>,
    /// How many writes landed.
    pub(super) writes: usize,
    /// Why the file can't be read, if it can't.
    pub(super) unreadable: Option<String>,
}

impl FakeConfigFiles {
    fn table(&mut self, table: ConfigTable) -> &mut Table {
        self.tables.entry(table).or_default()
    }

    /// Answers `rho/config/table/get`.
    pub(super) fn get_table(&mut self, table: ConfigTable) -> ConfigTableGetResponse {
        let read = self.table(table);
        ConfigTableGetResponse::new(read.revision(), read.entries.clone())
    }

    /// Answers `rho/config/table/set`: every change, or none. A favorite
    /// that isn't `provider/model` is refused, as rho refuses it, and so are
    /// a forge whose program is no path or name of a Unix machine's, and
    /// Bedrock's entry with no region or profile rho takes.
    pub(super) fn set_table(
        &mut self,
        params: ConfigTableSetParams,
    ) -> Result<ConfigRevision, RpcError> {
        let table = params.table;
        let read = self.table(table);
        if params.revision != read.revision() {
            return Err(RpcError::new(
                ErrorCode::ConfigConflict,
                "the table changed since it was read",
            ));
        }
        let mut entries = read.entries.clone();
        for change in params.changes {
            match change {
                TableChange::Put { key, .. }
                    if table == ConfigTable::FavoriteModels && !key.contains('/') =>
                {
                    return Err(RpcError::new(
                        ErrorCode::InvalidParams,
                        format!("favorite {key} isn't provider/model"),
                    ));
                }
                TableChange::Put { key, value }
                    if table == ConfigTable::Forges && !names_program(&value) =>
                {
                    return Err(RpcError::new(
                        ErrorCode::InvalidParams,
                        format!(
                            "forges.\"{key}\": a forge's program is an absolute path, one from \
                             the home (\"~/bin/gh\"), or a name on the PATH; got {}",
                            forge_program(&value).unwrap_or_default(),
                        ),
                    ));
                }
                TableChange::Put { key, value }
                    if table == ConfigTable::Providers && key == crate::BEDROCK =>
                {
                    if let Some(refusal) = super::bedrock::refuses(&value) {
                        return Err(refusal);
                    }
                    put(&mut entries, key, value);
                }
                TableChange::Put { key, value } => put(&mut entries, key, value),
                TableChange::Remove { key } => {
                    let before = entries.len();
                    entries.retain(|entry| entry.key != key);
                    if entries.len() == before {
                        return Err(RpcError::new(
                            ErrorCode::InvalidParams,
                            format!("there is no entry {key}"),
                        ));
                    }
                }
            }
        }
        self.writes += 1;
        let read = self.table(table);
        read.entries = entries;
        Ok(read.revision())
    }

    /// Puts `key` of `table` as `value`, or removes it when `None`, as a
    /// hand edit of `config.toml` does.
    pub(super) fn edit_table(&mut self, table: ConfigTable, key: &str, value: Option<Value>) {
        let entries = &mut self.table(table).entries;
        match (entries.iter_mut().find(|entry| entry.key == key), value) {
            (Some(entry), Some(value)) => entry.value = value,
            (None, Some(value)) => entries.push(TableEntry::new(key.to_owned(), value)),
            (_, None) => entries.retain(|entry| entry.key != key),
        }
    }

    /// Every entry of `table`.
    pub(super) fn entries(&mut self, table: ConfigTable) -> &[TableEntry] {
        &self.table(table).entries
    }

    /// `key` of `table`, if it has it.
    pub(super) fn entry(&mut self, table: ConfigTable, key: &str) -> Option<Value> {
        self.table(table)
            .entries
            .iter()
            .find(|entry| entry.key == key)
            .map(|entry| entry.value.clone())
    }
}
