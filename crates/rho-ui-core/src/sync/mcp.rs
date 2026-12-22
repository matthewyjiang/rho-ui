//! The MCP servers of rho's `config.toml`, read and written whole server
//! at a time through `rho/mcp/config/*`. A server's header and environment
//! values are secrets: a put keeps the target's own value where it is the
//! same, and takes the rest sealed from the source. The secrets it reads
//! from the credential store come with it too, in the same request; those
//! that can't, its row and the sync's outcome say ([`LeftSecrets`]).

use std::collections::BTreeMap;

use rho_protocol::{
    ConfigRevision, McpConfigSetParams, McpSecret, McpSecretKind, McpSecretSlot, McpServerChange,
    McpServerEntry, SecretItem, SecretSource, SyncId,
};
use serde_json::Value;

use super::secrets::{self, Held, Secrets};
use super::{
    journal, Action, Change, Copy, GroupKind, LeftBecause, LeftSecrets, McpServer, Part, Planned,
    Row, RowKey, Side, Store,
};
use crate::{mcp_draft::stored_names, Daemon, DaemonError};

impl McpServer {
    pub(super) fn of(entry: &McpServerEntry) -> Self {
        Self {
            value: Box::new(entry.value.clone()),
            secrets: entry.secrets.clone(),
        }
    }
}

/// The servers that differ, the source's first in its order, then those
/// only the target has. A server differs in its entry, in which secrets it
/// has, or in a secret's value.
pub(super) fn rows(source: &Side, target: &Side, secrets: &Secrets) -> Vec<Row> {
    let from = match &source.mcp {
        Part::Read(from) => &from.servers,
        Part::Failed(why) => {
            return vec![Row::unread(
                GroupKind::Mcp,
                "mcp",
                "MCP servers",
                source,
                why,
            )];
        }
        Part::Lacks => return Vec::new(),
    };
    let to = target.take(&target.mcp);
    let theirs = |identity: &str| {
        let servers = to.as_ref().ok().map(|to| &to.servers)?;
        servers.iter().find(|server| server.identity == identity)
    };
    let ours = from.iter().filter_map(|entry| {
        let server = McpServer::of(entry);
        let there = theirs(&entry.identity).map(McpServer::of);
        let copy = match &to {
            Ok(_) => copy(entry, &server, there.as_ref(), secrets, source)?,
            Err(why) => Copy::Cannot(why.clone()),
        };
        // A write over the same entry changes only secrets' values.
        let values_only = matches!(copy, Copy::Write(_)) && there.as_ref() == Some(&server);
        let mut row = row(&entry.identity, Some(&server), there.as_ref(), copy);
        // The target may refuse it too, and with it the other servers.
        row.note = entry
            .error
            .as_ref()
            .map(|error| format!("Rho on {} doesn't load it: {error}", source.label));
        if values_only {
            row.target = row
                .target
                .map(|shown| format!("{shown} · other secret values"));
        }
        Some(row)
    });
    let only_theirs = to.iter().flat_map(|to| &to.servers).filter_map(|entry| {
        if from.iter().any(|ours| ours.identity == entry.identity) {
            return None;
        }
        let there = McpServer::of(entry);
        let change = Change::Mcp {
            identity: entry.identity.clone(),
            before: Some(there.clone()),
            after: None,
            keep: Vec::new(),
            stored: Vec::new(),
            left: None,
            read_at: None,
        };
        Some(row(
            &entry.identity,
            None,
            Some(&there),
            Copy::Write(change),
        ))
    });
    ours.chain(only_theirs).collect()
}

