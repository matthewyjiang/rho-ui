//! Comparing two machines' secrets without holding them: the source daemon
//! seals its values to a one-time key the target issues
//! (`rho/sync/recipient`, `rho/sync/export`), and the target says, item by
//! item, whether it holds the same (`rho/sync/compare`). rho-ui relays the
//! sealed bundle and never sees a value.
//!
//! The secrets an MCP server reads from its daemon's credential store go
//! the same way, if both daemons can (`stored_mcp_secrets`): each is sealed
//! only while its server is on the source as it was read, so a value
//! stored for another server never goes with it.

use std::collections::{BTreeSet, HashMap};

use rho_protocol::{
    AuthKind, AuthStatus, CompareState, ConfigRevision, McpSecretKind, McpSecretSlot,
    SealRecipient, SecretItem, SyncExportResponse,
};
use serde_json::Value;

use super::{McpServer, Side};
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
    compared: Result<HashMap<SecretItem, Held>, String>,
    /// The machine whose rho is too old to copy stored MCP secrets, if one
    /// of the two is.
    too_old: Option<String>,
}

impl Secrets {
    /// No secret compared, as for two machines that have none.
    pub fn none() -> Self {
        Self {
            compared: Ok(HashMap::new()),
            too_old: None,
        }
    }

    /// The machine whose rho can't copy an MCP server's stored secrets, if
    /// one of the two can't.
    pub(super) fn too_old(&self) -> Option<&str> {
        self.too_old.as_deref()
    }

    /// How the target holds `item`, or why it can't say.
    pub(super) fn held(&self, item: &SecretItem) -> Result<Held, &str> {
        match &self.compared {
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
    let too_old = [(source, from), (target, to)]
        .into_iter()
        .find(|(daemon, _)| !daemon.info().copies_stored_secrets())
        .map(|(_, side)| side.label.clone());
    let mut items = copyable(from);
    let mut reading = Vec::new();
    if too_old.is_none() {
        for entry in from.mcp.read().into_iter().flat_map(|read| &read.servers) {
            let identity = &entry.identity;
            let names = stored(identity, &entry.value);
            if !names.is_empty() {
                reading.push((identity.as_str(), McpServer::of(entry)));
            }
            items.extend(
                names
                    .iter()
                    .map(|name| SecretItem::mcp_stored(identity, name)),
            );
        }
    }
    let compared = if items.is_empty() {
        Ok(HashMap::new())
    } else {
        compared(source, target, items, &reading, &to.label).await
    };
    Secrets { compared, too_old }
}

async fn compared(
    source: &Daemon,
    target: &Daemon,
    items: Vec<SecretItem>,
    reading: &[(&str, McpServer)],
    label: &str,
) -> Result<HashMap<SecretItem, Held>, String> {
    let export = seal(source, target, items, reading, label).await?;
    let mut held: HashMap<SecretItem, Held> = export
        .missing
        .into_iter()
        .map(|item| (item, Held::Missing))
        .collect();
    if export.sealed.items.is_empty() {
        return Ok(held);
    }
    let compared = target
        .sync_compare(export.sealed)
        .await
        .map_err(|error| format!("Couldn't compare it with {label}'s: {error}"))?;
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
/// the machine `label`; one key opens one bundle. `reading` is the servers
/// whose stored secrets are among `items`, as they were read: it seals none
/// once one of them changed.
pub(super) async fn seal(
    source: &Daemon,
    target: &Daemon,
    items: Vec<SecretItem>,
    reading: &[(&str, McpServer)],
    label: &str,
) -> Result<SyncExportResponse, String> {
    let recipient = target
        .sync_recipient()
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("Rho on {label} is too old to take this"))?;
    let mut export = export(source, &recipient, &items, reading).await;
    if matches!(export, Err(DaemonError::Conflict(_))) {
        // An edit to any server moves the revision: read them once more, and
        // carry on if these are the same.
        export = self::export(source, &recipient, &items, reading).await;
    }
    export.map_err(|error| error.to_string())
}

/// One try of [`seal`], at the revision `source`'s servers are at now.
async fn export(
    source: &Daemon,
    recipient: &SealRecipient,
    items: &[SecretItem],
    reading: &[(&str, McpServer)],
) -> Result<SyncExportResponse, DaemonError> {
    let revision = if reading.is_empty() {
        None
    } else {
        Some(unchanged(source, reading).await?)
    };
    source
        .sync_export(recipient.clone(), items.to_vec(), revision)
        .await
}

/// The revision `source`'s MCP servers are at, while each of `servers` is
/// there as it was read.
async fn unchanged(
    source: &Daemon,
    servers: &[(&str, McpServer)],
) -> Result<ConfigRevision, DaemonError> {
    let now = source.mcp_config().await?.ok_or_else(|| {
        DaemonError::Refused("The source's Rho no longer lists its MCP servers".to_owned())
    })?;
    for (identity, server) in servers {
        let there = now.servers.iter().find(|entry| entry.identity == *identity);
        if there.map(McpServer::of).as_ref() != Some(server) {
            let why = format!("{identity} changed on the source since it was read");
            return Err(DaemonError::Refused(why));
        }
    }
    Ok(now.revision)
}
