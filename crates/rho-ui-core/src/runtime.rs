//! What runs a session's turns: rho's own loop, or Claude Code,
//! Antigravity or Devin over ACP. [`crate::Daemon::list_runtimes`] lists the
//! runtimes a new session may run on, each with the models it offers and
//! why this machine can't run it, if it can't (`rho/runtime/list`). A
//! loaded session says what runs it, and what it can't do and why, in its
//! [`Engine`], which [`crate::Session::engine`] keeps.
//!
//! The wire names a runtime by a typed value and never by a display name:
//! [`Runtime::label`] is rho-ui's own.

use std::collections::HashMap;

use rho_protocol::{AgentRuntime, SessionCapability, SessionCapabilityStatus};

use crate::{ModelChoice, ModelRef};

/// What runs a session's turns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Runtime {
    /// rho's own loop, on any model the session's auth reaches.
    Rho,
    /// Claude Code, running rho's built-in session agent for it.
    ClaudeCode,
    /// Antigravity, running rho's built-in session agent for it.
    Antigravity,
    /// Devin, in Devin Cloud, running rho's built-in session agent for it
    /// (rho 3.18). A preview runtime: [`Self::label`] says so.
    Devin,
}

impl Runtime {
    /// The runtime's name, for people, marked `preview` while rho ships it
    /// as one, as rho's own labels do: where rho-ui names what runs a
    /// session or what it would switch to.
    pub fn label(self) -> &'static str {
        match self {
            Self::Devin => "Devin preview",
            other => other.name(),
        }
    }

    /// The runtime's bare name, where a sentence speaks of it: "Ask Devin
    /// to do something".
    pub fn name(self) -> &'static str {
        match self {
            Self::Rho => "Rho",
            Self::ClaudeCode => "Claude Code",
            Self::Antigravity => "Antigravity",
            Self::Devin => "Devin",
        }
    }

    /// The runtime, unless it is rho's own loop: what rho-ui names where a
    /// session shows what runs it.
    pub fn external(self) -> Option<Self> {
        (self != Self::Rho).then_some(self)
    }

    /// `None` for a runtime a newer daemon added.
    pub fn from_wire(runtime: AgentRuntime) -> Option<Self> {
        match runtime {
            AgentRuntime::Rho => Some(Self::Rho),
            AgentRuntime::ClaudeCli => Some(Self::ClaudeCode),
            AgentRuntime::Antigravity => Some(Self::Antigravity),
            AgentRuntime::Devin => Some(Self::Devin),
            _ => None,
        }
    }

    pub(crate) fn to_wire(self) -> AgentRuntime {
        match self {
            Self::Rho => AgentRuntime::Rho,
            Self::ClaudeCode => AgentRuntime::ClaudeCli,
            Self::Antigravity => AgentRuntime::Antigravity,
            Self::Devin => AgentRuntime::Devin,
        }
    }
}

/// One runtime a new session may run on, as `rho/runtime/list` lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeInfo {
    runtime: Runtime,
    unavailable: Option<String>,
    models: RuntimeModels,
}

impl RuntimeInfo {
    /// Which runtime it is.
    pub fn runtime(&self) -> Runtime {
        self.runtime
    }

    /// Why this machine can't run a session on it, in the daemon's words;
    /// `None` when it can.
    pub fn unavailable(&self) -> Option<&str> {
        self.unavailable.as_deref()
    }

    /// The models a session on it may run.
    pub fn models(&self) -> &RuntimeModels {
        &self.models
    }

