//! The fake daemon's `rho/mcp/probe`, which tests a server as rho does,
//! storing nothing. A secret its entry reads must hold a value, typed in
//! the draft or stored under its name, else it answers
//! [`McpProbeOutcome::NeedsSecret`]. A command whose program is under
//! `/nonexistent/` fails to start ([`McpProbeOutcome::SpawnFailed`]);
//! any other server connects with [`PROBE_TOOLS`]. Each probe is kept for
//! [`super::FakeDaemon::probes`].

use rho_protocol::{
    ErrorCode, McpProbeDraft, McpProbeOutcome, McpProbeParams, McpProbeResponse, McpProbeServer,
    McpSecretKind, McpSecretSlot, McpToolInfo, RpcError,
};
use serde_json::Value;

use super::State;

/// The tools every server a probe starts lists.
pub const PROBE_TOOLS: [&str; 2] = ["search", "read"];

/// What a test of one server sent, without its typed values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probed {
    /// The server's name, as saved or as the draft is to be saved; `None`
    /// for a draft not named yet.
    pub identity: Option<String>,
    /// The names of the secrets whose values the draft typed.
    pub typed: Vec<String>,
}

impl State {
    /// Refuses, as rho does, a literal a draft keeps from no saved server,
    /// or from one that doesn't hold it.
    fn refuse_keep(&self, draft: &McpProbeDraft) -> Result<(), RpcError> {
        let Some(slot) = draft.keep.first() else {
            return Ok(());
        };
        let Some(identity) = &draft.identity else {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                format!(
                    "the draft keeps `{}`, but names no saved server to keep it from",
                    slot.name
                ),
            ));
        };
        let held = self
            .secrets
            .mcp_server(identity)
            .map_or_default(|(_, held)| held);
        match draft
            .keep
            .iter()
            .find(|slot| !held.iter().any(|(it, _)| it == *slot))
        {
            Some(slot) => Err(RpcError::new(
                ErrorCode::InvalidParams,
                format!(
                    "the draft keeps `{}`, which the saved server does not hold",
                    slot.name
                ),
            )),
            None => Ok(()),
        }
    }

    pub(super) fn probe_mcp(
        &mut self,
        params: McpProbeParams,
    ) -> Result<McpProbeResponse, RpcError> {
        let (identity, value, typed) = match params.server {
            McpProbeServer::Saved { identity } => {
                let Some((value, _)) = self.secrets.mcp_server(&identity) else {
                    return Err(RpcError::new(
                        ErrorCode::InvalidParams,
                        format!("no MCP server {identity} in config.toml"),
                    ));
                };
                (Some(identity), value, Vec::new())
            }
            McpProbeServer::Draft(draft) => {
                self.refuse_keep(&draft)?;
                let typed: Vec<(String, String)> = draft
                    .secrets
                    .iter()
                    .map(|it| (it.name.clone(), it.value.expose().to_owned()))
                    .collect();
                (draft.identity, draft.value, typed)
            }
        };
        self.probes.push(Probed {
            identity: identity.clone(),
            typed: typed.iter().map(|(name, _)| name.clone()).collect(),
        });
        let stored = |name: &str| {
            identity.as_ref().is_some_and(|server| {
                self.secrets
                    .stored
                    .contains_key(&(server.clone(), name.to_owned()))
            })
        };
        let missing: Vec<McpSecretSlot> = [
            ("env_from_secret", McpSecretKind::Env),
            ("headers_from_secret", McpSecretKind::Header),
        ]
        .into_iter()
        .flat_map(|(key, kind)| {
            names(&value, key)
                .into_iter()
                .map(move |name| McpSecretSlot::new(kind, name))
        })
        .filter(|slot| !typed.iter().any(|(name, _)| *name == slot.name) && !stored(&slot.name))
        .collect();
        let signed_in = identity
            .as_deref()
            .is_some_and(|server| self.mcp.logins.signed_in(server));
        let outcome = if !missing.is_empty() {
            McpProbeOutcome::NeedsSecret { missing }
        } else if value["url"] == super::MCP_SIGN_IN_URL && !signed_in {
            McpProbeOutcome::NeedsLogin {
                error: "the server answered 401 and names OAuth metadata".to_owned(),
            }
        } else if value
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(|it| it.starts_with("/nonexistent/"))
        {
            McpProbeOutcome::SpawnFailed {
                error: "No such file or directory (os error 2)".to_owned(),
            }
        } else {
            McpProbeOutcome::Connected {
                server_name: Some("Fake MCP".to_owned()),
                server_version: Some("1.0".to_owned()),
                tools: PROBE_TOOLS
                    .map(|name| McpToolInfo::new(name, None, None))
                    .to_vec(),
                elapsed_ms: 1200,
            }
        };
        Ok(McpProbeResponse::new(outcome))
    }
}

/// The strings of `value`'s array `key`.
fn names(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}