/// What syncing server `entry`, read as `ours` on `source`,
/// writes over `there`, the target's; `None` when the target holds the same,
/// its secrets' values too.
fn copy(
    entry: &McpServerEntry,
    ours: &McpServer,
    there: Option<&McpServer>,
    secrets: &Secrets,
    source: &Side,
) -> Option<Copy> {
    let identity = &entry.identity;
    let mut same = there == Some(ours);
    let mut keep = Vec::new();
    for slot in &entry.secrets {
        let Some(item) = secrets::mcp_item(&entry.identity, slot) else {
            let why = format!("Its secret {} is of a kind Rho UI doesn't know", slot.name);
            return Some(Copy::Cannot(why));
        };
        match secrets.held(&item) {
            Ok(Held::Same) => keep.push(slot.clone()),
            Ok(Held::Differs | Held::Absent) => same = false,
            Ok(Held::Missing | Held::Unknown) => return Some(uncompared(&slot.name)),
            Err(why) => return Some(Copy::Cannot(why.to_owned())),
        }
    }
    let names = secrets::stored(identity, &entry.value);
    let (mut stored, mut left) = (Vec::new(), Vec::new());
    let mut stored_same = true;
    if secrets.too_old().is_empty() {
        for name in names {
            match secrets.held(&SecretItem::mcp_stored(identity, &name)) {
                // Sent all the same: the target may store another value for
                // it before the sync, which must not go to this server.
                Ok(Held::Same) => stored.push(name),
                Ok(Held::Differs | Held::Absent) => {
                    stored_same = false;
                    stored.push(name);
                }
                Ok(Held::Missing) => left.push(name),
                Ok(Held::Unknown) => return Some(uncompared(&name)),
                Err(why) => return Some(Copy::Cannot(why.to_owned())),
            }
        }
    } else {
        left.extend(names);
    }
    if same && stored_same {
        return None;
    }
    let left = (!left.is_empty()).then(|| {
        Box::new(LeftSecrets {
            server: identity.clone(),
            names: left,
            because: match secrets.too_old() {
                [] => LeftBecause::NoValue(source.label.clone()),
                machines => LeftBecause::TooOld(machines.to_vec()),
            },
            goes_to: there
                .is_none_or(|there| !(stored_same && runs_the_same(ours, there, &keep)))
                .then(|| address(ours)),
        })
    });
    Some(Copy::Write(Change::Mcp {
        identity: identity.clone(),
        before: there.cloned(),
        after: Some(ours.clone()),
        keep,
        stored,
        left,
        read_at: source.revision(Store::Mcp),
    }))
}

/// Why a server can't sync: nothing says how the target holds its secret
/// `name`.
fn uncompared(name: &str) -> Copy {
    Copy::Cannot(format!("Couldn't compare its secret {name}"))
}

/// Whether `ours` sends its secrets where `there`, the target's server of
/// its name, does, `keep` being the secrets whose values are the same: they
/// differ only in what says nothing of that.
fn runs_the_same(ours: &McpServer, there: &McpServer, keep: &[McpSecretSlot]) -> bool {
    // Any other field counts, one a newer rho adds too.
    const HARMLESS: [&str; 5] = [
        "enabled",
        "tools",
        "log_level",
        "sampling",
        "headers_from_secret",
    ];
    fn fields(server: &McpServer) -> impl Iterator<Item = (&String, &Value)> {
        let fields = server.value.as_object().into_iter().flatten();
        fields.filter(|(key, _)| !HARMLESS.contains(&key.as_str()))
    }
    fn env(server: &McpServer) -> impl Iterator<Item = &McpSecretSlot> {
        let slots = server.secrets.iter();
        slots.filter(|slot| slot.kind == McpSecretKind::Env)
    }
    let (ours_by, theirs_by): (BTreeMap<_, _>, BTreeMap<_, _>) =
        (fields(ours).collect(), fields(there).collect());
    ours_by == theirs_by && env(ours).eq(env(there)) && env(ours).all(|slot| keep.contains(slot))
}

fn row(identity: &str, from: Option<&McpServer>, to: Option<&McpServer>, copy: Copy) -> Row {
    Row {
        key: RowKey {
            kind: GroupKind::Mcp,
            id: identity.to_owned(),
        },
        label: identity.to_owned(),
        source: from.map(shown),
        target: to.map(shown),
        action: Action::of(from, to),
        one_machine: false,
        restart: false,
        note: None,
        offer: None,
        copy,
    }
}

/// Where a server is, for people: its URL, or its command.
pub(super) fn address(server: &McpServer) -> String {
    let field = |name| server.value.get(name).and_then(Value::as_str);
    match (field("url"), field("command")) {
        (Some(url), _) => url.to_owned(),
        (None, Some(command)) => {
            let args = server.value.get("args").and_then(Value::as_array);
            let args = args.into_iter().flatten().filter_map(Value::as_str);
            std::iter::once(command)
                .chain(args)
                .collect::<Vec<_>>()
                .join(" ")
        }
        (None, None) => "configured".to_owned(),
    }
}