    /// `None` for a runtime a newer daemon added. Models a newer daemon
    /// lists in a way this build can't read are read as unlisted, as rho's
    /// protocol says, so the runtime still offers its default.
    pub(crate) fn from_wire(info: &rho_protocol::RuntimeInfo) -> Option<Self> {
        let runtime = Runtime::from_wire(info.runtime)?;
        let models = match &info.models {
            rho_protocol::RuntimeModels::ModelList => RuntimeModels::Session,
            rho_protocol::RuntimeModels::Static { models, default }
            | rho_protocol::RuntimeModels::LastSeen {
                models, default, ..
            } => RuntimeModels::listed(models, default),
            rho_protocol::RuntimeModels::Unlisted => RuntimeModels::Unlisted,
            _ => {
                warn_unread_models(runtime);
                RuntimeModels::Unlisted
            }
        };
        Some(Self {
            runtime,
            unavailable: info.unavailable.clone(),
            models,
        })
    }
}

/// Says, once per run for each runtime, that a newer daemon listed
/// `runtime`'s models in a way this build can't read, which is why the
/// picker offers its default alone.
#[expect(
    clippy::print_stderr,
    reason = "rho-ui has no log; stderr reaches the terminal or the journal"
)]
fn warn_unread_models(runtime: Runtime) {
    static WARNED: std::sync::Mutex<Vec<Runtime>> = std::sync::Mutex::new(Vec::new());
    let mut warned = WARNED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !warned.contains(&runtime) {
        warned.push(runtime);
        eprintln!(
            "rho-ui: the daemon lists {}'s models in a way this rho-ui can't read; \
             it offers the runtime's default alone",
            runtime.name()
        );
    }
}

/// The models a session on a runtime may run, as far as the daemon knows
/// them before such a session opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeModels {
    /// rho's own: the models a session on rho lists in its options.
    Session,
    /// A list that ships with rho, or the models the runtime offered the
    /// last new session rho opened on it, which may have changed since
    /// (Antigravity's). A new session opens on `default`, and takes another
    /// as a model change once it opened.
    Listed {
        /// Every model on the list, `default` first when it is on it.
        models: Vec<ModelChoice>,
        /// The one a new session opens on.
        default: ModelRef,
    },
    /// Known only once a session on the runtime runs, which opens on the
    /// runtime's own default.
    Unlisted,
}

impl RuntimeModels {
    /// `models` with `default` moved first: rho ships its lists that way,
    /// and an agent offers its models in its own order.
    fn listed(models: &[rho_protocol::ModelChoice], default: &rho_protocol::ModelRef) -> Self {
        let default = ModelRef::from_wire(default);
        let mut models: Vec<ModelChoice> = models.iter().map(ModelChoice::from_wire).collect();
        if let Some(ix) = models.iter().position(|choice| choice.model() == &default) {
            models[..=ix].rotate_right(1);
        }
        Self::Listed { models, default }
    }
}

/// Something a session may do that the runtime running it may not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Capability {
    /// Read the conversation's tree and rewind the workspace.
    Rewind,
    /// Continue the conversation from an earlier message.
    Fork,
    /// Open a side chat beside the session.
    SideChat,
    /// Run rho's `/compact`.
    Compact,
    /// Switch to another model of the same runtime.
    SwitchModel,
    /// Change the model's reasoning or fast mode, or read the model lists
    /// again.
    ModelSettings,
    /// Switch the permission mode.
    PermissionMode,
    /// Let the session's tools reach another directory.
    AddDirectory,
    /// Add context without a turn.
    AddContext,
    /// Start rho's subagents and sessions.
    Delegation,
    /// Reload its MCP servers.
    McpReload,
    /// Run rho's hooks.
    Hooks,
    /// Report on its context and provider requests.
    ContextReports,
    /// Take images in a prompt.
    Attachments,
    /// Take input while a turn runs.
    Steer,
    /// Switch to a model of another runtime, which hands the session off
    /// to that runtime's agent in place (rho 3.17, from rho's loop only).
    SwitchRuntime,
}

