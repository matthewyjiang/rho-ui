//! Comparing two machines' secrets without holding them: the source daemon
//! seals its values to a one-time key the target issues
//! (`rho/sync/recipient`, `rho/sync/export`), and the target says, item by
//! item, whether it holds the same (`rho/sync/compare`). rho-ui relays the
//! sealed bundle and never sees a value.
//!
//! The secrets an MCP server reads from its daemon's credential store go
//! the same way, if both daemons can (`stored_mcp_secrets`): each is sealed
//! only while the source's servers are at the revision they were read at, so
//! a value stored for a server that changed since never goes with it.

use std::collections::{BTreeSet, HashMap};

use rho_protocol::{
    AuthKind, AuthStatus, CompareState, ConfigRevision, McpSecretKind, McpSecretSlot, SecretItem,
    SyncExportResponse,
};
use serde_json::Value;

use super::Side;
use crate::{
    mcp_draft::{is_name, stored_names},
    Daemon, DaemonError,
};

/// How the target holds one secret, against the source's value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Held {
    Same,
    Differs,
    /// The target has no value for it.
    Absent,
    /// The source has no saved value to send: an environment variable
    /// holds it.
    Missing,
    /// The target answered something this rho-ui doesn't know.
    Unknown,
}

/// What the target holds of the source's secrets, as compared when the two
/// machines were read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Secrets {
    compared: Compared,
    /// The MCP servers' stored secrets, compared apart, as an edit to a
    /// server on the source fails them alone.
    stored: Compared,
    /// The machines whose rho is too old to copy stored MCP secrets.
    too_old: Vec<String>,
    /// The source's MCP servers changed since they were read.
    stale: bool,
}

/// How the target holds each secret, or why it can't say.
type Compared = Result<HashMap<SecretItem, Held>, String>;

impl Secrets {
    /// No secret compared, as for two machines that have none.
    pub fn none() -> Self {
        Self {
            compared: Ok(HashMap::new()),
            stored: Ok(HashMap::new()),
            too_old: Vec::new(),
            stale: false,
        }
    }

    /// The machines whose rho can't copy an MCP server's stored secrets.
    pub(super) fn too_old(&self) -> &[String] {
        &self.too_old
    }

    /// Whether the source's MCP servers changed since they were read, so
    /// both machines want reading again.
    pub(super) fn is_stale(&self) -> bool {
        self.stale
    }

    /// How the target holds `item`, or why it can't say.
    pub(super) fn held(&self, item: &SecretItem) -> Result<Held, &str> {
        let compared = match item {
            SecretItem::McpStored { .. } => &self.stored,
            _ => &self.compared,
        };
        match compared {
            Ok(held) => Ok(held.get(item).copied().unwrap_or(Held::Unknown)),
            Err(why) => Err(why),
        }
    }
}

/// The secret item of MCP server `server`'s secret `slot`; `None` for a
/// kind this rho-ui doesn't know.
pub(super) fn mcp_item(server: &str, slot: &McpSecretSlot) -> Option<SecretItem> {
    match slot.kind {
        McpSecretKind::Header => Some(SecretItem::mcp_header(server, &slot.name)),
        McpSecretKind::Env => Some(SecretItem::mcp_env(server, &slot.name)),
        _ => None,
    }
}

/// The names of the secrets server `identity`, whose entry is `value`, reads
/// from its daemon's credential store, each once. A name the store doesn't
/// take is left out: rho doesn't load its server.
pub(super) fn stored(identity: &str, value: &Value) -> BTreeSet<String> {
    stored_names(value)
        .into_iter()
        .filter(|name| is_name(identity) && is_name(name))
        .collect()
}

/// The secrets of `from` a sync could copy, but for its servers' stored
/// ones: its signed-in API keys, and its MCP servers' own secrets.
fn copyable(from: &Side) -> Vec<SecretItem> {
    let keys = from
        .auths
        .read()
        .into_iter()
        .flatten()
        .filter_map(|profile| {
            let saved = profile.kind == AuthKind::ApiKey && profile.status == AuthStatus::SignedIn;
            saved.then(|| SecretItem::api_key(&profile.auth))
        });
    let servers = from.mcp.read().into_iter().flat_map(|read| &read.servers);
    let slots = servers.flat_map(|server| {
        let identity = &server.identity;
        server
            .secrets
            .iter()
            .filter_map(move |slot| mcp_item(identity, slot))
    });
    keys.chain(slots).collect()
}

/// Compares the secrets of `from`, which `source` serves, with what
/// `target`, the machine `to`, holds.
pub async fn compare(source: &Daemon, from: &Side, target: &Daemon, to: &Side) -> Secrets {
    let too_old: Vec<String> = [(source, from), (target, to)]
        .into_iter()
        .filter(|(daemon, _)| !daemon.info().copies_stored_secrets())
        .map(|(_, side)| side.label.clone())
        .collect();
    let mut stored_items = Vec::new();
    let read = from.mcp.read().filter(|_| too_old.is_empty());
    for entry in read.into_iter().flat_map(|read| &read.servers) {
        let names = stored(&entry.identity, &entry.value);
        let items = names.iter();
        stored_items.extend(items.map(|name| SecretItem::mcp_stored(&entry.identity, name)));
    }
    let revision = read.map(|read| read.revision.clone());
    let (compared, stored) = futures::join!(
        compared(source, target, copyable(from), None, &to.label),
        compared(source, target, stored_items, revision, &to.label),
    );
    let stale = matches!(stored, Err(DaemonError::Conflict(_)));
    Secrets {
        compared: compared.map_err(|error| error.to_string()),
        stored: stored.map_err(|error| error.to_string()),
        too_old,
        stale,
    }
}

async fn compared(
    source: &Daemon,
    target: &Daemon,
    items: Vec<SecretItem>,
    mcp_revision: Option<ConfigRevision>,
    label: &str,
) -> Result<HashMap<SecretItem, Held>, DaemonError> {
    if items.is_empty() {
        return Ok(HashMap::new());
    }
    let export = seal(source, target, items, mcp_revision, label).await?;
    let mut held: HashMap<SecretItem, Held> = export
        .missing
        .into_iter()
        .map(|item| (item, Held::Missing))
        .collect();
    if export.sealed.items.is_empty() {
        return Ok(held);
    }
    let compared = target.sync_compare(export.sealed).await.map_err(|error| {
        DaemonError::Refused(format!("Couldn't compare it with {label}'s: {error}"))
    })?;
    held.extend(compared.into_iter().map(|compared| {
        let state = match compared.state {
            CompareState::Same => Held::Same,
            CompareState::Differs => Held::Differs,
            CompareState::Absent => Held::Absent,
            _ => Held::Unknown,
        };
        (compared.item, state)
    }));
    Ok(held)
}

/// Seals `source`'s values of `items` to a fresh one-time key of `target`,
/// the machine `label`; one key opens one bundle. Stored secrets need
/// `mcp_revision`, which the source's servers were read at: once they
/// changed, it fails with [`DaemonError::Conflict`].
pub(super) async fn seal(
    source: &Daemon,
    target: &Daemon,
    items: Vec<SecretItem>,
    mcp_revision: Option<ConfigRevision>,
    label: &str,
) -> Result<SyncExportResponse, DaemonError> {
    let recipient = target
        .sync_recipient()
        .await?
        .ok_or_else(|| DaemonError::Refused(format!("Rho on {label} is too old to take this")))?;
    source.sync_export(recipient, items, mcp_revision).await
}