/// A server for people: where it is, and the names of its secrets.
pub(super) fn shown(server: &McpServer) -> String {
    let at = address(server);
    let own = server.secrets.iter().map(|slot| slot.name.clone());
    let names: Vec<String> = own.chain(stored_names(&server.value)).collect();
    if names.is_empty() {
        return at;
    }
    format!("{at} · {}", names.join(", "))
}

/// Server `identity` as `side` holds it now, or why it can't say.
pub(super) fn value(side: &Side, identity: &str) -> Result<Option<McpServer>, String> {
    let read = side.take(&side.mcp)?;
    Ok(read
        .servers
        .iter()
        .find(|server| server.identity == identity)
        .map(McpServer::of))
}

/// Writes the servers `items` change to `target`, the machine `label`, in
/// one request against `revision`, journaled under `sync`; the secrets it
/// doesn't keep, and the stored ones it copies, are sealed from `source`,
/// while its servers are as they were read if any reads a stored one.
pub(super) async fn write(
    source: Option<&Daemon>,
    target: &Daemon,
    label: &str,
    revision: ConfigRevision,
    items: &[Planned],
    sync: &SyncId,
) -> Result<(), NotSet> {
    let mut changes = Vec::new();
    let mut sealed: Vec<SecretItem> = Vec::new();
    let mut read_at = None;
    for item in items {
        let Change::Mcp {
            identity,
            after,
            keep,
            stored,
            left,
            read_at: revision,
            ..
        } = &item.change
        else {
            continue;
        };
        let Some(server) = after else {
            changes.push(McpServerChange::Remove {
                identity: identity.clone(),
            });
            continue;
        };
        let secrets = server.secrets.iter().map(|slot| {
            let kept = keep.contains(slot);
            if !kept {
                sealed.extend(secrets::mcp_item(identity, slot));
            }
            let source = if kept {
                SecretSource::Keep
            } else {
                SecretSource::Sealed
            };
            McpSecret::new(slot.clone(), source)
        });
        changes.push(McpServerChange::Put {
            identity: identity.clone(),
            value: (*server.value).clone(),
            secrets: secrets.collect(),
        });
        if !stored.is_empty() || left.is_some() {
            read_at.clone_from(revision);
        }
        sealed.extend(
            stored
                .iter()
                .map(|name| SecretItem::mcp_stored(identity, name)),
        );
    }
    let mut params = McpConfigSetParams::new(revision, changes).with_sync(sync.clone());
    if !sealed.is_empty() {
        let source = source.ok_or_else(|| {
            DaemonError::Refused("Its secrets come from the source, which isn't here".to_owned())
        })?;
        let export = match secrets::seal(source, target, sealed, read_at, label).await {
            // The source's servers, where a conflict here is the target's.
            Err(DaemonError::Conflict(_)) => {
                let why =
                    "The source's MCP servers changed since they were read. Check what differs \
                     now, then sync again"
                        .to_owned();
                return Err(DaemonError::Refused(why).into());
            }
            export => export?,
        };
        if !export.missing.is_empty() {
            let why = "The source no longer has all of its secrets".to_owned();
            return Err(DaemonError::Refused(why).into());
        }
        params = params.with_sealed(export.sealed);
    }
    match target.set_mcp_config(params).await {
        Ok(()) => Ok(()),
        Err(error @ DaemonError::Conflict(_)) => Err(error.into()),
        Err(error) => Err(NotSet {
            unsettled: journal::unsettled(target, sync, items).await,
            error,
        }),
    }
}

/// Why the servers of a [`write`] weren't written.
pub(super) struct NotSet {
    pub(super) error: DaemonError,
    /// Those the target may have left half written.
    pub(super) unsettled: Vec<Planned>,
}

impl From<DaemonError> for NotSet {
    /// Nothing was changed on the target.
    fn from(error: DaemonError) -> Self {
        Self {
            error,
            unsettled: Vec::new(),
        }
    }
}