impl Capability {
    /// `None` for a capability a newer daemon added.
    fn from_wire(capability: SessionCapability) -> Option<Self> {
        Some(match capability {
            SessionCapability::Rewind => Self::Rewind,
            SessionCapability::Fork => Self::Fork,
            SessionCapability::SideChat => Self::SideChat,
            SessionCapability::Compact => Self::Compact,
            SessionCapability::SwitchModel => Self::SwitchModel,
            SessionCapability::ModelSettings => Self::ModelSettings,
            SessionCapability::PermissionMode => Self::PermissionMode,
            SessionCapability::AddDirectory => Self::AddDirectory,
            SessionCapability::AddContext => Self::AddContext,
            SessionCapability::Delegation => Self::Delegation,
            SessionCapability::McpReload => Self::McpReload,
            SessionCapability::Hooks => Self::Hooks,
            SessionCapability::ContextReports => Self::ContextReports,
            SessionCapability::Attachments => Self::Attachments,
            SessionCapability::Steer => Self::Steer,
            SessionCapability::SwitchRuntime => Self::SwitchRuntime,
            _ => return None,
        })
    }
}

/// What runs a loaded session, and what it can't do, each with why.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Engine {
    runtime: Option<Runtime>,
    unavailable: HashMap<Capability, String>,
}

impl Engine {
    /// What runs the session; `None` until the daemon says, as a daemon
    /// before rho 3.10 never does: it runs every session on rho's loop.
    pub fn runtime(&self) -> Option<Runtime> {
        self.runtime
    }

    /// What runs the session when it isn't rho's own loop; `None` for
    /// rho's, or before the daemon says.
    pub fn external(&self) -> Option<Runtime> {
        self.runtime.and_then(Runtime::external)
    }

    /// Why the session can't do `capability`, in the daemon's words;
    /// `None` when it can, as everything can on a daemon that doesn't say.
    pub fn unavailable(&self, capability: Capability) -> Option<&str> {
        self.unavailable.get(&capability).map(String::as_str)
    }

    /// From `SessionEvent::Engine`. A runtime a newer daemon added is kept
    /// as unknown, and its capabilities still read.
    pub(crate) fn from_wire(
        engine: AgentRuntime,
        capabilities: &[SessionCapabilityStatus],
    ) -> Self {
        Self {
            runtime: Runtime::from_wire(engine),
            unavailable: capabilities
                .iter()
                .filter_map(|status| {
                    let why = status.unavailable.clone()?;
                    Some((Capability::from_wire(status.capability)?, why))
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use rho_protocol::{AgentRuntime, ModelChoice as WireChoice, ModelRef as WireRef};

    use super::*;

    fn wire_choice(model: &str) -> WireChoice {
        WireChoice {
            model: WireRef {
                provider: "antigravity".to_owned(),
                model: model.to_owned(),
            },
            label: model.to_uppercase(),
            reasoning: None,
        }
    }

    /// Antigravity's models as the daemon last saw them list with the
    /// default first, whatever order agy offered them in; models listed in
    /// a way this build can't read keep the runtime, on its default alone.
    #[test]
    fn antigravity_models_read_from_the_wire() {
        let last_seen = rho_protocol::RuntimeModels::LastSeen {
            models: vec![
                wire_choice("flash"),
                wire_choice("neon"),
                wire_choice("pro"),
            ],
            default: wire_choice("neon").model,
            seen_at: 1_767_225_600,
        };
        let listed = RuntimeModels::Listed {
            models: ["neon", "flash", "pro"]
                .map(|model| ModelChoice::from_wire(&wire_choice(model)))
                .to_vec(),
            default: ModelRef::new("antigravity", "neon"),
        };
        for (models, expected) in [
            (last_seen, listed),
            (
                rho_protocol::RuntimeModels::Unknown,
                RuntimeModels::Unlisted,
            ),
        ] {
            let info = rho_protocol::RuntimeInfo::new(AgentRuntime::Antigravity, None, models);
            let read = RuntimeInfo::from_wire(&info).expect("Antigravity is a known runtime");
            assert_eq!(read.runtime(), Runtime::Antigravity);
            assert_eq!(read.models(), &expected);
        }
    }
}
